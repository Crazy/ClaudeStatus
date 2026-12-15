import type { EngineInterface } from 'claude-code'

// The pause state lives in two places: $.store (persists across sessions, the mod reads it at start)
// and control.json in the data directory (the helper reads it). Only {"paused":true|false} goes in.

const LIVE_MS = 60_000 // same cutoff as the helper: a session file older than 60 s does not count

export async function writeControl($: EngineInterface, dataDir: string, paused: boolean) {
  try {
    await $.fs.write(`${dataDir}/control.json`, JSON.stringify({ paused }))
  } catch {
    // Fixed line only: never log the error, it could contain a path.
    $.ui.log('ClaudeStatus: writing control.json failed', { to: 'debug' })
  }
}

// The pause state as another session wrote it to control.json; undefined if the file is missing or broken.
export async function readControl($: EngineInterface, dataDir: string): Promise<boolean | undefined> {
  try {
    const raw = await $.fs.read(`${dataDir}/control.json`)
    const v = JSON.parse(typeof raw === 'string' ? raw : '')
    return typeof v?.paused === 'boolean' ? v.paused : undefined
  } catch {
    return undefined
  }
}

// The number of live sessions, for `/presence status`.
export async function countLive($: EngineInterface, dataDir: string): Promise<number> {
  try {
    const now = await $.clock.now()
    const entries = await $.fs.list(dataDir)
    return entries.filter(
      f => f.kind === 'file' && f.name.startsWith('session-') && f.name.endsWith('.json') && now - f.mtimeMs < LIVE_MS,
    ).length
  } catch {
    return 0
  }
}
