//! Casement's own Windows toast (docs/BACKLOG.md B-110, slices 5 and 6): what a count that rose, or a notification a page showed
//! (`new Notification(...)`), is announced with. Brought from the reference shell's `src-tauri/src/toast.rs` (its XML at `:107-141`, its identity at
//! `:150-176`, its show and clear at `:206-225`) and the reference shell's `notify.rs:787-859`.
//!
//! What differs from the reference shell, and why:
//! - **The click is answered in this process.** the reference shell's toast launches `<scheme>://slot/<id>` through Windows' protocol activation, so a
//!   click works even after the reference shell was closed and from the notification centre long after (`toast.rs:1-5`, `links.rs`). Casement
//!   registers no URL scheme, so the click is the toast's `Activated` event on the object this process kept: it selects that tab and shows
//!   the window while Casement runs. A click on a toast that is in the notification centre after the process restarted does nothing
//!   (docs/BUGS.md; not observed on a live machine).
//! - **No per-service icon.** the reference shell shows the account's own service icon (`toast.rs:29-52`); the toast here carries Casement's own.
//! - **Silent**, as the reference shell's (`toast.rs:109`, operator 2026-10-20): shown, never with Windows' notification sound.
//!
//! The identity is the application's `identifier` (`tauri.conf.json`) registered under `HKCU\Software\Classes\AppUserModelId\<id>` with a
//! display name and an icon, which is what Windows needs to show an unpackaged application's toast under its own name (the reference shell
//! `toast.rs:12-16`).

use tauri::AppHandle;

use crate::unread::ToastText;

/// Windows' limit on a toast's tag and group, in characters (the reference shell `toast.rs:188`).
const TAG_LIMIT: usize = 64;

/// `text` as XML text and attribute value: a page's words are never markup here (the reference shell `toast.rs:131-142`).
pub(crate) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            // The characters XML 1.0 forbids (controls but tab, newline and carriage return) would make Windows refuse the whole toast.
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}

/// The XML of one toast: the title and body as its two lines, the attribution line when there is one, a click that brings the
/// application to the foreground carrying `launch` (the reference shell `toast.rs:107-129`, with a foreground activation in place of a protocol one).
pub(crate) fn content(text: &ToastText, launch: &str) -> String {
    let attribution =
        text.attribution.as_deref().map(|a| format!(r#"<text placement="attribution">{}</text>"#, escape(a))).unwrap_or_default();
    format!(
        r#"<toast launch="{}" activationType="foreground"><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text>{}</binding></visual><audio silent="true"/></toast>"#,
        escape(launch),
        escape(&text.title),
        escape(&text.body),
        attribution
    )
}

/// A tag or group Windows takes: `text` itself when it fits, else a stable 16-hex-digit hash of it (FNV-1a), so a page's long tag still
/// names one conversation (the reference shell `toast.rs:192-203`).
pub(crate) fn fitted(text: &str) -> String {
    if text.chars().count() <= TAG_LIMIT {
        return text.to_owned();
    }
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3));
    format!("{hash:016x}")
}

/// What a click on tab `tab_id`'s toast carries.
pub(crate) fn launch_of(tab_id: u32) -> String {
    format!("tab={tab_id}")
}

/// The toast group of tab `tab_id`: its toasts leave the notification centre together when the person opens the tab.
fn group_of(tab_id: u32) -> String {
    format!("tab-{tab_id}")
}

/// Registers the application's identity for toasts for the current user: the display name and the icon, written under the data root
/// (the reference shell `toast.rs:150-176`, at every ordinary start). A failure is logged, never fatal: the toast then shows without a name, or not.
#[cfg(windows)]
pub(crate) fn declare_to_windows(app: &AppHandle) {
    use windows_registry::CURRENT_USER;
    const ICON_PNG: &[u8] = include_bytes!("../icons/128x128.png");
    let aumid = app.config().identifier.clone();
    let dir = crate::paths::data(&["notify"]);
    let declared = (|| -> Result<(), String> {
        std::fs::create_dir_all(&dir).map_err(|e| format!("the folder was not made: {e}"))?;
        let icon = dir.join("casement-128.png");
        if std::fs::read(&icon).ok().as_deref() != Some(ICON_PNG) {
            std::fs::write(&icon, ICON_PNG).map_err(|e| format!("the icon was not written: {e}"))?;
        }
        let key = CURRENT_USER
            .create(format!(r"Software\Classes\AppUserModelId\{aumid}"))
            .map_err(|e| format!("the identity key was not made: {e}"))?;
        key.set_string("DisplayName", "Casement").map_err(|e| format!("the display name was not set: {e}"))?;
        key.set_string("IconUri", icon.display().to_string()).map_err(|e| format!("the icon was not set: {e}"))?;
        Ok(())
    })();
    if let Err(e) = declared {
        eprintln!("toast: the notification identity was not declared: {e}");
    }
}

#[cfg(not(windows))]
pub(crate) fn declare_to_windows(_app: &AppHandle) {}

/// Shows `text` as a toast of tab `tab_id`, in the tab's group with `tag` (a later toast of the same group and tag replaces the one
/// before it). A click selects the tab, shows the window and, when `clicked` is given (a page's own notification), reports the click to
/// the page so it opens what it was about. A refusal by Windows is logged with its cause and nothing else.
#[cfg(windows)]
pub(crate) fn show(app: &AppHandle, tab_id: u32, text: &ToastText, tag: &str, clicked: Option<u64>) {
    use windows::core::{IInspectable, HSTRING};
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Foundation::TypedEventHandler;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
    let xml = content(text, &launch_of(tab_id));
    let aumid = app.config().identifier.clone();
    let shown = (|| -> windows::core::Result<()> {
        let document = XmlDocument::new()?;
        document.LoadXml(&HSTRING::from(xml.as_str()))?;
        let toast = ToastNotification::CreateToastNotification(&document)?;
        toast.SetTag(&HSTRING::from(fitted(tag)))?;
        toast.SetGroup(&HSTRING::from(fitted(&group_of(tab_id))))?;
        let opener = app.clone();
        toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(move |_, _| {
            crate::tabs::open_from_toast(&opener, tab_id, clicked);
            Ok(())
        }))?;
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(aumid.as_str()))?.Show(&toast)
    })();
    if let Err(e) = shown {
        eprintln!("toast: a notification was not shown: {e}");
    }
}

#[cfg(not(windows))]
pub(crate) fn show(_app: &AppHandle, _tab_id: u32, _text: &ToastText, _tag: &str, _clicked: Option<u64>) {}

/// Removes tab `tab_id`'s toasts from the notification centre: the person opened the tab, as Slack and Teams clear theirs once read
/// (the reference shell `toast.rs:218-225`).
#[cfg(windows)]
pub(crate) fn clear(app: &AppHandle, tab_id: u32) {
    use windows::core::HSTRING;
    use windows::UI::Notifications::ToastNotificationManager;
    let aumid = app.config().identifier.clone();
    let cleared = ToastNotificationManager::History()
        .and_then(|h| h.RemoveGroupWithId(&HSTRING::from(fitted(&group_of(tab_id))), &HSTRING::from(aumid.as_str())));
    if let Err(e) = cleared {
        eprintln!("toast: the toasts of tab {tab_id} were not cleared: {e}");
    }
}

#[cfg(not(windows))]
pub(crate) fn clear(_app: &AppHandle, _tab_id: u32) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(title: &str, body: &str, attribution: Option<&str>) -> ToastText {
        ToastText { title: title.to_owned(), body: body.to_owned(), attribution: attribution.map(str::to_owned) }
    }

    #[test]
    fn a_page_s_words_are_never_markup() {
        let xml = content(&text(r#"</text><script>"x"</script>"#, "a & b < c > d 'e'", Some("<Slack>")), r#"tab="1""#);
        assert!(!xml.contains("<script>"), "{xml}");
        assert!(xml.contains("&lt;/text&gt;&lt;script&gt;&quot;x&quot;&lt;/script&gt;"), "{xml}");
        assert!(xml.contains("a &amp; b &lt; c &gt; d &apos;e&apos;"), "{xml}");
        assert!(xml.contains(r#"placement="attribution">&lt;Slack&gt;<"#), "{xml}");
        assert!(xml.contains(r#"launch="tab=&quot;1&quot;""#), "the launch value is escaped too: {xml}");
        assert_eq!(xml.matches("<text").count(), 3, "title, body and attribution only");
    }

    #[test]
    fn a_toast_without_an_attribution_has_two_lines_and_is_silent() {
        let xml = content(&text("WhatsApp", "3 new", None), "tab=4");
        assert_eq!(xml.matches("<text").count(), 2);
        assert!(xml.contains(r#"launch="tab=4" activationType="foreground""#));
        assert!(xml.contains(r#"<audio silent="true"/>"#));
    }

    #[test]
    fn a_control_character_a_page_sent_is_dropped_so_windows_does_not_refuse_the_toast() {
        let xml = content(&text("a\u{0}b\u{1b}c\u{8}d", "line\none\ttab", None), "tab=1");
        assert!(xml.contains("<text>abcd</text>"), "{xml}");
        assert!(xml.contains("line\none\ttab"));
    }

    #[test]
    fn a_tag_that_fits_is_kept_and_a_long_one_becomes_a_stable_hash() {
        assert_eq!(fitted("count"), "count");
        let exact = "a".repeat(TAG_LIMIT);
        assert_eq!(fitted(&exact), exact);
        let long = "a".repeat(TAG_LIMIT + 1);
        assert_eq!(fitted(&long).len(), 16);
        assert_eq!(fitted(&long), fitted(&long));
        assert_ne!(fitted(&long), fitted(&"b".repeat(TAG_LIMIT + 1)));
    }

    #[test]
    fn a_click_names_its_tab_and_the_group_follows_it() {
        assert_eq!(launch_of(7), "tab=7");
        assert_eq!(group_of(7), "tab-7");
        assert_eq!(launch_of(u32::MAX), "tab=4294967295");
    }
}
