//! `/vault from-chat` (operator, 2026-12-16; `docs/BACKLOG.md` B-143): a sign-in someone sent the person in a chat goes into
//! the vault by Casement's own code. The open WhatsApp chat's last message that carries a password ("senha") is read in the
//! page; its address and password are parsed here; when the message says the user is the person's CPF, the CPF is read from a
//! Markdown document of the Downloads folder that names it, and kept only when its check digits hold. The answer proposes the
//! entry and names no value; `/vault from-chat confirm` keeps it. Values never reach the answer, a log, Lumi or the model.

use std::sync::{Mutex, PoisonError};
use tauri::{AppHandle, Manager};
use zeroize::Zeroizing;

/// A sign-in read from a chat, waiting for the person's yes.
struct Pending {
    entry: String,
    username: Zeroizing<String>,
    password: Zeroizing<String>,
}

static PENDING: Mutex<Option<Pending>> = Mutex::new(None);

/// What one chat message says about a sign-in. `user_is_cpf` when the message names the CPF instead of writing a user name.
#[derive(Debug, PartialEq)]
pub(crate) struct Found {
    pub host: String,
    pub user: Option<String>,
    pub user_is_cpf: bool,
    pub password: String,
}

/// The page script: the text of the last message of the open chat that holds the word "senha" or "password", or `null`.
const READ_MESSAGE: &str = r##"(() => { const m = document.querySelector("#main"); if (!m) return null;
  const rows = [...m.querySelectorAll("[role=row]")].filter(r => /senha|password|contraseña/i.test(r.innerText || ""));
  const last = rows[rows.length - 1]; if (!last) return null;
  const body = last.querySelector("span.selectable-text") || last; return body.innerText || null; })()"##;

/// The address, user and password of a message such as "https://site/... Usuario numero do seu cpf Senha xxxx".
pub(crate) fn parse_message(text: &str) -> Option<Found> {
    let words: Vec<&str> = text.split_whitespace().collect();
    // One address and one password word, no more: with two of either the password could be kept under the wrong site
    // (Codex review, 2026-12-22), so such a message is not read and the person adds the entry by hand.
    let mut urls = words.iter().filter(|w| w.starts_with("https://"));
    let url = urls.next()?;
    if urls.next().is_some() {
        return None;
    }
    let host = tauri::Url::parse(url.trim_end_matches(['.', ',', ')'])).ok()?.host_str()?.to_owned();
    let is = |w: &str, names: &[&str]| {
        let w = w.trim_end_matches(':').to_lowercase();
        names.iter().any(|n| w == *n)
    };
    let pass_at = words.iter().position(|w| is(w, &["senha", "password", "contraseña"]))?;
    if words.iter().filter(|w| is(w, &["senha", "password", "contraseña"])).count() > 1 {
        return None;
    }
    let password = words.get(pass_at + 1)?.trim_start_matches(':').to_owned();
    if password.is_empty() || password.starts_with("https://") {
        return None;
    }
    let user_at = words.iter().position(|w| is(w, &["usuario", "usuário", "user", "login", "usuário:"]));
    let user_words: Vec<&str> = match user_at {
        Some(at) if at < pass_at => words[at + 1..pass_at].to_vec(),
        _ => Vec::new(),
    };
    let user_is_cpf = user_words.iter().any(|w| w.to_lowercase().trim_end_matches([':', '.']) == "cpf");
    let user = (!user_is_cpf && user_words.len() == 1).then(|| user_words[0].to_owned());
    Some(Found { host, user, user_is_cpf, password })
}

/// Whether eleven digits are a CPF: both check digits hold and they are not one digit repeated.
pub(crate) fn cpf_valid(digits: &str) -> bool {
    let d: Vec<u32> = digits.chars().filter_map(|c| c.to_digit(10)).collect();
    if d.len() != 11 || digits.len() != 11 || d.iter().all(|x| *x == d[0]) {
        return false;
    }
    let check = |n: usize| {
        let sum: u32 = (0..n).map(|i| d[i] * (n as u32 + 1 - i as u32)).sum();
        let r = (sum * 10) % 11;
        if r == 10 {
            0
        } else {
            r
        }
    };
    check(9) == d[9] && check(10) == d[10]
}

/// The CPF a Markdown document names on a line with the word "CPF": its eleven digits when they hold, else none.
pub(crate) fn cpf_in_markdown(text: &str) -> Option<String> {
    text.lines().filter(|l| l.contains("CPF")).find_map(|line| {
        let digits: String = line.chars().filter(char::is_ascii_digit).collect();
        // A line may carry a field number such as "4d" before the value: the last eleven digits are the CPF.
        let tail = digits.get(digits.len().checked_sub(11)?..)?;
        cpf_valid(tail).then(|| tail.to_owned())
    })
}

/// The CPF of the first Markdown document in the Downloads folder that names a valid one.
fn cpf_from_documents(app: &AppHandle) -> Option<(String, String)> {
    let dir = app.path().download_dir().ok()?;
    let mut files: Vec<_> =
        std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "md")).collect();
    files.sort();
    files.into_iter().find_map(|p| {
        let text = Zeroizing::new(std::fs::read_to_string(&p).ok()?);
        Some((cpf_in_markdown(&text)?, p.file_name()?.to_string_lossy().into_owned()))
    })
}

/// `/vault from-chat [confirm]`.
pub(crate) fn run(app: &AppHandle, args: &str) -> String {
    if matches!(args, "confirm" | "confirmar" | "sí" | "si" | "yes") {
        return keep(app);
    }
    let Some(page) = crate::tabs::page_of(app, &["whatsapp"]) else {
        return "Open WhatsApp in Casement, with the chat that holds the sign-in, first. Nothing was read.".to_owned();
    };
    let text = match crate::tabs::run_in(&page, READ_MESSAGE) {
        Ok(v) => Zeroizing::new(v.get("value").and_then(|x| x.as_str()).unwrap_or_default().to_owned()),
        Err(e) => return format!("The WhatsApp page did not answer: {e}"),
    };
    let Some(found) = parse_message(&text) else {
        return "The open chat has no message with an address and a password. Nothing was kept.".to_owned();
    };
    let (username, from) = if found.user_is_cpf {
        match cpf_from_documents(app) {
            Some((cpf, file)) => (cpf, format!("your CPF, read from {file} (check digits hold)")),
            None => {
                return format!(
                    "The message for {} says the user is your CPF, and no Markdown document in Downloads names a valid one. Nothing was kept.",
                    found.host
                );
            }
        }
    } else {
        (
            found.user.clone().unwrap_or_default(),
            if found.user.is_some() { "the user the message names".to_owned() } else { "no user name".to_owned() },
        )
    };
    let entry = format!("site:{}", found.host);
    let size = found.password.chars().count();
    *PENDING.lock().unwrap_or_else(PoisonError::into_inner) =
        Some(Pending { entry: entry.clone(), username: Zeroizing::new(username), password: Zeroizing::new(found.password) });
    format!(
        "Found in the open chat a sign-in for {}: user = {from}; a password of {size} characters. No value is shown. \
         /vault from-chat confirm keeps it in the vault as {entry}; the vault then fills that site's sign-in.",
        entry.trim_start_matches("site:")
    )
}

fn keep(app: &AppHandle) -> String {
    let Some(p) = PENDING.lock().unwrap_or_else(PoisonError::into_inner).take() else {
        return "There is no sign-in waiting: /vault from-chat reads one first.".to_owned();
    };
    match app.state::<super::Vaults>().put_login(&p.entry, &p.username, &p.password) {
        Ok(()) => format!("Saved in the vault: {} (user name and password). Open the site's sign-in page and the vault fills it.", p.entry),
        Err(e) => format!("Nothing was saved: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A CPF built for tests (valid check digits, assigned to no one known here).
    const TEST_CPF: &str = "52998224725";

    #[test]
    fn a_message_that_names_the_cpf_as_user_gives_the_host_and_the_password() {
        let f = parse_message("https://app.example.com.br/dashboard/admin\nUsuario numero do seu cpf\nSenha abc123").unwrap();
        assert_eq!(f.host, "app.example.com.br");
        assert!(f.user_is_cpf && f.user.is_none());
        assert_eq!(f.password, "abc123");
    }

    #[test]
    fn a_message_with_a_user_name_keeps_it_and_one_without_password_gives_nothing() {
        let f = parse_message("Acesse https://x.example.org/login usuário: maria senha: s3gr3d0").unwrap();
        assert_eq!((f.user.as_deref(), f.user_is_cpf, f.password.as_str()), (Some("maria"), false, "s3gr3d0"));
        assert!(parse_message("https://x.example.org usuario maria").is_none());
        assert!(parse_message("senha abc sem endereço").is_none());
        assert!(parse_message("").is_none());
        assert!(parse_message("https://x.example.org senha").is_none());
        // Two addresses, or two password words: which goes with which is not known, so nothing is read.
        assert!(parse_message("Veja https://a.example.org e entre em https://b.example.org usuario maria senha abc123").is_none());
        assert!(parse_message("https://a.example.org usuario maria senha abc123 e a outra senha xyz789").is_none());
    }

    #[test]
    fn the_cpf_check_digits_hold_only_for_a_valid_number() {
        assert!(cpf_valid(TEST_CPF));
        assert!(!cpf_valid("52998224724"));
        assert!(!cpf_valid("11111111111"));
        assert!(!cpf_valid("5299822472"));
        assert!(!cpf_valid("529982247250"));
        assert!(!cpf_valid(""));
    }

    #[test]
    fn a_markdown_line_with_the_cpf_gives_its_digits_after_a_field_number() {
        let doc = "| Nome | X |\n| CPF (4d) | 529.982.247-25 |\n";
        assert_eq!(cpf_in_markdown(doc).as_deref(), Some(TEST_CPF));
        assert_eq!(cpf_in_markdown("| CPF | 529.982.247-24 |"), None);
        assert_eq!(cpf_in_markdown("| CPF | 123 |"), None);
        assert_eq!(cpf_in_markdown("no such line"), None);
    }
}
