//! The panel's secret filter for what the person types (`PanelHost.secretFilter`, Lumi `spec/10` R-10.60, R-10.61).
//!
//! The panel hands each message to [`lumi_secret_read`] before it draws, remembers or sends it. A message with a finding
//! is held here, in memory only, under an id; the panel shows the kinds and asks the person, and [`lumi_secret_choose`]
//! answers the text that goes on. The value never leaves this process: the panel sees kinds and the text with the mark in
//! each value's place. The turn runs the same filter again (`engine.rs`), so nothing here is the only guard.
//!
//! Casement offers cover and hold. Storing the value in the vault is not built
//! (BUGS `B-lumi-held-secret-cannot-go-to-the-vault`), so `store` is always false and a `store` choice answers nothing.

use std::sync::Mutex;

use lumi::host::secret_filter::{Choice, Held, Screened, VaultState};
use serde::Serialize;

/// The most messages held at once. The panel holds one at a time and drops it on every way out; the bound is for a
/// panel that went away without saying so, so that a typed secret does not stay in memory.
const HELD_MAX: usize = 4;

/// The held messages, oldest first, each under the id the panel was given.
#[derive(Default)]
pub(crate) struct HeldMessages(Mutex<Vec<(String, Held)>>);

/// What the panel is told about a held message: never the value, its length or its place.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub(crate) struct HeldAnswer {
    id: String,
    kinds: Vec<String>,
    store: bool,
}

/// A kind in the person's words, in the language of the panel (`locale`: `en`, `es`, `pt-BR`); a kind with no words yet
/// is its code with the separators as spaces, so `github.token` is shown as `github token`.
fn words(kind: &str, locale: &str) -> String {
    let known = match (kind, locale) {
        ("payment_card", "es") => "tarjeta de pago",
        ("payment_card", "pt-BR") => "cartão de pagamento",
        ("credential", "es") => "credencial",
        ("credential", "pt-BR") => "credencial",
        ("private_key", "es") => "clave privada",
        ("private_key", "pt-BR") => "chave privada",
        _ => return kind.replace(['_', '-', '.'], " "),
    };
    known.to_owned()
}

/// Keeps `held` under `id`, dropping the oldest past [`HELD_MAX`].
fn keep(held: &mut Vec<(String, Held)>, id: String, message: Held) {
    held.push((id, message));
    if held.len() > HELD_MAX {
        let extra = held.len() - HELD_MAX;
        held.drain(..extra);
    }
}

/// Takes the message held under `id` out, when there is one.
fn take(held: &mut Vec<(String, Held)>, id: &str) -> Option<Held> {
    let at = held.iter().position(|(key, _)| key == id)?;
    Some(held.remove(at).1)
}

/// The text that goes on for `choice`, or `None` when none does (`hold`, `store`, an unknown word).
fn chosen(message: Held, choice: &str) -> Option<String> {
    match choice {
        "redact" => message.apply(Choice::Redact).ok().map(|applied| applied.text),
        _ => None,
    }
}

/// Reads what the person is about to send: `None` when nothing was found, else the held message's id and kinds.
/// An error says the filter could not run; the panel then sends nothing.
#[tauri::command]
pub(crate) fn lumi_secret_read(
    state: tauri::State<'_, HeldMessages>,
    store: tauri::State<'_, crate::theme::Store>,
    text: String,
) -> Result<Option<HeldAnswer>, String> {
    let screened = crate::secret_rules::filter()
        .screen_message(&text, VaultState::Unavailable)
        .map_err(|e| e.code().unwrap_or("host.secret_filter_failed").to_owned())?;
    let Screened::Held(message) = screened else { return Ok(None) };
    let id = ulid::Ulid::new().to_string();
    let locale = store.0.lock().map(|s| s.lumi_locale()).unwrap_or_else(|_| "en".to_owned());
    let kinds = message.kinds().iter().map(|k| words(&k.to_string(), &locale)).collect();
    keep(&mut state.0.lock().unwrap_or_else(|e| e.into_inner()), id.clone(), message);
    Ok(Some(HeldAnswer { id, kinds, store: false }))
}

/// The person's choice for the message held under `id`: the text that goes on, or `None` when none does. The message is
/// forgotten whatever the choice; an id that is not held answers `None`.
#[tauri::command]
pub(crate) fn lumi_secret_choose(state: tauri::State<'_, HeldMessages>, id: String, choice: String) -> Option<String> {
    let message = take(&mut state.0.lock().unwrap_or_else(|e| e.into_inner()), &id)?;
    chosen(message, &choice)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A held message from the application's own filter; the text is built at run time so that no credential-shaped
    /// literal sits in the repository.
    fn held() -> (String, Held) {
        let secret = format!("gh{}_{}", "p", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8");
        let text = format!("use {secret} for the push");
        match crate::secret_rules::filter().screen_message(&text, VaultState::Unavailable).expect("the filter runs") {
            Screened::Held(message) => (secret, message),
            Screened::Clean(_) => panic!("the filter found nothing in a message that holds a token"),
        }
    }

    #[test]
    fn redact_answers_the_text_without_the_value_and_the_other_choices_answer_none() {
        let (secret, message) = held();
        let text = chosen(message, "redact").expect("redact answers a text");
        assert!(!text.contains(&secret) && text.starts_with("use ") && text.ends_with(" for the push"));
        assert_eq!(chosen(held().1, "hold"), None);
        assert_eq!(chosen(held().1, "store"), None);
        assert_eq!(chosen(held().1, ""), None);
    }

    #[test]
    fn a_held_message_is_taken_once_and_the_oldest_goes_past_the_bound() {
        let mut list = Vec::new();
        for n in 0..=HELD_MAX {
            keep(&mut list, format!("id{n}"), held().1);
        }
        assert_eq!(list.len(), HELD_MAX);
        assert!(take(&mut list, "id0").is_none(), "the oldest was dropped at the bound");
        assert!(take(&mut list, "id1").is_some());
        assert!(take(&mut list, "id1").is_none(), "a message is taken once");
        assert!(take(&mut list, "").is_none());
    }

    #[test]
    fn a_kind_is_shown_in_words() {
        assert_eq!(words("payment_card", "en"), "payment card");
        assert_eq!(words("payment_card", "es"), "tarjeta de pago");
        assert_eq!(words("private_key", "pt-BR"), "chave privada");
        assert_eq!(words("github.token", "es"), "github token");
        assert_eq!(words("", "en"), "");
    }
}
