//! What Discord gets to see. PRIVACY: second lock, after the Details type in the mod.
use serde_json::{json, Value};

/// The only strings that may ever go to Discord as `details`.
pub const ALLOWED_DETAILS: [&str; 12] = [
    "Session started",
    "Thinking",
    "Waiting for you",
    "Writing code",
    "Reading code",
    "Running commands",
    "Browsing the web",
    "Running agents",
    "Planning",
    "Using a skill",
    "Using tools",
    // Legacy: written by older versions of the mod; treated like a work category.
    "Working",
];
/// The fixed part of `state`; a validated model label may be appended.
pub const STATE: &str = "Claude Code";

/// Model families that may be shown.
const FAMILIES: [&str; 5] = ["Opus", "Sonnet", "Haiku", "Fable", "Mythos"];

/// Returns the allowed string, or None for anything outside the whitelist.
pub fn allowed(details: &str) -> Option<&'static str> {
    ALLOWED_DETAILS.iter().find(|a| **a == details).copied()
}

/// True for the work categories (and legacy "Working"): everything except the three base states.
pub fn is_work(details: &str) -> bool {
    allowed(details).is_some() && !matches!(details, "Session started" | "Thinking" | "Waiting for you")
}

/// Accepts exactly "<Family> <major>[.<minor>]" (1-2 digits each); anything else is dropped.
pub fn valid_model(model: &str) -> Option<String> {
    let (family, version) = model.split_once(' ')?;
    if !FAMILIES.contains(&family) {
        return None;
    }
    let (major, minor) = match version.split_once('.') {
        Some((a, b)) => (a, Some(b)),
        None => (version, None),
    };
    let digits = |t: &str| (1..=2).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_digit());
    if !digits(major) || minor.is_some_and(|m| !digits(m)) {
        return None;
    }
    Some(model.to_string())
}

/// The default asset key of the crowned app. With it, each status gets its own animated
/// robot, served from this repository. A custom key (your own app) is used as is.
pub const DEFAULT_IMAGE_KEY: &str = "mascot_pixel";
const IMAGE_BASE: &str = "https://raw.githubusercontent.com/halilekc6/crowned/main/assets/presence/";

/// Fixed image file per allowed `details`.
fn status_image(details: &str) -> &'static str {
    match details {
        "Session started" => "started",
        "Thinking" => "thinking",
        "Waiting for you" => "waiting",
        "Writing code" => "writing",
        "Reading code" => "reading",
        "Running commands" => "running",
        "Browsing the web" => "web",
        "Running agents" => "agents",
        "Planning" => "planning",
        "Using a skill" => "skill",
        _ => "tools",
    }
}

/// Session counters (opt-in). Only plain numbers; each is capped.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Stats {
    pub prompts: u32,
    pub tools: u32,
    pub agents: u32,
}
pub const MAX_COUNT: u32 = 99_999;

fn plural(n: u32, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// "12 prompts · 48 tools · 3 agents" (agents only when > 0).
pub fn stats_text(s: &Stats) -> String {
    let mut parts = vec![plural(s.prompts, "prompt", "prompts"), plural(s.tools, "tool", "tools")];
    if s.agents > 0 {
        parts.push(plural(s.agents, "agent", "agents"));
    }
    parts.join(" \u{b7} ")
}

/// Extra context for the card, all computed by the helper itself.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Extras {
    /// Live Claude Code sessions; 2 or more shows as "(2 of 2)".
    pub sessions: usize,
    /// Minutes since the shown session started; only used together with stats.
    pub session_minutes: Option<u64>,
}

/// "45m" or "1h 05m".
pub fn duration_text(minutes: u64) -> String {
    let minutes = minutes.min(99 * 60 + 59);
    if minutes < 60 { format!("{minutes}m") } else { format!("{}h {:02}m", minutes / 60, minutes % 60) }
}

/// Attribution: fixed in the code, never from configuration or files.
pub const LARGE_TEXT: &str = "Made by Swalla";
pub const BUTTON_LABEL: &str = "Get ClaudeStatus";
pub const REPO_URL: &str = "https://github.com/Crazy/ClaudeStatus";

/// Builds the activity, or None if `details` is not on the whitelist.
/// An invalid `model` is ignored (state stays "Claude Code").
/// `image_key` is the asset name from the Developer Portal; empty = no image.
/// `stats` (opt-in) replaces "Claude Code" in `state` by the session counters.
#[cfg(test)]
pub fn build_activity(details: &str, start_ms: u64, model: Option<&str>, image_key: &str, stats: Option<&Stats>) -> Option<Value> {
    build_activity_with(details, start_ms, model, image_key, stats, Extras::default())
}

/// Like `build_activity`, plus the session count and (with stats) the session duration in the hover text.
pub fn build_activity_with(
    details: &str,
    start_ms: u64,
    model: Option<&str>,
    image_key: &str,
    stats: Option<&Stats>,
    extras: Extras,
) -> Option<Value> {
    let details = allowed(details)?;
    let model = model.and_then(valid_model);
    let state = match (stats, model) {
        (Some(s), Some(m)) => format!("{m} \u{b7} {}", stats_text(s)),
        (Some(s), None) => stats_text(s),
        (None, Some(m)) => format!("{STATE} \u{b7} {m}"),
        (None, None) => STATE.to_string(),
    };
    let large_text = match (stats, extras.session_minutes) {
        (Some(_), Some(m)) => format!("{LARGE_TEXT} \u{b7} {} session", duration_text(m)),
        _ => LARGE_TEXT.to_string(),
    };
    let mut assets = json!({ "large_text": large_text });
    if image_key == DEFAULT_IMAGE_KEY {
        assets["large_image"] = json!(format!("{IMAGE_BASE}{}.gif", status_image(details)));
    } else if !image_key.is_empty() {
        assets["large_image"] = json!(image_key);
    }
    let mut activity = json!({
        "details": details,
        "state": state,
        "timestamps": { "start": start_ms },
        "assets": assets,
        "buttons": [{ "label": BUTTON_LABEL, "url": REPO_URL }]
    });
    if extras.sessions >= 2 {
        let n = extras.sessions.min(99);
        activity["party"] = json!({ "id": "crowned", "size": [n, n] });
    }
    Some(activity)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_exactly_the_allowed_texts() {
        assert_eq!(ALLOWED_DETAILS.len(), 12);
        for d in ALLOWED_DETAILS {
            assert_eq!(build_activity(d, 1, None, "k", None).unwrap()["details"], d);
        }
        for bad in [
            "Working ", "working", "", "Used Bash", "Thinking\n", "Waiting for you!", "Writing code ", "writing code",
            "Reading Code", "Running command", "Using tool", "Bash",
        ] {
            assert!(build_activity(bad, 1, None, "k", None).is_none(), "{bad:?} must not pass");
        }
    }

    #[test]
    fn work_categories() {
        for d in ["Writing code", "Reading code", "Running commands", "Browsing the web", "Running agents", "Planning", "Using a skill", "Using tools", "Working"] {
            assert!(is_work(d), "{d}");
        }
        for d in ["Session started", "Thinking", "Waiting for you", "bogus", ""] {
            assert!(!is_work(d), "{d}");
        }
    }

    #[test]
    fn model_validation() {
        for ok in ["Opus 5.5", "Sonnet 5", "Haiku 4.5", "Fable 10", "Mythos 12.10"] {
            assert_eq!(valid_model(ok).as_deref(), Some(ok));
        }
        for bad in [
            "Opus 5.5 (1M)", "GPT 5", "Opus 5.5.1", "../etc", "", "Opus", "Opus ", "opus 5.5", "Opus  5", "Opus 100",
            "Opus 5.", "Opus .5", "Opus 5.555", " Opus 5", "Opus 5\n", "Opus 5,5", "Opus -5", "Opus 5.5 ",
        ] {
            assert_eq!(valid_model(bad), None, "{bad:?} must not pass");
        }
    }

    #[test]
    fn state_text() {
        let s = |m| build_activity("Thinking", 1, m, "k", None).unwrap()["state"].as_str().unwrap().to_string();
        assert_eq!(s(None), "Claude Code");
        assert_eq!(s(Some("Opus 5.5")), "Claude Code \u{b7} Opus 5.5");
        assert_eq!(s(Some("Sonnet 5")), "Claude Code \u{b7} Sonnet 5");
        assert_eq!(s(Some("Opus 5.5 (1M)")), "Claude Code");
        assert_eq!(s(Some("../etc")), "Claude Code");
        assert_eq!(s(Some("")), "Claude Code");
    }

    #[test]
    fn fixed_fields() {
        let a = build_activity("Working", 42, None, "my_key", None).unwrap();
        assert_eq!(a["state"], "Claude Code");
        assert_eq!(a["timestamps"]["start"], 42);
        assert_eq!(a["assets"]["large_image"], "my_key");
        assert_eq!(a["assets"]["large_text"], "Made by Swalla");
    }

    #[test]
    fn exactly_one_fixed_button() {
        let a = build_activity("Thinking", 1, None, "k", None).unwrap();
        let buttons = a["buttons"].as_array().unwrap();
        assert_eq!(buttons.len(), 1);
        assert_eq!(buttons[0]["label"], "Get ClaudeStatus");
        assert_eq!(buttons[0]["url"], "https://github.com/Crazy/ClaudeStatus");
    }

    #[test]
    fn empty_image_key_keeps_large_text() {
        let a = build_activity("Thinking", 1, None, "", None).unwrap();
        assert!(a["assets"].get("large_image").is_none());
        assert_eq!(a["assets"]["large_text"], "Made by Swalla");
    }

    #[test]
    fn no_other_fields() {
        let a = build_activity("Working", 1, Some("Opus 5.5"), "k", None).unwrap();
        let mut keys: Vec<_> = a.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, ["assets", "buttons", "details", "state", "timestamps"]);
    }

    #[test]
    fn default_key_gives_a_fixed_image_per_status() {
        for d in ALLOWED_DETAILS {
            let a = build_activity(d, 1, None, DEFAULT_IMAGE_KEY, None).unwrap();
            let url = a["assets"]["large_image"].as_str().unwrap();
            assert!(url.starts_with(IMAGE_BASE) && url.ends_with(".gif"), "{url}");
            let name = &url[IMAGE_BASE.len()..url.len() - 4];
            assert!(name.bytes().all(|b| b.is_ascii_lowercase()), "{name}");
        }
        let img = |d| build_activity(d, 1, None, DEFAULT_IMAGE_KEY, None).unwrap()["assets"]["large_image"].clone();
        assert_eq!(img("Waiting for you"), format!("{IMAGE_BASE}waiting.gif"));
        assert_eq!(img("Working"), format!("{IMAGE_BASE}tools.gif"));
    }

    #[test]
    fn stats_replace_claude_code_in_state() {
        let s = Stats { prompts: 12, tools: 48, agents: 0 };
        let st = |m, s: Option<&Stats>| build_activity("Thinking", 1, m, "k", s).unwrap()["state"].as_str().unwrap().to_string();
        assert_eq!(st(Some("Opus 5.5"), Some(&s)), "Opus 5.5 \u{b7} 12 prompts \u{b7} 48 tools");
        assert_eq!(st(None, Some(&s)), "12 prompts \u{b7} 48 tools");
        let one = Stats { prompts: 1, tools: 1, agents: 3 };
        assert_eq!(st(None, Some(&one)), "1 prompt \u{b7} 1 tool \u{b7} 3 agents");
        assert_eq!(st(Some("Opus 5.5"), None), "Claude Code \u{b7} Opus 5.5");
    }

    #[test]
    fn extras_party_and_duration() {
        let st = Stats { prompts: 2, tools: 5, agents: 0 };
        let a = build_activity_with("Thinking", 1, None, "k", Some(&st), Extras { sessions: 2, session_minutes: Some(65) }).unwrap();
        assert_eq!(a["party"]["size"], json!([2, 2]));
        assert_eq!(a["assets"]["large_text"], "Made by Swalla \u{b7} 1h 05m session");
        let b = build_activity_with("Thinking", 1, None, "k", None, Extras { sessions: 1, session_minutes: Some(65) }).unwrap();
        assert!(b.get("party").is_none());
        assert_eq!(b["assets"]["large_text"], "Made by Swalla");
        assert_eq!(duration_text(45), "45m");
        assert_eq!(duration_text(100_000), "99h 59m");
    }
}
