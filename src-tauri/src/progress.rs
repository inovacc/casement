//! What a long command is doing, told to the panel while it runs (operator, 2026-11-25: "no da para saber si él está
//! trabajando"). `step` emits `command-step` {command, text}; the panel's working note for that command shows it
//! (`src/working.ts`). The last step of each command is also kept in memory, so `/agent status` can say it to a session
//! that cannot see the panel (BUGS `B-agent-cannot-read-a-running-command`).

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter};

/// A step older than this is not said any more: the command that told it has long ended or stopped.
const SAID_FOR: Duration = Duration::from_secs(30 * 60);

/// The last step each command told, and when. Only of this run of the application; nothing here is state to keep.
static LAST: Mutex<BTreeMap<String, (String, Instant)>> = Mutex::new(BTreeMap::new());

/// Tells the panel the step command `command` (its name as typed, without the slash) is on.
pub(crate) fn step(app: &AppHandle, command: &str, text: impl Into<String>) {
    let text = text.into();
    if let Ok(mut last) = LAST.lock() {
        last.insert(command.to_owned(), (text.clone(), Instant::now()));
    }
    let _ = app.emit("command-step", serde_json::json!({ "command": command, "text": text }));
}

/// The last step of each command that told one in the last half hour: command, step, seconds since.
pub(crate) fn last_steps(now: Instant) -> Vec<(String, String, u64)> {
    let Ok(last) = LAST.lock() else { return Vec::new() };
    last.iter()
        .filter_map(|(command, (text, at))| {
            let since = now.saturating_duration_since(*at);
            (since <= SAID_FOR).then(|| (command.clone(), text.clone(), since.as_secs()))
        })
        .collect()
}

/// [`last_steps`] as lines for `/agent status`, or nothing when no command told a step. A step says where a command
/// was, not that it is still running: the line table above says what runs.
pub(crate) fn steps_text(steps: &[(String, String, u64)]) -> Option<String> {
    if steps.is_empty() {
        return None;
    }
    let rows: Vec<String> = steps.iter().map(|(command, text, secs)| format!("  /{command}: {text} ({} ago)", ago(*secs))).collect();
    Some(format!("Last step each command told in the last 30 minutes (it may have ended since):\n{}", rows.join("\n")))
}

/// Seconds as "12 s" or "4 min".
fn ago(secs: u64) -> String {
    if secs < 60 {
        format!("{secs} s")
    } else {
        format!("{} min", secs / 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_step_says_nothing_and_steps_say_their_command_text_and_age() {
        assert_eq!(steps_text(&[]), None);
        let text = steps_text(&[
            ("instagram".into(), "Taking post 1 of 150 off the saved list".into(), 12),
            ("mail".into(), "Reading".into(), 240),
        ])
        .unwrap();
        assert!(text.starts_with("Last step each command told in the last 30 minutes"), "{text}");
        assert!(text.contains("  /instagram: Taking post 1 of 150 off the saved list (12 s ago)"), "{text}");
        assert!(text.contains("  /mail: Reading (4 min ago)"), "{text}");
        assert_eq!(ago(59), "59 s");
        assert_eq!(ago(60), "1 min");
    }

    #[test]
    fn a_step_is_kept_for_half_an_hour_and_the_newest_of_a_command_wins() {
        let at = Instant::now();
        {
            let mut last = LAST.lock().unwrap();
            last.insert("test-old".into(), ("first".into(), at));
            last.insert("test-old".into(), ("second".into(), at));
        }
        let now = last_steps(at + Duration::from_secs(5));
        assert!(now.contains(&("test-old".to_owned(), "second".to_owned(), 5)), "{now:?}");
        let edge = last_steps(at + SAID_FOR);
        assert!(edge.iter().any(|(c, _, s)| c == "test-old" && *s == SAID_FOR.as_secs()), "at the limit it is still said");
        let past = last_steps(at + SAID_FOR + Duration::from_secs(1));
        assert!(!past.iter().any(|(c, ..)| c == "test-old"), "one second past it is not");
        LAST.lock().unwrap().remove("test-old");
    }
}
