//! Multiple Claude Code sessions at once: each session writes `session-<id>.json` in the
//! data directory; the helper merges the live sessions into one status for Discord.
use crate::presence;
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::time::SystemTime;

/// A session counts as alive as long as its file is less than 60 s old (heartbeat: 15 s).
pub const ALIVE_MS: u64 = 60_000;

/// Plausible `since`: positive and at most this far in the future (clock skew).
const MAX_FUTURE_MS: u64 = 5 * 60_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub details: String,
    /// Start of the current phase (validated); falls back to the session start.
    pub since: u64,
    /// Raw model from the file; validated in `aggregate`.
    pub model: Option<String>,
    /// Opt-in session counters, already validated.
    pub stats: Option<presence::Stats>,
    /// Session start (plausible), for the duration in the hover text.
    pub started_at: Option<u64>,
    pub age_ms: u64,
}

/// The merged status that goes to Discord.
#[derive(Debug, Clone, PartialEq)]
pub struct Merged {
    pub details: &'static str,
    pub since: u64,
    pub model: Option<String>,
    pub stats: Option<presence::Stats>,
    pub started_at: Option<u64>,
    /// Number of live sessions.
    pub sessions: usize,
}

/// Priority with multiple sessions: any work category (incl. legacy Working) > Thinking
/// > Waiting for you > Session started.
fn rank(details: &str) -> u8 {
    if presence::is_work(details) {
        return 4;
    }
    match details {
        "Thinking" => 3,
        "Waiting for you" => 2,
        "Session started" => 1,
        _ => 0,
    }
}

/// Merges the live sessions: the highest-ranked one wins, ties go to the most recent `since`.
/// Its details, since and model are used. None without a live session.
/// Stale files and strings outside the whitelist do not count.
pub fn aggregate(entries: &[Entry]) -> Option<Merged> {
    let live = entries.iter().filter(|e| e.age_ms <= ALIVE_MS && presence::allowed(&e.details).is_some()).count();
    entries
        .iter()
        .filter(|e| e.age_ms <= ALIVE_MS)
        .filter_map(|e| presence::allowed(&e.details).map(|d| (d, e)))
        .max_by_key(|(d, e)| (rank(d), e.since))
        .map(|(details, e)| Merged {
            details,
            since: e.since,
            model: e.model.as_deref().and_then(presence::valid_model),
            stats: e.stats,
            started_at: e.started_at,
            sessions: live,
        })
}

/// `"stats":{"prompts":n,"tools":n,"agents":n}`: only plain integers up to MAX_COUNT; anything else drops the stats.
fn read_stats(v: &Value) -> Option<presence::Stats> {
    let o = v.get("stats")?.as_object()?;
    let n = |k: &str| o.get(k)?.as_u64().filter(|n| *n <= presence::MAX_COUNT as u64).map(|n| n as u32);
    Some(presence::Stats { prompts: n("prompts")?, tools: n("tools")?, agents: n("agents")? })
}

/// Reads all `session-*.json` from the data directory. Broken or unreadable files are skipped.
pub fn read_dir(dir: &Path, now: SystemTime) -> Vec<Entry> {
    let Ok(rd) = fs::read_dir(dir) else { return Vec::new() };
    let now_ms = now.duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    let mut out = Vec::new();
    for item in rd.flatten() {
        let name = item.file_name();
        let name = name.to_string_lossy();
        if !(name.starts_with("session-") && name.ends_with(".json")) {
            continue;
        }
        let Ok(text) = fs::read_to_string(item.path()) else { continue };
        let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
        let Some(details) = v["details"].as_str() else { continue };
        let plausible = |t: u64| t > 0 && t <= now_ms.saturating_add(MAX_FUTURE_MS);
        let since = v["since"].as_u64().filter(|t| plausible(*t));
        let Some(since) = since.or_else(|| v["startedAt"].as_u64()) else { continue };
        let age_ms = item
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|m| now.duration_since(m).ok())
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        out.push(Entry {
            details: details.to_string(),
            since,
            model: v["model"].as_str().map(str::to_string),
            stats: read_stats(&v),
            started_at: v["startedAt"].as_u64().filter(|t| plausible(*t)),
            age_ms,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(details: &str, since: u64, age_ms: u64) -> Entry {
        Entry { details: details.into(), since, model: None, stats: None, started_at: None, age_ms }
    }

    fn em(details: &str, since: u64, model: &str) -> Entry {
        Entry { details: details.into(), since, model: Some(model.into()), stats: None, started_at: None, age_ms: 0 }
    }

    fn pair(m: Option<Merged>) -> Option<(&'static str, u64)> {
        m.map(|m| (m.details, m.since))
    }

    #[test]
    fn no_sessions_gives_none() {
        assert_eq!(aggregate(&[]), None);
    }

    #[test]
    fn stale_session_does_not_count() {
        assert_eq!(aggregate(&[e("Writing code", 1, ALIVE_MS + 1)]), None);
        assert_eq!(pair(aggregate(&[e("Writing code", 1, ALIVE_MS)])), Some(("Writing code", 1)));
    }

    #[test]
    fn text_outside_whitelist_does_not_count() {
        assert_eq!(aggregate(&[e("Used Bash", 1, 0), e("working", 2, 0)]), None);
        assert_eq!(pair(aggregate(&[e("Used Bash", 1, 0), e("Thinking", 5, 0)])), Some(("Thinking", 5)));
    }

    #[test]
    fn precedence_work_thinking_waiting_started() {
        for work in ["Writing code", "Reading code", "Running commands", "Using tools", "Working"] {
            let all = [e("Session started", 1, 0), e("Waiting for you", 2, 0), e("Thinking", 3, 0), e(work, 4, 0)];
            assert_eq!(aggregate(&all).unwrap().details, work);
        }
        let all = [e("Session started", 1, 0), e("Waiting for you", 2, 0), e("Thinking", 3, 0)];
        assert_eq!(aggregate(&all).unwrap().details, "Thinking");
        assert_eq!(aggregate(&all[..2]).unwrap().details, "Waiting for you");
        assert_eq!(aggregate(&all[..1]).unwrap().details, "Session started");
    }

    #[test]
    fn work_beats_thinking_even_if_older() {
        let all = [e("Thinking", 900, 0), e("Planning", 100, 0)];
        assert_eq!(pair(aggregate(&all)), Some(("Planning", 100)));
    }

    #[test]
    fn tie_goes_to_most_recent_since() {
        let all = [e("Writing code", 500, 0), e("Reading code", 700, 0), e("Writing code", 900, ALIVE_MS + 1)];
        assert_eq!(pair(aggregate(&all)), Some(("Reading code", 700)));
        let all = [e("Waiting for you", 10, 0), e("Waiting for you", 20, 0)];
        assert_eq!(pair(aggregate(&all)), Some(("Waiting for you", 20)));
    }

    #[test]
    fn model_comes_from_the_winning_session_and_is_validated() {
        let all = [em("Thinking", 100, "Sonnet 5"), em("Writing code", 50, "Opus 5.5")];
        assert_eq!(aggregate(&all).unwrap().model.as_deref(), Some("Opus 5.5"));
        let all = [em("Writing code", 50, "Opus 5.5 (1M)"), em("Thinking", 100, "Sonnet 5")];
        assert_eq!(aggregate(&all).unwrap().model, None);
        assert_eq!(aggregate(&[e("Thinking", 1, 0)]).unwrap().model, None);
    }

    #[test]
    fn read_dir_skips_broken_and_foreign_files() {
        let dir = std::env::temp_dir().join(format!("crw-sess-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("session-a.json"), r#"{"details":"Working","startedAt":7}"#).unwrap();
        fs::write(dir.join("session-b.json"), "{ broken").unwrap();
        fs::write(dir.join("session-c.json"), r#"{"details":"Working"}"#).unwrap();
        fs::write(dir.join("control.json"), r#"{"details":"Working","startedAt":1}"#).unwrap();
        let got = read_dir(&dir, SystemTime::now());
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].details.as_str(), got[0].since), ("Working", 7));
        assert!(read_dir(&dir.join("does-not-exist"), SystemTime::now()).is_empty());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn read_dir_validates_since_and_reads_model() {
        let dir = std::env::temp_dir().join(format!("crw-sess2-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let now = SystemTime::now();
        let now_ms = now.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_millis() as u64;
        let w = |n: &str, body: String| fs::write(dir.join(format!("session-{n}.json")), body).unwrap();
        w("ok", format!(r#"{{"details":"Thinking","startedAt":5,"since":{},"model":"Opus 5.5"}}"#, now_ms - 1000));
        w("zero", r#"{"details":"Thinking","startedAt":5,"since":0}"#.into());
        w("future", format!(r#"{{"details":"Thinking","startedAt":6,"since":{}}}"#, now_ms + 3_600_000));
        w("none", r#"{"details":"Thinking","startedAt":8}"#.into());
        let mut got = read_dir(&dir, now);
        got.sort_by_key(|g| g.since);
        let sinces: Vec<u64> = got.iter().map(|g| g.since).collect();
        assert_eq!(sinces, [5, 6, 8, now_ms - 1000]);
        assert_eq!(got[3].model.as_deref(), Some("Opus 5.5"));
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn read_dir_reads_only_valid_stats() {
        let dir = std::env::temp_dir().join(format!("crw-sess3-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let w = |n: &str, body: &str| fs::write(dir.join(format!("session-{n}.json")), body).unwrap();
        w("a", r#"{"details":"Thinking","startedAt":1,"stats":{"prompts":3,"tools":9,"agents":1}}"#);
        w("b", r#"{"details":"Thinking","startedAt":2,"stats":{"prompts":"3","tools":9,"agents":1}}"#);
        w("c", r#"{"details":"Thinking","startedAt":3,"stats":{"prompts":3,"tools":100000,"agents":1}}"#);
        w("d", r#"{"details":"Thinking","startedAt":4,"stats":{"prompts":-1,"tools":9,"agents":1}}"#);
        w("e", r#"{"details":"Thinking","startedAt":5}"#);
        let mut got = read_dir(&dir, SystemTime::now());
        got.sort_by_key(|g| g.since);
        let stats: Vec<_> = got.iter().map(|g| g.stats).collect();
        assert_eq!(stats[0], Some(presence::Stats { prompts: 3, tools: 9, agents: 1 }));
        assert!(stats[1..].iter().all(|s| s.is_none()));
        fs::remove_dir_all(&dir).ok();
    }
}
