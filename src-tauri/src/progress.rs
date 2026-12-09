//! What a long command is doing, told to the panel while it runs (operator, 2026-11-25: "no da para saber si él está
//! trabajando"). `step` emits `command-step` {command, text}; the panel's working note for that command shows it
//! (`src/working.ts`).

use tauri::{AppHandle, Emitter};

/// Tells the panel the step command `command` (its name as typed, without the slash) is on.
pub(crate) fn step(app: &AppHandle, command: &str, text: impl Into<String>) {
    let _ = app.emit("command-step", serde_json::json!({ "command": command, "text": text.into() }));
}
