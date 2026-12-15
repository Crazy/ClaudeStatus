import type { EngineInterface, Register } from 'claude-code'
import { countLive, readControl, writeControl } from './control'
import { helperRelPath } from './helper-path'
import { type Details, modelLabel, toolDetails } from './activity'

// crowned: Discord Rich Presence for Claude Code.
// The mod has no sockets, so it writes its status to a file in the plugin's data directory;
// a small helper (dist/) reads that file and talks to Discord.
// Each session has its own file, so several sessions can run at the same time.

// PRIVACY: only whitelisted values (see activity.ts) may ever go to the helper.
// Never tool names, arguments, file names, project names or prompt text.

const HEARTBEAT_MS = 15_000

// Opt-in session counters: plain numbers only.
type Stats = { prompts: number; tools: number; agents: number }
type Status = { details: Details; startedAt: number; since: number; model?: string; stats?: Stats }

// Writes the status; a failure here must never block Claude Code.
async function setStatus($: EngineInterface, path: string | undefined, status: Status) {
  if (!path) return
  try {
    await $.fs.write(path, JSON.stringify(status))
  } catch {
    // Fixed line only: never log the error, it could contain a path.
    $.ui.log('ClaudeStatus: writing status failed', { to: 'debug' })
  }
}

// Reads the main loop's model as a whitelisted label; undefined when unknown.
async function readModel($: EngineInterface): Promise<string | undefined> {
  try {
    // Never let a slow answer hold up a hook: give up after 1 s.
    const raw = await Promise.race([$.session.model(), $.clock.sleep(1_000).then(() => '')])
    return modelLabel(raw)
  } catch {
    $.ui.log('ClaudeStatus: reading the model failed', { to: 'debug' })
    return undefined
  }
}

// Picks the binary for this platform; see helper-path.ts for the supported combinations.
async function pickHelper($: EngineInterface): Promise<string | undefined> {
  const { platform } = await $.session.info()
  let arch: string | undefined
  if (platform === 'macos' || platform === 'linux') {
    arch = (await $.process.run(['uname', '-m'])).stdout.trim()
  }
  const rel = helperRelPath(platform, arch)
  return rel ? `${$.plugin.root}/${rel}` : undefined
}

// Keeps the helper alive. The loop is the child process's lifetime: when it ends, the helper stops.
// Exit code 3 = a helper is already running (from another session); retry later.
async function superviseHelper($: EngineInterface, bin: string, argv: string[], isEnded: () => boolean) {
  while (!isEnded()) {
    let code: number | null = null
    try {
      const child = $.process.spawn({ argv: [bin, ...argv] })
      for await (const { text } of child) $.ui.log(`helper: ${text.trimEnd()}`, { to: 'debug' })
      code = (await child.result).code
    } catch {
      $.ui.toast('ClaudeStatus: could not start the helper')
      // Fixed line only: never log the error, it could contain a path.
      $.ui.log('ClaudeStatus: spawning the helper failed', { to: 'debug' })
      return
    }
    if (isEnded()) return
    await $.clock.sleep(code === 3 ? 5_000 : code === 0 ? 2_000 : 30_000)
  }
}

// Stores the pause state: in $.store (across sessions) and in control.json (for the helper).
async function savePause($: EngineInterface, dataDir: string | undefined, value: boolean) {
  if (dataDir) await writeControl($, dataDir, value)
  await $.store.set('paused', value).catch(() => {})
}

// Session state. Plain module variables: they reset whenever Claude Code reloads the mod,
// which is why every hook calls ensureStarted (a reload brings no new session.start).
type State = {
  clientId: string
  imageKey: string
  statusPath?: string
  dataDir?: string
  startedAt: number
  since: number // start of the current phase: the turn, or the wait for the user
  model?: string
  showStats: boolean
  stats: Stats
  current: Details
  ended: boolean
  beat?: { cancel: () => void }
  started?: Promise<void>
}
const S: State = {
  clientId: '',
  imageKey: '',
  startedAt: 0,
  since: 0,
  showStats: false,
  stats: { prompts: 0, tools: 0, agents: 0 },
  current: 'Session started',
  ended: false,
}

function status(): Status {
  return {
    details: S.current,
    startedAt: S.startedAt,
    since: S.since,
    ...(S.model ? { model: S.model } : {}),
    ...(S.showStats ? { stats: { ...S.stats } } : {}),
  }
}

function isEnded(): boolean {
  return S.ended
}

// Never rejects: a failing start must not block Claude Code, nor poison later hooks.
async function init($: EngineInterface, initial: Details) {
  try {
    const bin = await pickHelper($)
    if (!bin) {
      $.ui.toast('ClaudeStatus: no helper for this platform')
      return
    }
    if (!S.clientId) return

    const dataDir = (await $.process.hookEnv()).CLAUDE_PLUGIN_DATA
    if (!dataDir) return
    S.dataDir = dataDir
    // The pause state persists across sessions: read it from $.store and hand it to the helper.
    const storedPause = (await $.store.get('paused').catch(() => undefined)) === true
    await writeControl($, dataDir, storedPause)
    if (storedPause) $.ui.toast('ClaudeStatus is paused · /presence on to show your status on Discord')
    await $.command
      .register({ name: 'presence', description: 'Pause or resume Discord presence', argumentHint: 'on|off|status|preview' })
      .catch(() => {})
    const id = (await $.session.id()).replace(/[^A-Za-z0-9_-]/g, '')
    S.statusPath = `${dataDir}/session-${id}.json`
    S.startedAt = await $.clock.now()
    S.since = S.startedAt
    S.current = initial
    await setStatus($, S.statusPath, status())
    // Start the helper first, so nothing below can keep it from starting.
    // Deliberately not awaited: the loop keeps running after this hook.
    void superviseHelper($, bin, [S.clientId, dataDir, S.imageKey], isEnded).catch(() => {}) // aborted on unload

    // Heartbeat: to the helper, a file older than 60 s means a dead session.
    S.beat = $.clock.every(HEARTBEAT_MS, async () => {
      await setStatus($, S.statusPath, status())
    })
    S.model = await readModel($)
    await setStatus($, S.statusPath, status())
  } catch {
    // Fixed line only: never log the error, it could contain a path.
    $.ui.log('ClaudeStatus: start failed', { to: 'debug' })
  }
}

// Mirrors what the helper sends for this session, so anyone can check it without trusting the code.
const IMAGE: Record<string, string> = {
  'Session started': 'started', Thinking: 'thinking', 'Waiting for you': 'waiting', 'Writing code': 'writing',
  'Reading code': 'reading', 'Running commands': 'running', 'Browsing the web': 'web', 'Running agents': 'agents',
  Planning: 'planning', 'Using a skill': 'skill',
}
const plural = (n: number, w: string) => `${n} ${w}${n === 1 ? '' : 's'}`
function preview(now: number): string {
  const st = status()
  const counts = st.stats
    ? [plural(st.stats.prompts, 'prompt'), plural(st.stats.tools, 'tool'), ...(st.stats.agents ? [plural(st.stats.agents, 'agent')] : [])].join(' · ')
    : undefined
  const state = counts ? [st.model, counts].filter(Boolean).join(' · ') : st.model ? `Claude Code · ${st.model}` : 'Claude Code'
  const mins = Math.max(0, Math.floor((now - st.startedAt) / 60000))
  const dur = mins < 60 ? `${mins}m` : `${Math.floor(mins / 60)}h ${String(mins % 60).padStart(2, '0')}m`
  const image = S.imageKey === 'mascot_pixel' ? `animated robot (${IMAGE[st.details] ?? 'tools'}.gif)` : S.imageKey || 'none'
  return [
    'What Discord gets from this session right now:',
    `  details: ${st.details}`,
    `  state:   ${state}`,
    `  image:   ${image}`,
    `  hover:   Made by Swalla${st.stats ? ` · ${dur} session` : ''}`,
    '  button:  Get ClaudeStatus',
    'Nothing else is sent.',
  ].join('\n')
}

// Starts once per module life; concurrent callers share the same promise.
function ensureStarted($: EngineInterface, initial: Details): Promise<void> {
  if (S.ended) return Promise.resolve() // session.end was seen: never restart
  S.started ??= init($, initial)
  return S.started
}

export const register: Register = (on, options) => {
  S.clientId = String(options.discord_client_id ?? '')
  S.imageKey = String(options.large_image_key ?? '')
  // On by default; numbers only. Off when the user sets it to false.
  S.showStats = !(options.show_session_stats === false || options.show_session_stats === 'false')

  on('session.start', async ($, e, next) => {
    const result = await next(e)
    if (S.ended) {
      S.ended = false // a new session in the same module after session.end: start over
      S.started = undefined
      S.stats = { prompts: 0, tools: 0, agents: 0 }
    }
    await ensureStarted($, 'Session started')
    return result
  }).catch(($, e, next) => next(e))

  on('command.run', { command: 'presence' }, async ($, e) => {
    await ensureStarted($, 'Waiting for you') // after a reload the session is usually idle here
    const arg = e.args.trim().toLowerCase()
    if (arg === 'on' || arg === 'off') {
      await savePause($, S.dataDir, arg === 'off')
    } else if (arg === 'preview') {
      return { text: preview(await $.clock.now()) }
    } else if (arg !== 'status' && arg !== '') return { text: 'Usage: /presence on | off | status | preview' }
    const live = S.dataDir ? await countLive($, S.dataDir) : 0
    const state = S.dataDir && (await readControl($, S.dataDir)) === true ? 'paused' : 'live'
    return { text: `Discord presence is ${state} (${live} active session${live === 1 ? '' : 's'})` }
  })

  on('turn.start', async ($, e, next) => {
    await ensureStarted($, 'Thinking')
    // Subagent turns (agentId) must not touch the timer or the status.
    if (e.agentId === undefined) {
      S.current = 'Thinking'
      S.stats.prompts++
      S.since = await $.clock.now()
      S.model = await readModel($)
      await setStatus($, S.statusPath, status())
    }
    return next(e)
  }).catch(($, e, next) => next(e))

  on('tool.call', async ($, e, next) => {
    const details = toolDetails(e.tool) // only the tool's name is read, never its arguments
    await ensureStarted($, details)
    S.current = details // `since` stays: the timer counts the whole turn
    S.stats.tools++
    if (e.tool === 'Agent') S.stats.agents++ // a new subagent; only the name is compared
    await setStatus($, S.statusPath, status())
    return next(e)
  }).catch(($, e, next) => next(e))

  on('turn.complete', async ($, e, next) => {
    const done = await next(e)
    await ensureStarted($, 'Waiting for you')
    if (e.agentId === undefined) {
      S.current = 'Waiting for you'
      S.since = await $.clock.now()
      await setStatus($, S.statusPath, status())
    }
    return done
  }).catch(($, e, next) => next(e))

  on('session.end', async ($, e, next) => {
    // After /clear the session continues: do nothing.
    if (e.reason !== 'clear') {
      S.ended = true
      S.beat?.cancel()
      if (S.statusPath) await $.fs.remove(S.statusPath).catch(() => {})
    }
    return next(e)
  }).catch(($, e, next) => next(e))
}
