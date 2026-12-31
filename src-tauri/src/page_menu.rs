//! Casement's own tools in the right click of a page (operator, 2026-12-30, BACKLOG B-158): *"algo que cuando yo le dé clic derecho
//! en cualquier página dentro de casa me tenga herramientas custom como copiar referencia, enviársela al chat de Lumi, copiarla para
//! ChatGPT […] o copiarla para Teams"*.
//!
//! What is handed on is a [`Reference`]: the text the person marked, and the name and address of where it comes from. With nothing
//! marked it is the link or the picture under the pointer, or else the page. The tools differ in the form they give it:
//! - **Lumi** puts it over the question box of the panel as a card (`quote.rs`), for the person to write the question and send;
//! - **Reference** copies it as plain text;
//! - **AI** copies it as Markdown, with the source before the place where the question goes;
//! - **Teams** copies it as formatted text (a quote and a link), with the plain text beside it for a place that takes no format.
//!
//! The group is added to the engine's own menu (`ContextMenuRequested`), outside the page: nothing is put in the page, no content
//! policy can refuse it and the page cannot see it. A page that draws a menu of its own in place of the engine's shows no
//! Casement group there. Nothing is sent by any tool.

use tauri::{AppHandle, Emitter, Manager, Url, Webview};

use crate::quote::Quote;

/// The panel takes a quote (its host's `onHanded`, `src/lumi.tsx`).
const QUOTE: &str = "page-quote";
/// The panel says that nothing was copied, or that Lumi got nothing, and why.
const COPY_FAILED: &str = "page-copy-failed";
const QUOTE_FAILED: &str = "page-quote-failed";

/// What was right-clicked, as the engine tells it; a part that is not there is empty.
#[derive(Debug, Clone, Default)]
struct Clicked {
    selection: String,
    link: String,
    link_text: String,
    image: String,
    title: String,
    page: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Reference {
    text: String,
    title: String,
    url: Option<Url>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tool {
    Lumi,
    Reference,
    Ai,
    Teams,
}

impl Tool {
    const ALL: [Tool; 4] = [Tool::Lumi, Tool::Reference, Tool::Ai, Tool::Teams];

    /// Its line in the menu, in the panel's language (`theme::LUMI_LOCALES`).
    fn word(self, locale: &str) -> &'static str {
        match (self, locale) {
            (Tool::Lumi, "es") => "Enviar a Lumi",
            (Tool::Lumi, "pt-BR") => "Enviar para Lumi",
            (Tool::Lumi, _) => "Send to Lumi",
            (Tool::Reference, "es") => "Copiar referencia",
            (Tool::Reference, "pt-BR") => "Copiar referência",
            (Tool::Reference, _) => "Copy reference",
            (Tool::Ai, "es") => "Copiar para ChatGPT u otra IA",
            (Tool::Ai, "pt-BR") => "Copiar para ChatGPT ou outra IA",
            (Tool::Ai, _) => "Copy for ChatGPT or another AI",
            (Tool::Teams, "es") => "Copiar para Teams",
            (Tool::Teams, "pt-BR") => "Copiar para o Teams",
            (Tool::Teams, _) => "Copy for Teams",
        }
    }
}

/// An address a reader can open: a web one, without a user or password in it.
fn web(address: &str) -> Option<Url> {
    let mut url = Url::parse(address).ok().filter(|url| matches!(url.scheme(), "http" | "https"))?;
    let _ = url.set_username("");
    let _ = url.set_password(None);
    Some(url)
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn reference(clicked: &Clicked) -> Reference {
    let text = clicked.selection.trim().replace("\r\n", "\n");
    let of_page = one_line(&clicked.title);
    let (title, url) = if !text.is_empty() {
        (of_page, web(&clicked.page))
    } else if let Some(link) = web(&clicked.link) {
        (one_line(&clicked.link_text), Some(link))
    } else if let Some(image) = web(&clicked.image) {
        (of_page, Some(image))
    } else {
        (of_page, web(&clicked.page))
    };
    let title = if title.is_empty() { url.as_ref().and_then(Url::host_str).unwrap_or_default().to_owned() } else { title };
    Reference { text, title, url }
}

/// The marked text, then the name and the address of its source, each on a line of its own.
fn plain(of: &Reference) -> String {
    let mut lines = Vec::new();
    if !of.text.is_empty() {
        lines.push(format!("“{}”", of.text));
    }
    lines.extend((!of.title.is_empty()).then(|| of.title.clone()));
    lines.extend(of.url.as_ref().map(Url::to_string));
    lines.join("\n")
}

/// Markdown for the box of an AI. The address goes as `/tab url` tells it: what looks like a token in it stays in this computer.
fn markdown(of: &Reference, locale: &str) -> String {
    let source = match locale {
        "es" => "Fuente",
        "pt-BR" => "Fonte",
        _ => "Source",
    };
    let from: Vec<String> =
        (!of.title.is_empty()).then(|| of.title.clone()).into_iter().chain(of.url.as_ref().map(crate::tabs::told_address)).collect();
    let mut out = String::new();
    if !of.text.is_empty() {
        out = of.text.lines().map(|line| format!("> {line}").trim_end().to_owned()).collect::<Vec<_>>().join("\n");
        out.push_str("\n\n");
    }
    out.push_str(&format!("{source}: {}\n\n", from.join(", ")));
    out
}

/// Formatted text for a message of Teams: the marked text as a quote, its source as a link.
fn html(of: &Reference) -> String {
    use crate::toast::escape;
    let mut out = String::new();
    if !of.text.is_empty() {
        out = format!("<blockquote>{}</blockquote>", of.text.lines().map(escape).collect::<Vec<_>>().join("<br>"));
    }
    let title = escape(&of.title);
    match &of.url {
        Some(url) => out.push_str(&format!("<p><a href=\"{}\">{title}</a></p>", escape(url.as_str()))),
        None => out.push_str(&format!("<p>{title}</p>")),
    }
    out
}

/// The panel's language.
fn locale(app: &AppHandle) -> String {
    app.try_state::<crate::theme::Store>()
        .and_then(|store| store.0.lock().ok().map(|settings| settings.lumi_locale()))
        .unwrap_or_else(|| "en".to_owned())
}

/// The panel takes it, and the keyboard goes to the panel so the question is typed next. With nothing marked the address is the text:
/// of an address the panel and the model get only the host name.
fn hand_to_lumi(app: &AppHandle, of: &Reference) -> Result<(), String> {
    let address = of.url.as_ref().map(crate::tabs::told_address);
    let text = if of.text.is_empty() { address.as_deref().unwrap_or_default() } else { of.text.as_str() };
    let quote = Quote::of(text, &of.title, address.clone()).ok_or("the secret filter could not run")?;
    if let Some(panel) = app.get_webview("lumi") {
        let _ = panel.set_focus();
    }
    app.emit_to("lumi", QUOTE, quote).map_err(|e| e.to_string())
}

#[cfg(windows)]
fn copy(text: String, formatted: Option<String>) -> Result<(), String> {
    let mut clipboard = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    match formatted {
        Some(html) => clipboard.set().html(html, Some(text)),
        None => clipboard.set().text(text),
    }
    .map_err(|e| e.to_string())
}

/// Does what `tool` says, off the interface thread: another program may hold the clipboard for a moment.
#[cfg(windows)]
fn run(app: &AppHandle, tool: Tool, clicked: &Clicked) {
    let app = app.clone();
    let of = reference(clicked);
    std::thread::spawn(move || {
        let done = match tool {
            Tool::Lumi => hand_to_lumi(&app, &of),
            Tool::Reference => copy(plain(&of), None),
            Tool::Ai => copy(markdown(&of, &locale(&app)), None),
            Tool::Teams => copy(plain(&of), Some(html(&of))),
        };
        if let Err(e) = done {
            eprintln!("page menu: {tool:?} was not done: {e}");
            let _ = app.emit_to("lumi", if tool == Tool::Lumi { QUOTE_FAILED } else { COPY_FAILED }, e);
        }
    });
}

/// Puts the group in the menu of `page`, for as long as the page lives.
#[cfg(windows)]
pub(crate) fn attach(app: &AppHandle, page: &Webview) {
    let app = app.clone();
    let _ = page.with_webview(move |platform| {
        if let Err(e) = imp::attach(app, &platform) {
            eprintln!("page menu: this page has no Casement tools in its right click: {e}");
        }
    });
}

#[cfg(not(windows))]
pub(crate) fn attach(_app: &AppHandle, _page: &Webview) {}

#[cfg(windows)]
mod imp {
    use tauri::webview::PlatformWebview;
    use tauri::AppHandle;
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2, ICoreWebView2ContextMenuRequestedEventArgs, ICoreWebView2Environment9, ICoreWebView2_11,
        COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND, COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SEPARATOR,
        COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SUBMENU,
    };
    use webview2_com::{take_pwstr, ContextMenuRequestedEventHandler, CustomItemSelectedEventHandler};
    use windows::core::{Interface, Result, HSTRING, PWSTR};

    use super::{Clicked, Tool};

    pub(super) fn attach(app: AppHandle, platform: &PlatformWebview) -> Result<()> {
        // SAFETY: runs on the interface thread that owns the controller, which `with_webview` hands out live.
        let core: ICoreWebView2_11 = unsafe { platform.controller().CoreWebView2() }?.cast()?;
        let environment: ICoreWebView2Environment9 = platform.environment().cast()?;
        let asked = ContextMenuRequestedEventHandler::create(Box::new(move |core, args| {
            if let (Some(core), Some(args)) = (core, args) {
                if let Err(e) = offer(&app, &environment, &core, &args) {
                    eprintln!("page menu: the menu was shown without Casement's tools: {e}");
                }
            }
            Ok(())
        }));
        let mut token = 0;
        // SAFETY: `core` is live and this is its own thread; the engine takes its own reference to the handler.
        unsafe { core.add_ContextMenuRequested(&asked, &mut token) }
    }

    /// Adds the group to the menu about to be shown.
    fn offer(
        app: &AppHandle,
        environment: &ICoreWebView2Environment9,
        core: &ICoreWebView2,
        args: &ICoreWebView2ContextMenuRequestedEventArgs,
    ) -> Result<()> {
        let clicked = clicked(core, args)?;
        let locale = super::locale(app);
        // SAFETY: every interface here is live, given by the engine inside its own event on this thread or just made by it; the
        // strings outlive the calls, which copy them, and the engine takes its own reference to each handler and item.
        unsafe {
            let group = environment.CreateContextMenuItem(&HSTRING::from("Casement"), None, COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SUBMENU)?;
            let children = group.Children()?;
            for (at, tool) in (0..).zip(Tool::ALL) {
                let item = environment.CreateContextMenuItem(
                    &HSTRING::from(tool.word(&locale)),
                    None,
                    COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND,
                )?;
                let (app, clicked) = (app.clone(), clicked.clone());
                let chosen = CustomItemSelectedEventHandler::create(Box::new(move |_, _| {
                    super::run(&app, tool, &clicked);
                    Ok(())
                }));
                let mut token = 0;
                item.add_CustomItemSelected(&chosen, &mut token)?;
                children.InsertValueAtIndex(at, &item)?;
            }
            let line = environment.CreateContextMenuItem(&HSTRING::new(), None, COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SEPARATOR)?;
            let menu = args.MenuItems()?;
            menu.InsertValueAtIndex(0, &group)?;
            menu.InsertValueAtIndex(1, &line)
        }
    }

    fn clicked(core: &ICoreWebView2, args: &ICoreWebView2ContextMenuRequestedEventArgs) -> Result<Clicked> {
        /// A text the engine gives; empty when there is none of it under the pointer.
        fn told(read: impl FnOnce(*mut PWSTR) -> Result<()>) -> String {
            let mut value = PWSTR::null();
            match read(&mut value) {
                Ok(()) if !value.is_null() => take_pwstr(value),
                _ => String::new(),
            }
        }
        // SAFETY: `core` and `args` are live interfaces of this thread; each call writes one string that `take_pwstr` frees.
        unsafe {
            let target = args.ContextMenuTarget()?;
            Ok(Clicked {
                selection: told(|value| target.SelectionText(value)),
                link: told(|value| target.LinkUri(value)),
                link_text: told(|value| target.LinkText(value)),
                image: told(|value| target.SourceUri(value)),
                title: told(|value| core.DocumentTitle(value)),
                page: told(|value| target.PageUri(value)),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> Clicked {
        let page = format!("https://{}:{}@site.test/a?q=1", "someone", "word");
        Clicked { title: "Rust  &\n friends".to_owned(), page, ..Clicked::default() }
    }

    fn marked(text: &str) -> Clicked {
        Clicked { selection: text.to_owned(), ..page() }
    }

    #[test]
    fn marked_text_wins_over_the_link_under_it_and_names_the_page() {
        let of = reference(&Clicked { link: "https://other.test/".to_owned(), ..marked("  one\r\ntwo ") });
        assert_eq!((of.text.as_str(), of.title.as_str()), ("one\ntwo", "Rust & friends"));
        assert_eq!(of.url.unwrap().as_str(), "https://site.test/a?q=1");
    }

    #[test]
    fn with_nothing_marked_it_is_the_link_then_the_picture_then_the_page() {
        let link = Clicked { link: "https://other.test/x".to_owned(), link_text: "Read\nmore".to_owned(), ..page() };
        assert_eq!(plain(&reference(&link)), "Read more\nhttps://other.test/x");
        let bare = Clicked { link_text: String::new(), ..link };
        assert_eq!(plain(&reference(&bare)), "other.test\nhttps://other.test/x");
        let picture = Clicked { image: "https://cdn.test/p.png".to_owned(), ..page() };
        assert_eq!(plain(&reference(&picture)), "Rust & friends\nhttps://cdn.test/p.png");
        assert_eq!(plain(&reference(&page())), "Rust & friends\nhttps://site.test/a?q=1");
    }

    #[test]
    fn an_address_that_is_not_of_the_web_is_never_handed_on() {
        for address in ["javascript:alert(1)", "data:image/png;base64,AAAA", "mailto:a@b.test", "about:blank", ""] {
            let of =
                reference(&Clicked { link: address.to_owned(), image: address.to_owned(), page: address.to_owned(), ..Clicked::default() });
            assert_eq!(of, Reference { text: String::new(), title: String::new(), url: None }, "{address}");
        }
    }

    #[test]
    fn an_ai_gets_a_quote_and_its_source_without_what_looks_like_a_token() {
        let of = reference(&Clicked { page: "https://site.test/a?token=abc&q=1".to_owned(), ..marked("one\n\ntwo") });
        assert_eq!(markdown(&of, "es"), "> one\n>\n> two\n\nFuente: Rust & friends, https://site.test/a?token=<3 characters>&q=1\n\n");
        assert!(markdown(&of, "pt-BR").contains("\n\nFonte: "));
        assert_eq!(markdown(&reference(&page()), "en"), "Source: Rust & friends, https://site.test/a?q=1\n\n");
    }

    #[test]
    fn teams_gets_the_text_of_the_page_as_text_and_never_as_tags() {
        let of = reference(&marked("a <b>bold</b>\nline"));
        assert_eq!(
            html(&of),
            "<blockquote>a &lt;b&gt;bold&lt;/b&gt;<br>line</blockquote><p><a href=\"https://site.test/a?q=1\">Rust &amp; friends</a></p>"
        );
        assert_eq!(plain(&of), "“a <b>bold</b>\nline”\nRust & friends\nhttps://site.test/a?q=1");
    }

    #[test]
    fn every_tool_has_its_own_word_in_each_language_of_the_panel() {
        for locale in crate::theme::LUMI_LOCALES {
            let words: std::collections::HashSet<_> = Tool::ALL.into_iter().map(|tool| tool.word(locale)).collect();
            assert_eq!(words.len(), Tool::ALL.len(), "{locale}");
        }
        assert_ne!(Tool::Reference.word("es"), Tool::Reference.word("pt-BR"));
        assert_ne!(Tool::Reference.word("es"), Tool::Reference.word("en"));
    }
}
