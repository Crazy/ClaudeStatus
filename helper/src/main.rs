// crowned-helper: sets the merged status of all Claude Code sessions as Discord Rich Presence.
// Usage: crowned-helper <client_id> <data_dir> <image_key|"">
// Exit codes: 0 = no live sessions left, 2 = wrong arguments, 3 = a helper is already running.
mod frame;
mod ipc;
mod lock;
mod paths;
mod presence;
mod sessions;
mod transport;

use ipc::Conn;
use serde_json::json;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};
use std::{env, process, thread};

/// Without a live session the helper stops after this (Discord then clears the status).
const DEFAULT_IDLE_MS: u64 = 10_000;

/// `control.json` = {"paused":true|false}. Missing or broken: not paused.
fn is_paused(data_dir: &Path) -> bool {
    std::fs::read(data_dir.join("control.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .map_or(false, |v| v["paused"] == true)
}

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() != 4 {
        eprintln!("usage: crowned-helper <client_id> <data_dir> <image_key>");
        process::exit(2);
    }
    let (client_id, data_dir, image_key) = (&args[1], Path::new(&args[2]), args[3].trim());
    let idle_after = Duration::from_millis(
        env::var("CROWNED_IDLE_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(DEFAULT_IDLE_MS),
    );
    let pid = process::id();

    // One helper per computer. Stop silently if another one holds the lock; the mod retries later.
    let _lock = match lock::acquire(&data_dir.join("helper.lock")) {
        Ok(Some(f)) => f,
        Ok(None) => process::exit(3),
        Err(_) => process::exit(2),
    };

    let mut conn: Option<Conn> = None;
    let mut last_sent = String::new();
    let mut nonce: u64 = 0;
    let mut idle_since = Instant::now();

    loop {
        // Parent (Claude Code) gone? Then we are orphaned: stop silently.
        // Windows has no std equivalent here; there the helper stops via the idle rule below.
        #[cfg(unix)]
        if std::os::unix::process::parent_id() == 1 {
            return;
        }

        // Check every second whether Discord silently closed the socket.
        if let Some(c) = conn.as_mut() {
            if !c.alive() {
                conn = None;
            }
        }

        let merged = sessions::aggregate(&sessions::read_dir(data_dir, SystemTime::now()));
        let Some(sessions::Merged { details, since: start_ms, model, stats, started_at, sessions: live }) = merged else {
            if idle_since.elapsed() >= idle_after {
                return; // `conn` is dropped: the socket closes, Discord clears the status
            }
            thread::sleep(Duration::from_secs(1));
            continue;
        };
        idle_since = Instant::now();

        // Pause = close the connection; Discord clears the status immediately. On resume
        // the loop below reconnects and sets the merged status.
        if is_paused(data_dir) {
            conn = None;
            last_sent.clear();
            thread::sleep(Duration::from_secs(1));
            continue;
        }

        if conn.is_none() {
            conn = Conn::connect(client_id);
            last_sent.clear(); // resend the status after reconnecting
            if conn.is_none() {
                // Discord is not running: retry silently.
                thread::sleep(Duration::from_secs(5));
                continue;
            }
        }

        let now_ms = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        let extras = presence::Extras {
            sessions: live,
            session_minutes: started_at.map(|t| now_ms.saturating_sub(t) / 60_000),
        };
        let key = format!("{details}|{start_ms}|{}|{stats:?}|{extras:?}", model.as_deref().unwrap_or(""));
        if key != last_sent {
            let Some(activity) = presence::build_activity_with(details, start_ms, model.as_deref(), image_key, stats.as_ref(), extras) else {
                last_sent = key;
                continue;
            };
            nonce += 1;
            let payload = json!({
                "cmd": "SET_ACTIVITY",
                "args": { "pid": pid, "activity": activity },
                "nonce": format!("{pid}-{nonce}")
            });
            let c = conn.as_mut().unwrap();
            match c.request(&payload) {
                Ok(reply) => {
                    // Never log the reply itself: only ok, or the error code.
                    if reply["evt"] == "ERROR" {
                        eprintln!("SET_ACTIVITY error {}", reply["data"]["code"].as_u64().unwrap_or(0));
                    } else {
                        eprintln!("SET_ACTIVITY ok");
                    }
                    last_sent = key;
                }
                Err(e) => {
                    eprintln!("connection lost ({})", ipc::reason(&e));
                    conn = None;
                    continue;
                }
            }
        }
        thread::sleep(Duration::from_secs(1));
    }
}
