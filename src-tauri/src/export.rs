//! "Export conversation" (operator, 2026-11-26; specs H-191, LIB-70), the host's half: the panel turns the open
//! conversation into Markdown, plain text or JSON and hands the text here; Casement asks Windows' own save dialog where it
//! goes and writes it there. Never a fixed path, nothing leaves the machine, and nothing is written when the person
//! closes the dialog. Which messages go in (tool steps, a peer's text, the secret filter) is the library's open question,
//! not decided here.

use std::path::PathBuf;

/// The formats the panel may hand over, with the dialog's filter and the file's extension.
pub(crate) fn format(name: &str) -> Option<(&'static str, &'static str)> {
    match name {
        "markdown" | "md" => Some(("Markdown", "md")),
        "text" | "txt" => Some(("Plain text", "txt")),
        "json" => Some(("JSON", "json")),
        _ => None,
    }
}

/// The name the dialog proposes: the conversation's title without characters Windows refuses, cut to 80, with the
/// format's extension; "Lumi conversation" when nothing is left.
pub(crate) fn suggested(title: &str, ext: &str) -> String {
    let clean: String = title
        .chars()
        .map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let base: String = clean.trim_end_matches(['.', ' ']).chars().take(80).collect();
    let base = if base.is_empty() { "Lumi conversation".to_owned() } else { base };
    format!("{base}.{ext}")
}

/// What one export ended in, for the panel to say.
#[derive(serde::Serialize, Debug, PartialEq, Eq)]
#[serde(tag = "outcome", rename_all = "lowercase")]
pub(crate) enum Saved {
    Saved { path: String, bytes: usize },
    Cancelled,
}

/// Writes `text` to the place the person chose in the save dialog.
pub(crate) fn write_to(path: Option<PathBuf>, text: &str) -> Result<Saved, String> {
    let Some(path) = path else { return Ok(Saved::Cancelled) };
    std::fs::write(&path, text.as_bytes()).map_err(|e| format!("The file could not be written: {e}"))?;
    Ok(Saved::Saved { path: path.display().to_string(), bytes: text.len() })
}

/// The panel's export: opens the system save dialog, owned by Casement's window, and writes the text where the person
/// chose. Answers `cancelled` when the dialog is closed.
#[tauri::command]
pub(crate) async fn conversation_save(window: tauri::WebviewWindow, title: String, format: String, text: String) -> Result<Saved, String> {
    let Some((label, ext)) = self::format(&format) else {
        return Err(format!("Export knows markdown, text and json; not `{format}`."));
    };
    let name = suggested(&title, ext);
    let chosen = tauri::async_runtime::spawn_blocking(move || {
        rfd::FileDialog::new().set_parent(&window).set_title("Export conversation").set_file_name(&name).add_filter(label, &[ext]).save_file()
    })
    .await
    .map_err(|e| e.to_string())?;
    write_to(chosen, &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_formats_and_no_other() {
        assert_eq!(format("markdown"), Some(("Markdown", "md")));
        assert_eq!(format("text"), Some(("Plain text", "txt")));
        assert_eq!(format("json"), Some(("JSON", "json")));
        assert_eq!(format("pdf"), None, "PDF is not offered");
    }

    #[test]
    fn the_proposed_name_is_the_title_windows_accepts() {
        assert_eq!(suggested("Chats de Agilize: 12/10 a 26/11?", "md"), "Chats de Agilize 12 10 a 26 11.md");
        assert_eq!(suggested("  ...  ", "txt"), "Lumi conversation.txt");
        assert_eq!(suggested(&"x".repeat(200), "json").len(), 85);
    }

    #[test]
    fn a_closed_dialog_writes_nothing_and_a_chosen_place_gets_the_text() {
        assert_eq!(write_to(None, "hola").unwrap(), Saved::Cancelled);
        let dir = std::env::temp_dir().join(format!("casement-export-{}", ulid::Ulid::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("c.md");
        let got = write_to(Some(file.clone()), "# Lumi\n\nhola").unwrap();
        assert_eq!(got, Saved::Saved { path: file.display().to_string(), bytes: 12 });
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "# Lumi\n\nhola");
        std::fs::remove_dir_all(dir).ok();
    }
}
