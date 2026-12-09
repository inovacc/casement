//! `casement://` links (docs/BACKLOG.md B-110, slice 10), modelled on the slot links and the "an address handed to the
//! application" handling of another desktop shell:
//!
//! - `casement://app/<id>` opens or selects that application's tab;
//! - `casement://app/<id>/<account>` the tab of that added account (`accounts.rs`; an id or a name, percent-encoded);
//! - `casement://open?url=<https address>` (the address percent-encoded) opens the address in the application whose own hosts hold it
//!   (`apps::app_for_host`), else in the Browser application.
//!
//! A link reaches the running Casement as an argument of a second start (`tauri-plugin-single-instance`, as `--lumi` and `--open`
//! do), or this one's own start. A link never unlocks an account, never fills a form and never runs a script: it only asks
//! `tabs::app_open` for a tab, which keeps a locked account's page behind its lock (`lock.rs`).
//!
//! Deviations from that shell, each on purpose:
//! - It registers its scheme with Windows (a ProgId and URLAssociations under HKCU) and takes the link through
//!   `tauri-plugin-deep-link`. Casement registers nothing in this slice: `tauri-plugin-deep-link` is not in this
//!   workspace's lock file, and a debug build must not take the scheme over (docs/BUGS.md `B-deep-link-scheme-not-registered`).
//!   So a link works when it is the argument of `casement.exe`, which is also what Windows would do once registered.
//! - It hands a link of a foreign scheme (`slack:`, `msteams:`) to the tab of its service; Casement has no such translators.
//! - An address no application holds goes to the Browser application, not the system browser (the operator uses no other browser).
//! - Only an `https` address is taken. It takes `mailto:` and `http` through its default-app handling, which this slice leaves out.

use tauri::{AppHandle, Url};

/// The scheme of Casement's links.
pub(crate) const SCHEME: &str = "casement";

/// The most a link may be. Windows allows 2048 characters in a command line argument of a URL protocol handler; the target of an
/// `open` link is bounded separately.
const MAX_LINK: usize = 4096;
/// The most an `open` link's target address may be.
const MAX_TARGET: usize = 2048;
/// The most an account's id or name may be (`accounts::valid_name` bounds a name the same way).
const MAX_ACCOUNT: usize = 64;

/// What a valid link asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Link {
    /// Open or select application `id`, in `account`'s tab when one is named.
    App { id: &'static str, account: Option<String> },
    /// Open `url` (an https address, no credentials) in the application that holds its host, else in the Browser.
    Open { url: Url },
}

/// The first argument that is a `casement:` link, in any case of the scheme.
pub(crate) fn in_args<I, S>(args: I) -> Option<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    args.into_iter().map(|a| a.as_ref().to_owned()).find(|a| {
        a.len() > SCHEME.len() + 1
            && a.is_char_boundary(SCHEME.len())
            && a[..SCHEME.len()].eq_ignore_ascii_case(SCHEME)
            && a[SCHEME.len()..].starts_with(':')
    })
}

fn has_control(text: &str) -> bool {
    text.chars().any(char::is_control)
}

/// `%XX` escapes of one path segment, decoded as UTF-8. A `+` stays a plus. A bad escape, or bytes that are not UTF-8, is refused.
fn decode(segment: &str) -> Result<String, String> {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        if byte == b'%' {
            let pair = bytes.get(at + 1..at + 3).ok_or("a percent escape is cut short")?;
            let hex = std::str::from_utf8(pair).map_err(|_| "a percent escape is not hex")?;
            out.push(u8::from_str_radix(hex, 16).map_err(|_| "a percent escape is not hex")?);
            at += 3;
        } else {
            out.push(byte);
            at += 1;
        }
    }
    String::from_utf8(out).map_err(|_| "a percent-encoded word is not UTF-8".to_owned())
}

/// Reads `raw` as a Casement link. Refused: another scheme, an address with credentials or a port, anything but the two forms, an
/// application id the catalogue lacks, an account on the Browser, a control character anywhere (also in an `open` target: the URL
/// parser would silently drop a tab or a line break), a target that is not an `https` address with a host and no credentials.
pub(crate) fn parse_link(raw: &str) -> Result<Link, String> {
    if raw.len() > MAX_LINK {
        return Err("the link is too long".to_owned());
    }
    if has_control(raw) {
        return Err("the link has a control character".to_owned());
    }
    let url = Url::parse(raw).map_err(|e| format!("not an address: {e}"))?;
    if url.scheme() != SCHEME {
        return Err(format!("the scheme is not {SCHEME}:"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("the link carries credentials".to_owned());
    }
    if url.port().is_some() {
        return Err("the link names a port".to_owned());
    }
    match url.host_str().map(str::to_ascii_lowercase).as_deref() {
        Some("app") => parse_app(&url),
        Some("open") => parse_open(&url),
        Some(other) => Err(format!("unknown link kind {other:?}: casement://app/<id> or casement://open?url=<address>")),
        None => Err("the link names nothing: casement://app/<id> or casement://open?url=<address>".to_owned()),
    }
}

fn parse_app(url: &Url) -> Result<Link, String> {
    if url.query().is_some() {
        return Err("an application link takes no query".to_owned());
    }
    let mut segments: Vec<&str> = url.path_segments().map(|s| s.collect()).unwrap_or_default();
    if segments.last() == Some(&"") {
        segments.pop();
    }
    let (id, account) = match segments.as_slice() {
        [id] => (*id, None),
        [id, account] => (*id, Some(*account)),
        [] => return Err("the link names no application: casement://app/<id>".to_owned()),
        _ => return Err("an application link is casement://app/<id> or casement://app/<id>/<account>".to_owned()),
    };
    let id = decode(id)?.to_ascii_lowercase();
    let def = crate::apps::find(&id).ok_or_else(|| "no such application".to_owned())?;
    let account = match account {
        None => None,
        Some(word) => {
            let name = decode(word)?;
            let name = name.trim();
            if name.is_empty() || name.chars().count() > MAX_ACCOUNT || has_control(name) {
                return Err("the account is empty, too long or has a control character".to_owned());
            }
            if def.kind == crate::apps::Kind::Browser {
                return Err("the Browser has no accounts".to_owned());
            }
            Some(name.to_owned())
        }
    };
    Ok(Link::App { id: def.id, account })
}

fn parse_open(url: &Url) -> Result<Link, String> {
    if !matches!(url.path(), "" | "/") {
        return Err("an open link has no path: casement://open?url=<address>".to_owned());
    }
    let mut pairs = url.query_pairs();
    let (Some((key, value)), None) = (pairs.next(), pairs.next()) else {
        return Err("an open link takes exactly one query word, url".to_owned());
    };
    if key != "url" {
        return Err("an open link takes exactly one query word, url".to_owned());
    }
    // The URL parser strips tabs and line breaks from what it reads, so what the link carried is checked before it parses.
    if value.len() > MAX_TARGET || has_control(&value) || value.chars().any(char::is_whitespace) {
        return Err("the target address is too long or has a control character or a space".to_owned());
    }
    let target = Url::parse(&value).map_err(|e| format!("the target is not an address: {e}"))?;
    if target.scheme() != "https" {
        return Err("only an https address is opened".to_owned());
    }
    if !target.username().is_empty() || target.password().is_some() {
        return Err("the target carries credentials".to_owned());
    }
    if target.host_str().is_none_or(str::is_empty) {
        return Err("the target has no host".to_owned());
    }
    Ok(Link::Open { url: target })
}

/// What a log line may say about a link: its host and path only, never a query (it carries an address) or a fragment.
pub(crate) fn note(raw: &str) -> String {
    match Url::parse(raw) {
        Ok(url) if url.scheme() == SCHEME => format!("{SCHEME}://{}{}", url.host_str().unwrap_or_default(), url.path()),
        Ok(url) => format!("{}:", url.scheme()),
        Err(_) => "an unreadable address".to_owned(),
    }
}

/// The application an `open` link's address goes to: the one whose own hosts hold its host, else the Browser.
pub(crate) fn target_app(url: &Url) -> &'static str {
    url.host_str().and_then(crate::apps::app_for_host).map_or("browser", |app| app.id)
}

/// Does what a link asks, on its own task: the tab opens or is selected as `/app open` does (`tabs::app_open`). A link that is not
/// valid is logged with its host and path and nothing else happens.
pub(crate) fn handle(app: &AppHandle, raw: &str) {
    let link = match parse_link(raw) {
        Ok(link) => link,
        Err(why) => {
            eprintln!("deep link refused ({}): {why}", note(raw));
            return;
        }
    };
    eprintln!("deep link: {}", note(raw));
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let done = match link {
            Link::App { id, account } => crate::tabs::app_open(id.to_owned(), None, account, app).await,
            Link::Open { url } => {
                let id = target_app(&url);
                crate::tabs::app_open(id.to_owned(), Some(url.to_string()), None, app).await
            }
        };
        if let Err(e) = done {
            eprintln!("deep link: not opened: {e}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &'static str, account: Option<&str>) -> Result<Link, String> {
        Ok(Link::App { id, account: account.map(str::to_owned) })
    }

    #[test]
    fn an_application_link_names_an_application_and_maybe_an_account() {
        assert_eq!(parse_link("casement://app/gmail"), app("gmail", None));
        assert_eq!(parse_link("casement://app/gmail/"), app("gmail", None), "a trailing slash");
        assert_eq!(parse_link("CASEMENT://APP/Gmail"), app("gmail", None), "case");
        assert_eq!(parse_link("casement://app/google-chat"), app("google-chat", None));
        assert_eq!(parse_link("casement://app/gmail/work"), app("gmail", Some("work")));
        assert_eq!(parse_link("casement://app/gmail/My%20Work%20%C3%A1"), app("gmail", Some("My Work \u{e1}")), "encoded");
        assert_eq!(parse_link("casement://app/gmail/a+b"), app("gmail", Some("a+b")), "a plus stays");
        assert_eq!(parse_link("casement://app/browser"), app("browser", None));
        assert_eq!(parse_link("casement://app/gmail#top"), app("gmail", None), "a fragment is ignored");
    }

    #[test]
    fn an_application_link_that_is_not_one_is_refused() {
        for bad in [
            "casement://app",
            "casement://app/",
            "casement://app//work",
            "casement://app/nosuchapp",
            "casement://app/gmail/work/more",
            "casement://app/gmail/%20%20",
            "casement://app/gmail/%zz",
            "casement://app/gmail/%C3",
            "casement://app/gmail/%",
            "casement://app/gmail/%0A",
            "casement://app/gmail?x=1",
            "casement://app/browser/work",
            "casement://app/%67mail%00",
            "casement://app/gm\u{0}ail",
            "casement://app/gmail\n",
            "casement://app/gmail/work\u{7f}",
        ] {
            assert!(parse_link(bad).is_err(), "{bad:?} was taken");
        }
        let long = format!("casement://app/gmail/{}", "a".repeat(MAX_ACCOUNT + 1));
        assert!(parse_link(&long).is_err());
        assert!(parse_link(&format!("casement://app/gmail/{}", "a".repeat(MAX_ACCOUNT))).is_ok());
    }

    #[test]
    fn only_a_casement_link_without_credentials_or_a_port_is_taken() {
        for bad in [
            "https://app/gmail",
            "casementx://app/gmail",
            "otherapp://slot/gmail",
            "mailto:a@example.test",
            "javascript:alert(1)",
            "casement:app/gmail",
            "casement:///gmail",
            "casement://user@app/gmail",
            "casement://user:pw@app/gmail",
            "casement://app:80/gmail",
            "casement://other/gmail",
            "",
            "casement://",
            "casement",
        ] {
            assert!(parse_link(bad).is_err(), "{bad:?} was taken");
        }
        assert!(parse_link(&format!("casement://app/{}", "a".repeat(MAX_LINK))).is_err(), "too long");
    }

    #[test]
    fn an_open_link_carries_one_https_address() {
        let open = |raw: &str| match parse_link(raw) {
            Ok(Link::Open { url }) => Ok(url.to_string()),
            Ok(other) => Err(format!("not an open link: {other:?}")),
            Err(e) => Err(e),
        };
        assert_eq!(
            open("casement://open?url=https%3A%2F%2Fteams.live.com%2Fl%2Fx%3Fa%3D1"),
            Ok("https://teams.live.com/l/x?a=1".to_owned())
        );
        assert_eq!(open("casement://open/?url=https://example.org/"), Ok("https://example.org/".to_owned()));
        assert_eq!(
            open("CASEMENT://OPEN?url=https%3A%2F%2FExample.ORG"),
            Ok("https://example.org/".to_owned()),
            "host lower-cased by the parser"
        );
        for bad in [
            "casement://open",
            "casement://open?",
            "casement://open?url=",
            "casement://open?url=http%3A%2F%2Fexample.org%2F",
            "casement://open?url=ftp%3A%2F%2Fexample.org%2F",
            "casement://open?url=javascript%3Aalert(1)",
            "casement://open?url=data%3Atext%2Fhtml%2Cx",
            "casement://open?url=file%3A%2F%2F%2FC%3A%2Fx",
            "casement://open?url=casement%3A%2F%2Fapp%2Fgmail",
            "casement://open?url=https%3A%2F%2Fuser%3Apw%40example.org%2F",
            "casement://open?url=https%3A%2F%2Fexample.org%40evil.test%2F",
            "casement://open?url=https%3A%2F%2F",
            "casement://open?url=https%3A%2F%2Fexample.org%2F%0Aevil",
            "casement://open?url=https%3A%2F%2Fexample.org%2F%09",
            "casement://open?url=https%3A%2F%2Fexample.org%2Fa%20b",
            "casement://open?url=https%3A%2F%2Fexample.org%2F&url=https%3A%2F%2Fother.example%2F",
            "casement://open?url=https%3A%2F%2Fexample.org%2F&x=1",
            "casement://open?next=https%3A%2F%2Fexample.org%2F",
            "casement://open/extra?url=https%3A%2F%2Fexample.org%2F",
        ] {
            assert!(open(bad).is_err(), "{bad:?} was taken: {:?}", open(bad));
        }
        let long = format!("casement://open?url=https%3A%2F%2Fexample.org%2F{}", "a".repeat(MAX_TARGET));
        assert!(open(&long).is_err());
    }

    #[test]
    fn an_open_link_goes_to_the_application_that_holds_the_host_else_the_browser() {
        let to = |address: &str| target_app(&Url::parse(address).expect("an address"));
        assert_eq!(to("https://teams.live.com/l/meetup-join/x"), "teams");
        assert_eq!(to("https://mail.google.com/mail/u/0/"), "gmail");
        assert_eq!(to("https://acme.slack.com/archives/C1"), "slack");
        assert_eq!(to("https://www.messenger.com/t/1"), "facebook");
        assert_eq!(to("https://evilteams.live.com/"), "onedrive", "under live.com, which OneDrive lists, and not Teams'");
        assert_eq!(to("https://teams.live.com.evil.example/"), "browser");
        assert_eq!(to("https://example.org/"), "browser");
        assert_eq!(to("https://login.microsoftonline.com/"), "browser", "a sign-in host holds nothing");
    }

    #[test]
    fn a_link_is_found_among_the_arguments_in_any_case_of_its_scheme() {
        assert_eq!(in_args(["casement.exe", "casement://app/gmail"]), Some("casement://app/gmail".to_owned()));
        assert_eq!(in_args(["CASEMENT://app/gmail"]), Some("CASEMENT://app/gmail".to_owned()));
        assert_eq!(in_args(["--open", "gmail"]), None);
        assert_eq!(in_args(["casement"]), None);
        assert_eq!(in_args(["casement.exe"]), None);
        assert_eq!(in_args(["casement:"]), None);
        assert_eq!(in_args(["\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}"]), None, "no panic on a char boundary");
        assert_eq!(in_args(Vec::<String>::new()), None);
    }

    #[test]
    fn a_log_note_has_host_and_path_and_never_a_query_or_fragment() {
        let note_of = note("casement://open?url=https%3A%2F%2Fexample.org%2Fsecret-path%3Ftoken%3Dabc#frag");
        assert_eq!(note_of, "casement://open");
        for leaked in ["example", "secret", "token", "abc", "frag", "?", "#"] {
            assert!(!note_of.contains(leaked), "{leaked} in {note_of}");
        }
        assert_eq!(note("casement://app/gmail/work"), "casement://app/gmail/work");
        assert_eq!(note("https://example.org/a?b=c"), "https:");
        assert_eq!(note("not a link"), "an unreadable address");
    }
}
