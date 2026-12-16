//! `/google [estado | cliente | conectar | gmail <consulta>]`: the person's own Google account, through the shared `google` crate
//! (`shared/google`, ported from the earlier application's `crates/google`). The flow is the crate's; this module is its host side, as the earlier application's
//! `google_commands.rs` is: Casement's vault behind the crate's `Sealed` seam, the file dialog and a Casement tab of the Gmail application for the consent.
//!
//! A token, the client secret, the authorization code and the file the person picked are never logged, never put in an event and
//! never returned: every answer is a plain-text notice. The vault entries are `google:client` and `google:token`; the vault API keeps
//! every entry in its one group, so `/vault` lists them by name with the others and never shows a value.

use std::path::Path;
use std::sync::{Arc, OnceLock};

use chrono::{TimeZone, Utc};
use google::{
    now_unix, GmailMeta, Google, GoogleError, Https, OAuthClient, Presence, Sealed, Session, TokenMeta, CLIENT_ENTRY, CONNECT_WAIT,
    TOKEN_ENTRY,
};
use tauri::{AppHandle, Manager};
use zeroize::Zeroizing;

use crate::vault::{Secret, Vault, VaultError, Vaults};

/// The largest client file read: the real one is about 400 bytes.
const MAX_CLIENT_FILE: u64 = 64 * 1024;
/// The most messages `/google gmail` lists.
const GMAIL_CEILING: usize = 50;

const USAGE: &str = "Use /google [estado | cliente [<arquivo>] | conectar | gmail <consulta> | leer <consulta> | arquivar <consulta>]";
/// The most messages one `/google arquivar` archives.
const ARCHIVE_CEILING: usize = 20_000;
const BOLETOS_USAGE: &str = "Use /boletos [dias] (de 1 a 730; sin número, 60)";

/// What the person typed after `/google`.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Request {
    Status,
    Client,
    /// `/google cliente <path>`: the client file named, read with no dialog, so an agent line can give it (B-google-cliente-waits-silently-on-a-file-dialog).
    ClientFile(String),
    Connect,
    Gmail(String),
    Read(String),
    /// `/google arquivar <consulta>`: the inbox messages the search finds lose the INBOX label in Gmail; nothing is deleted.
    Archive(String),
    Usage,
}

fn parse(args: &str) -> Request {
    let args = args.trim();
    let (verb, rest) = args.split_once(char::is_whitespace).map_or((args, ""), |(v, r)| (v, r.trim()));
    match verb.to_lowercase().as_str() {
        "" | "estado" | "status" if rest.is_empty() => Request::Status,
        "cliente" | "client" if rest.is_empty() => Request::Client,
        "cliente" | "client" => Request::ClientFile(rest.trim_matches('"').to_owned()),
        "conectar" | "connect" if rest.is_empty() => Request::Connect,
        "gmail" if !rest.is_empty() => Request::Gmail(rest.to_owned()),
        "leer" | "read" if !rest.is_empty() => Request::Read(rest.to_owned()),
        "arquivar" | "archivar" | "archive" if !rest.is_empty() => Request::Archive(rest.to_owned()),
        _ => Request::Usage,
    }
}

/// Which Google entries the vault holds, as (an OAuth client, a consent), read without reading any value: the same
/// `Sealed::presence` that `/google estado` reads (`shared/google/src/service.rs:329`). For `/control`.
pub(crate) fn presence_of(vault: Arc<Vault>) -> Result<(bool, bool), GoogleError> {
    let presence = VaultSealed(vault).presence()?;
    Ok((presence.client, presence.token))
}

/// The access token lives in memory for the length of the process, as the crate keeps it.
fn session() -> &'static Arc<Session> {
    static SESSION: OnceLock<Arc<Session>> = OnceLock::new();
    SESSION.get_or_init(|| Arc::new(Session::new()))
}

/// Casement's vault behind the crate's seam: `google:client` (`client_id`, `client_secret`) and `google:token` (`refresh_token`, `meta`).
struct VaultSealed(Arc<Vault>);

fn store_error(e: VaultError) -> GoogleError {
    match e {
        VaultError::NotSetUp | VaultError::WrongKey | VaultError::Cancelled => GoogleError::VaultNotReady,
        _ => GoogleError::Store,
    }
}

fn optional(r: Result<Secret, VaultError>) -> Result<Option<Secret>, GoogleError> {
    match r {
        Ok(s) => Ok(Some(s)),
        Err(VaultError::NotFound) => Ok(None),
        Err(e) => Err(store_error(e)),
    }
}

impl Sealed for VaultSealed {
    fn client(&self) -> Result<Option<OAuthClient>, GoogleError> {
        let (Some(id), Some(secret)) =
            (optional(self.0.get(CLIENT_ENTRY, "client_id"))?, optional(self.0.get(CLIENT_ENTRY, "client_secret"))?)
        else {
            return Ok(None);
        };
        Ok(Some(OAuthClient::new(id.expose().to_owned(), Zeroizing::new(secret.expose().to_owned()))))
    }

    fn put_client(&self, client: &OAuthClient) -> Result<(), GoogleError> {
        let (id, secret) = (Secret::new(client.id.clone()), Secret::new(client.secret.as_str().to_owned()));
        self.0.put_entry(CLIENT_ENTRY, &[("client_id", &id), ("client_secret", &secret)]).map_err(store_error)
    }

    fn presence(&self) -> Result<Presence, GoogleError> {
        let has = |entry: &str, field: &str| self.0.has(entry).map(|f| f.iter().any(|x| x == field)).map_err(store_error);
        Ok(Presence { client: has(CLIENT_ENTRY, "client_secret")?, token: has(TOKEN_ENTRY, "refresh_token")? })
    }

    fn refresh_token(&self) -> Result<Option<Zeroizing<String>>, GoogleError> {
        Ok(optional(self.0.get(TOKEN_ENTRY, "refresh_token"))?.map(|s| Zeroizing::new(s.expose().to_owned())))
    }

    fn meta(&self) -> Result<Option<TokenMeta>, GoogleError> {
        Ok(optional(self.0.get(TOKEN_ENTRY, "meta"))?.and_then(|s| serde_json::from_str(s.expose()).ok()))
    }

    fn put_token(&self, refresh: &str, meta: &TokenMeta) -> Result<(), GoogleError> {
        let json = serde_json::to_string(meta).map_err(|_| GoogleError::Store)?;
        let (refresh, meta) = (Secret::new(refresh.to_owned()), Secret::new(json));
        self.0.put_entry(TOKEN_ENTRY, &[("refresh_token", &refresh), ("meta", &meta)]).map_err(store_error)
    }

    fn remove_token(&self) -> Result<(), GoogleError> {
        self.0.remove(TOKEN_ENTRY).map_err(store_error)
    }
}

/// The client file's text, refused when it is not a small file.
fn read_client_file(path: &Path) -> Result<String, String> {
    let size = std::fs::metadata(path).map_err(|_| "Não consegui abrir esse arquivo.".to_owned())?.len();
    if size > MAX_CLIENT_FILE {
        return Err("Esse arquivo é grande demais para ser um client_secret_*.json.".to_owned());
    }
    std::fs::read_to_string(path).map_err(|_| "Não consegui ler esse arquivo como texto.".to_owned())
}

/// The consent address, when it is Google's own sign-in page over https; anything else is never opened.
fn consent_url(url: &str) -> Option<tauri::Url> {
    let parsed = tauri::Url::parse(url).ok()?;
    (parsed.scheme() == "https" && parsed.host_str() == Some("accounts.google.com")).then_some(parsed)
}

/// Opens Google's consent in a Casement tab of the Gmail application, whose profile holds the signed-in Google account
/// (BUGS.md B-google-consent-opens-the-system-browser: it opened the person's own default browser, which Casement never
/// uses), and selects that tab: opened in the background, nobody saw it (BUGS.md B-google-consent-tab-in-background).
/// The consent's redirect to the loopback address is answered by the listener `connect` holds, whichever tab loads it.
fn open_consent_in_tab(app: &AppHandle, url: &str) -> bool {
    consent_url(url)
        .is_some_and(|url| crate::tabs::open_background(app, "gmail", url).is_ok_and(|(tab, _)| crate::tabs::select(app, tab).is_ok()))
}

/// A header's value on one line.
fn one_line(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn day_of(m: &GmailMeta) -> String {
    Utc.timestamp_millis_opt(m.received_ms).single().map_or_else(|| "?".to_owned(), |t| t.format("%Y-%m-%d").to_string())
}

/// Searches the connected Gmail account through the Google API. Unlike `mail_search`'s former Takeout-only path, this makes
/// a real provider request on every call, so a successful empty result means Gmail answered and found no messages.
pub(crate) fn live_gmail_search(app: &AppHandle, query: &str, limit: usize) -> Result<(Vec<GmailMeta>, usize), GoogleError> {
    let vault = app.try_state::<Vaults>().and_then(|v| v.vault()).ok_or(GoogleError::VaultNotReady)?;
    let sealed = VaultSealed(vault);
    let clock = now_unix;
    let session = session().clone();
    let google = Google { http: &Https, store: &sealed, session: &session, now: &clock };
    google.gmail(query, limit)
}

/// The conversation ids Gmail's own list shows for `query`, up to `ceiling`, and whether there were more, through the Google API
/// (`users.threads.list`): what `/mail page check` holds the Gmail page against.
pub(crate) fn live_gmail_threads(app: &AppHandle, query: &str, ceiling: usize) -> Result<(Vec<String>, bool), GoogleError> {
    let vault = app.try_state::<Vaults>().and_then(|v| v.vault()).ok_or(GoogleError::VaultNotReady)?;
    let sealed = VaultSealed(vault);
    let clock = now_unix;
    let session = session().clone();
    let google = Google { http: &Https, store: &sealed, session: &session, now: &clock };
    google.gmail_threads(query, ceiling)
}

/// Reads the newest matching Gmail message through the app's sealed account, including its bounded body.
pub(crate) fn live_gmail_newest(app: &AppHandle, query: &str) -> Result<Option<(GmailMeta, String)>, GoogleError> {
    let vault = app.try_state::<Vaults>().and_then(|v| v.vault()).ok_or(GoogleError::VaultNotReady)?;
    let sealed = VaultSealed(vault);
    let clock = now_unix;
    let session = session().clone();
    let google = Google { http: &Https, store: &sealed, session: &session, now: &clock };
    google.gmail_newest(query)
}

/// Whether the person's Google account can be read through the API for `scope` (the end of a scope URL, `gmail.readonly`,
/// `calendar.events`) without opening a page: the vault open, the OAuth client and the refresh token sealed in it, and that
/// scope among those Google granted (read from what was sealed with the token, no call to Google). `/action` offers a Google
/// source through the API only when this holds (operator, 2026-12-04: "es una feature toggle que solamente se activa si la
/// presencia está confirmada"); otherwise the source goes through its tab. The error is the reason, for the card.
pub(crate) fn api_ready(app: &AppHandle, scope: &str) -> Result<(), String> {
    let vault = app.try_state::<Vaults>().and_then(|v| v.vault()).ok_or("the vault is locked")?;
    let sealed = VaultSealed(vault);
    let presence = sealed.presence().map_err(|e| e.say())?;
    if !(presence.client && presence.token) {
        return Err("Google is not connected (/google conectar)".to_owned());
    }
    let granted = sealed.meta().map_err(|e| e.say())?.is_some_and(|m| granted(&m.scope, scope));
    if granted {
        Ok(())
    } else {
        Err(format!("Google did not grant {scope}"))
    }
}

/// Whether the space-separated `scopes` Google granted hold `wanted`, given as the end of its URL.
fn granted(scopes: &str, wanted: &str) -> bool {
    scopes.split_whitespace().any(|s| s == wanted || s.strip_prefix("https://www.googleapis.com/auth/") == Some(wanted))
}

/// Messages with their text (`None` when the text could not be read), and how many matches were left out.
pub(crate) type MessagesWithText = (Vec<(GmailMeta, Option<String>)>, usize);

/// Every message `query` finds (at most `ceiling`), each with its text: `/action`'s Gmail sweep. The count is the matches left out.
pub(crate) fn live_gmail_with_text(app: &AppHandle, query: &str, ceiling: usize) -> Result<MessagesWithText, GoogleError> {
    let vault = app.try_state::<Vaults>().and_then(|v| v.vault()).ok_or(GoogleError::VaultNotReady)?;
    let sealed = VaultSealed(vault);
    let clock = now_unix;
    let session = session().clone();
    let google = Google { http: &Https, store: &sealed, session: &session, now: &clock };
    google.gmail_scan(query, ceiling, &|_| true)
}

/// The identity sealed with this Gmail authorization, if Google supplied one.
pub(crate) fn gmail_account(app: &AppHandle) -> Option<String> {
    let vault = app.try_state::<Vaults>()?.vault()?;
    let email = VaultSealed(vault).meta().ok()??.email?;
    let account = email.trim().to_ascii_lowercase();
    (!account.is_empty()).then_some(account)
}

pub(crate) struct GmailListing<'a> {
    pub account: &'a str,
    pub profile_total: u64,
    pub ids: &'a [String],
    pub unlisted: usize,
}

/// Lists Gmail IDs once, then fetches only those the archive still needs to examine.
#[allow(clippy::too_many_arguments)]
pub(crate) fn live_gmail_archive(
    app: &AppHandle,
    query: &str,
    ceiling: usize,
    saved_ids: Option<(String, Vec<String>)>,
    known: &std::collections::HashSet<String>,
    local_message_ids: Option<&std::collections::HashSet<String>>,
    progress: &mut dyn FnMut(usize, usize),
    listed: &mut dyn FnMut(GmailListing<'_>) -> Result<(), String>,
    each: crate::mail::Walk<'_>,
) -> Result<(String, u64, usize, usize, usize), String> {
    let vault = app.try_state::<Vaults>().and_then(|b| b.vault()).ok_or_else(|| GoogleError::VaultNotReady.say())?;
    let sealed = VaultSealed(vault);
    let clock = now_unix;
    let session = session().clone();
    let google = Google { http: &Https, store: &sealed, session: &session, now: &clock };
    let (account, total) = google.gmail_archive_profile().map_err(|why| why.say())?;
    let account = account.trim().to_ascii_lowercase();
    let saved = gmail_account(app);
    if saved.as_ref().is_some_and(|saved| saved != &account) {
        return Err("The live Gmail account differs from the account saved for this sync. Reconnect Gmail before retrying.".to_owned());
    }
    let resumed = saved_ids.is_some();
    let (mut ids, left) = match saved_ids {
        Some((owner, ids)) if owner == account => (ids, 0),
        Some(_) => return Err("The saved inventory belongs to a different Gmail account.".to_owned()),
        None => google.gmail_archive_ids(query, ceiling, progress).map_err(|why| why.say())?,
    };
    let mut seen = std::collections::HashSet::with_capacity(ids.len());
    ids.retain(|id| seen.insert(id.clone()));
    let online = ids.len();
    if !resumed {
        listed(GmailListing { account: &account, profile_total: total, ids: &ids, unlisted: left })?;
    }
    if saved.is_some() {
        ids.retain(|id| !known.contains(id));
    }
    let already_linked = online - ids.len();
    let (matched_existing, _downloaded, disappeared) = if let Some(local_message_ids) = local_message_ids {
        let each = std::cell::RefCell::new(each);
        let mut linked = |gmail_id: &str, message_id: &str| {
            (each.borrow_mut())(crate::mail::ArchiveItem::Existing { gmail_id: gmail_id.to_owned(), message_id: message_id.to_owned() })
        };
        let mut whole = |message| (each.borrow_mut())(crate::mail::ArchiveItem::Whole(message));
        google.gmail_archive_read_indexed(&ids, local_message_ids, &mut linked, &mut whole).map_err(|why| why.say())?
    } else {
        let mut whole = |message| each(crate::mail::ArchiveItem::Whole(message));
        let (downloaded, disappeared) = google.gmail_archive_read(&ids, &mut whole).map_err(|why| why.say())?;
        (0, downloaded, disappeared)
    };
    Ok((account, total, online, already_linked + matched_existing, left.saturating_add(disappeared)))
}

/// The primary calendar's events in `from`..`to` (RFC 3339), at most `ceiling`, and whether there were more: `/action`'s Calendar sweep.
pub(crate) fn live_calendar_events(
    app: &AppHandle,
    from: &str,
    to: &str,
    ceiling: usize,
) -> Result<(Vec<google::CalendarEvent>, bool), GoogleError> {
    let vault = app.try_state::<Vaults>().and_then(|v| v.vault()).ok_or(GoogleError::VaultNotReady)?;
    let sealed = VaultSealed(vault);
    let clock = now_unix;
    let session = session().clone();
    let google = Google { http: &Https, store: &sealed, session: &session, now: &clock };
    google.calendar_events(from, to, ceiling)
}

/// The answer of `/google gmail`: one `date · sender · subject` line per message, and a line when the search had more.
fn gmail_lines(found: &[GmailMeta], left: usize) -> String {
    if found.is_empty() {
        return "Nenhuma mensagem encontrada para essa consulta.".to_owned();
    }
    let mut lines: Vec<String> = found
        .iter()
        .map(|m| {
            let from = m.header("From").map(one_line).filter(|s| !s.is_empty()).unwrap_or_else(|| "(sem remetente)".to_owned());
            let subject = m.header("Subject").map(one_line).filter(|s| !s.is_empty()).unwrap_or_else(|| "(sem assunto)".to_owned());
            format!("{} · {from} · {subject}", day_of(m))
        })
        .collect();
    if left > 0 {
        lines.push(format!("(a busca tem mais {left} mensagens além destas {})", found.len()));
    }
    lines.join("\n")
}

/// The answer of `/google leer`: `date · sender · subject`, a blank line and the plain text of the message (the crate caps it).
fn read_lines(m: &GmailMeta, body: &str) -> String {
    let from = m.header("From").map(one_line).filter(|s| !s.is_empty()).unwrap_or_else(|| "(sem remetente)".to_owned());
    let subject = m.header("Subject").map(one_line).filter(|s| !s.is_empty()).unwrap_or_else(|| "(sem assunto)".to_owned());
    let text = body.trim();
    let text = if text.is_empty() { "(a mensagem não tem texto)" } else { text };
    format!("{} · {from} · {subject}\n\n{text}", day_of(m))
}

/// The blocking work of one request, run off the window's thread.
fn run_blocking(app: &AppHandle, vault: Arc<Vault>, request: Request) -> String {
    let sealed = VaultSealed(vault);
    let clock = now_unix;
    let session = session().clone();
    let google = Google { http: &Https, store: &sealed, session: &session, now: &clock };
    match request {
        Request::Read(query) => match google.gmail_newest(&query) {
            Ok(Some((m, body))) => read_lines(&m, &body),
            Ok(None) => "Nenhuma mensagem encontrada para essa consulta.".to_owned(),
            Err(e) => e.say(),
        },
        Request::Status => google.status(),
        Request::ClientFile(path) => match read_client_file(std::path::Path::new(&path)) {
            Ok(text) => google.set_client(&text),
            Err(say) => say,
        },
        Request::Client => {
            let mut dialog =
                rfd::FileDialog::new().set_title("Escolha o client_secret_*.json do Google Cloud").add_filter("JSON", &["json"]);
            if let Some(window) = app.get_webview_window("main") {
                dialog = dialog.set_parent(&window);
            }
            match dialog.pick_file() {
                None => "Nenhum arquivo escolhido. Rode `/google cliente` de novo.".to_owned(),
                Some(path) => match read_client_file(&path) {
                    Ok(text) => google.set_client(&text),
                    Err(say) => say,
                },
            }
        }
        Request::Connect => google.connect(&|url| open_consent_in_tab(app, url), CONNECT_WAIT),
        Request::Gmail(query) => match google.gmail(&query, GMAIL_CEILING) {
            Ok((found, left)) => gmail_lines(&found, left),
            Err(e) => e.say(),
        },
        Request::Archive(query) => match google.gmail_archive(&query, ARCHIVE_CEILING, &mut |_, _| {}) {
            Ok((archived, left)) => archive_line(&query, archived, left),
            Err(e) => e.say(),
        },
        Request::Usage => USAGE.to_owned(),
    }
}

/// The answer of `/google arquivar`: how many inbox messages were archived, that none was deleted, and how to undo it.
fn archive_line(query: &str, archived: usize, left: usize) -> String {
    let mut out = if archived == 0 {
        format!("Nenhuma mensagem da caixa de entrada corresponde a `in:inbox {query}`; nada foi arquivado.")
    } else {
        format!(
            "Arquivei {archived} mensagens da caixa de entrada (`in:inbox {query}`): só saíram da caixa de entrada, nenhuma foi apagada. Para desfazer, no Gmail: busque `-in:inbox {query}` e mova para a caixa de entrada."
        )
    };
    if left > 0 {
        out.push_str(&format!(" A busca tinha mais mensagens que o limite de {ARCHIVE_CEILING}; rode de novo para continuar."));
    }
    out
}

/// `/google [estado | cliente | conectar | gmail <consulta>]`. Async so Tauri runs it off the window's thread: `conectar` waits for the
/// browser (up to five minutes) and `cliente` waits for the file dialog.
#[tauri::command]
pub(crate) async fn google_run(args: String, app: AppHandle) -> String {
    let request = parse(&args);
    if request == Request::Usage {
        return USAGE.to_owned();
    }
    let Some(vault) = app.try_state::<Vaults>().and_then(|v| v.vault()) else {
        return GoogleError::VaultNotReady.say();
    };
    tauri::async_runtime::spawn_blocking(move || run_blocking(&app, vault, request))
        .await
        .unwrap_or_else(|_| "O comando do Google falhou por dentro.".to_owned())
}

/// The blocking work of `/boletos`: reads the mailbox, writes the report and answers with a short summary and the path.
fn boletos_blocking(vault: Arc<Vault>, days: u32) -> String {
    let sealed = VaultSealed(vault);
    let clock = now_unix;
    let session = session().clone();
    let google = Google { http: &Https, store: &sealed, session: &session, now: &clock };
    let today = Utc::now().format("%Y-%m-%d").to_string();
    let report = match crate::boletos::build(&google, days, &today) {
        Ok(r) => r,
        Err(e) => return e.say(),
    };
    match crate::boletos::save(&crate::boletos::report_dir(), &today, &report.markdown) {
        Ok(path) => format!(
            "Boletos de los últimos {days} días: {} mensajes leídos, {} cobros de {} emisores. Informe: {}",
            report.counts.messages,
            report.charges,
            report.emitters,
            path.display()
        ),
        Err(say) => say,
    }
}

/// `/boletos [dias]`: the report of the charges addressed to the person's company, written to `<day>.md` in `crate::boletos::report_dir` (`D:\casement\apps\boletos` on the operator's machine).
#[tauri::command]
pub(crate) async fn boletos_run(args: String, app: AppHandle) -> String {
    let Some(days) = crate::boletos::parse_days(&args) else {
        return BOLETOS_USAGE.to_owned();
    };
    let Some(vault) = app.try_state::<Vaults>().and_then(|v| v.vault()) else {
        return GoogleError::VaultNotReady.say();
    };
    tauri::async_runtime::spawn_blocking(move || boletos_blocking(vault, days))
        .await
        .unwrap_or_else(|_| "O comando de boletos falhou por dentro.".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_googles_own_https_sign_in_page_is_opened_for_the_consent() {
        assert!(consent_url("https://accounts.google.com/o/oauth2/v2/auth?client_id=x&scope=y").is_some());
        assert!(consent_url("http://accounts.google.com/o/oauth2/v2/auth").is_none());
        assert!(consent_url("https://accounts.google.com.example.test/o/oauth2").is_none());
        assert!(consent_url("https://evil.test/?next=https://accounts.google.com/").is_none());
        assert!(consent_url("javascript:alert(1)").is_none());
        assert!(consent_url("file:///C:/Windows/System32/calc.exe").is_none());
        assert!(consent_url("http://example.test/").is_none());
        assert!(consent_url("").is_none());
    }

    fn meta(ms: i64, headers: &[(&str, &str)]) -> GmailMeta {
        GmailMeta {
            id: "m".into(),
            received_ms: ms,
            snippet: String::new(),
            headers: headers.iter().map(|(n, v)| ((*n).to_owned(), (*v).to_owned())).collect(),
        }
    }

    #[test]
    fn the_four_subcommands_and_their_aliases_parse() {
        assert_eq!(parse(""), Request::Status);
        assert_eq!(parse("  estado "), Request::Status);
        assert_eq!(parse("STATUS"), Request::Status);
        assert_eq!(parse("cliente"), Request::Client);
        assert_eq!(parse("client"), Request::Client);
        assert_eq!(parse("cliente C:\\a\\client_secret_1.json"), Request::ClientFile("C:\\a\\client_secret_1.json".to_owned()));
        assert_eq!(parse("client \"D:\\b c\\x.json\""), Request::ClientFile("D:\\b c\\x.json".to_owned()));
        assert_eq!(parse("conectar"), Request::Connect);
        assert_eq!(parse("connect"), Request::Connect);
        assert_eq!(parse("gmail from:rh@example.test newer_than:7d"), Request::Gmail("from:rh@example.test newer_than:7d".to_owned()));
        assert_eq!(parse("Gmail   is:unread"), Request::Gmail("is:unread".to_owned()));
    }

    #[test]
    fn anything_else_is_the_usage_line() {
        assert_eq!(parse("gmail"), Request::Usage, "a search needs its query");
        assert_eq!(parse("gmail   "), Request::Usage);
        assert_eq!(parse("estado extra"), Request::Usage);
        assert_eq!(parse("desconectar"), Request::Usage);
        assert!(USAGE.contains("gmail <consulta>"));
    }

    #[test]
    fn a_message_is_one_line_of_date_sender_and_subject() {
        let found = [
            meta(1_700_000_000_000, &[("From", "Ana <ana@example.test>"), ("Subject", "Entrevista\r\n  amanhã")]),
            meta(1_700_100_000_000, &[]),
        ];
        let said = gmail_lines(&found, 0);
        let lines: Vec<&str> = said.lines().collect();
        assert_eq!(lines[0], "2023-11-14 · Ana <ana@example.test> · Entrevista amanhã");
        assert_eq!(lines[1], "2023-11-16 · (sem remetente) · (sem assunto)");
        assert_eq!(lines.len(), 2);
    }

    #[test]
    fn leer_takes_a_query_and_answers_the_header_line_then_the_text() {
        assert_eq!(parse("leer from:rh@example.test"), Request::Read("from:rh@example.test".to_owned()));
        assert_eq!(parse("arquivar newer_than:90d"), Request::Archive("newer_than:90d".to_owned()));
        assert_eq!(parse("archive  newer_than:90d "), Request::Archive("newer_than:90d".to_owned()));
        assert_eq!(parse("arquivar"), Request::Usage, "archiving the whole inbox needs a search typed out");
        assert!(archive_line("newer_than:90d", 3, 0).contains("nenhuma foi apagada"));
        assert!(archive_line("newer_than:90d", 0, 0).contains("nada foi arquivado"));
        assert!(archive_line("x", 20_000, 5).contains("rode de novo"));
        assert_eq!(parse("Read is:unread"), Request::Read("is:unread".to_owned()));
        assert_eq!(parse("leer"), Request::Usage);
        let said =
            read_lines(&meta(1_700_000_000_000, &[("From", "Ana <ana@example.test>"), ("Subject", "Oi")]), "  linha um\nlinha dois \n");
        assert_eq!(said, "2023-11-14 · Ana <ana@example.test> · Oi\n\nlinha um\nlinha dois");
        assert!(read_lines(&meta(0, &[]), "").ends_with("(a mensagem não tem texto)"));
        assert!(USAGE.contains("leer <consulta>"));
    }

    #[test]
    fn an_empty_search_and_a_cut_search_say_so() {
        assert!(gmail_lines(&[], 0).contains("Nenhuma mensagem"));
        let said = gmail_lines(&[meta(0, &[("Subject", "x")])], 120);
        assert!(said.ends_with("(a busca tem mais 120 mensagens além destas 1)"), "{said}");
    }

    #[test]
    fn only_a_small_readable_file_is_taken_as_the_client() {
        let dir = std::env::temp_dir().join(format!("casement-google-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(read_client_file(&dir.join("nada.json")).unwrap_err().contains("abrir"));
        let big = dir.join("big.json");
        std::fs::write(&big, vec![b' '; 70 * 1024]).unwrap();
        assert!(read_client_file(&big).unwrap_err().contains("grande demais"));
        let ok = dir.join("ok.json");
        std::fs::write(&ok, "{}").unwrap();
        assert_eq!(read_client_file(&ok).as_deref(), Ok("{}"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_scope_counts_as_granted_only_when_google_listed_it() {
        let sealed = "openid https://www.googleapis.com/auth/userinfo.email https://www.googleapis.com/auth/gmail.readonly https://www.googleapis.com/auth/calendar.events";
        assert!(granted(sealed, "gmail.readonly"));
        assert!(granted(sealed, "calendar.events"));
        assert!(granted(sealed, "openid"));
        assert!(!granted(sealed, "drive.file"));
        assert!(!granted(sealed, "gmail"), "a prefix of a scope is not the scope");
        assert!(!granted(sealed, "calendar.events.readonly"), "one past the scope is not the scope");
        assert!(!granted("", "gmail.readonly"));
        assert!(!granted(sealed, ""));
    }

    #[test]
    fn a_vault_that_is_not_ready_is_told_with_its_remedy() {
        assert!(store_error(VaultError::NotSetUp).say().contains("/vault"));
        assert_eq!(store_error(VaultError::NotSetUp), GoogleError::VaultNotReady);
    }
}
