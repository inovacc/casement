//! What the pages download (BUGS B-no-command-downloads-a-file-from-a-page, B-page-download-button-leaves-no-file).
//!
//! `/tab downloads` lists what the pages downloaded since Casement started. `/tab downloads [@<app>] to <folder>` sends the files of
//! that tab to a folder; `to default` ends it. The choice belongs to one tab and to the host its page is on when it is made: another
//! tab, or the same tab on another host, keeps the engine's folder (the person's Downloads).
//!
//! The end of every download is said, a file that was not saved too: in Lumi's panel, as a Windows notice, and in the database as a
//! run of the application (`/app state <app>`). The library marks each download as handled, so the engine draws no list of its own
//! (`wry-0.57.3/src/webview2/mod.rs`, `SetHandled`): with no notice here the person would see nothing.
//!
//! A page that starts a second file by itself, with no press of the person, asks for "several downloads". An application that does
//! not list it (`apps::Permission::Downloads`), and the Browser, are refused, and the engine keeps a refusal in the profile and does
//! not ask again (`page_notify.rs` found the same for notifications). So what the profile keeps is
//! taken away ([`ask_again`]): the engine asks each time, a tab with a folder is let through, and a refusal is said.
//!
//! An address is never kept or said: it can carry a token. In a locked account's tab the file's name is not said either.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::Serialize;
use tauri::webview::DownloadEvent;
use tauri::{AppHandle, Emitter, Url, Webview};

use crate::page_file::{split_target, unquoted};
use crate::unread::ToastText;

pub(crate) const USAGE: &str = "Use /tab downloads (what the pages downloaded), /tab downloads [@<app>] to <folder> (the files of that tab go there) or /tab downloads [@<app>] to default.";

/// What is said of a file the engine holds.
const HELD: &str =
    "its file is on disk, but the web engine did not end the download. Copy it to another folder: closing Casement deletes it.";

/// The event Lumi's panel shows as a note.
const TOLD: &str = "page-download";
/// How many ended downloads the list keeps; the database keeps them all.
const KEPT: usize = 30;
/// How long a file does not grow before it is said to be held.
const QUIET: Duration = Duration::from_secs(10);

/// What a line of `/tab downloads` asks.
#[derive(Debug, PartialEq, Eq)]
enum Asked<'a> {
    List,
    /// The folder of a tab's files; none is the engine's own.
    Folder {
        target: Option<&'a str>,
        folder: Option<PathBuf>,
    },
}

fn parse(args: &str) -> Result<Asked<'_>, String> {
    if args.trim().is_empty() {
        return Ok(Asked::List);
    }
    let (target, rest) = split_target(args);
    let folder = rest.strip_prefix("to").filter(|after| after.starts_with(char::is_whitespace)).and_then(|after| unquoted(after.trim()));
    let Some(folder) = folder.filter(|f| !f.is_empty() && target != Some("")) else { return Err(USAGE.to_owned()) };
    if folder.eq_ignore_ascii_case("default") {
        return Ok(Asked::Folder { target, folder: None });
    }
    let folder = PathBuf::from(folder);
    if !folder.is_absolute() {
        return Err(format!("The folder must be whole, from its drive: {}", folder.display()));
    }
    Ok(Asked::Folder { target, folder: Some(folder) })
}

/// Where the files of one tab go while its page is on `host`.
struct Chosen {
    view: String,
    host: String,
    folder: PathBuf,
}

/// A download that has not ended.
struct Running {
    view: String,
    url: Url,
    path: PathBuf,
    started_at: String,
    /// Told the path when it ends, or none when it was not saved.
    awaited: Option<Sender<Option<PathBuf>>>,
    /// Whether the person was told that the engine holds it.
    told: bool,
}

impl Running {
    /// Whether its file is on disk and has not grown for `quiet` with no end told. The engine does this with a kind it calls dangerous
    /// when no press came just before (an `.eml` asked for by a timer): it waits for an approval, and a close of Casement deletes the file
    /// (111 mails on 2026-12-26: cancelled, "user shutdown", in the engine's own table). Casement does not approve it.
    fn held(&self, quiet: Duration) -> bool {
        let still = |m: std::fs::Metadata| m.modified().ok().and_then(|at| at.elapsed().ok()).is_some_and(|since| since >= quiet);
        std::fs::metadata(&self.path).is_ok_and(|m| m.len() > 0 && still(m))
    }
}

/// The next file of a tab, which a command waits for ([`next_file`]).
struct Awaited {
    view: String,
    folder: PathBuf,
    /// What its name begins with, before the one the page gives it.
    prefix: String,
    /// Another kind of file is not the one waited for.
    extension: &'static str,
    end: Sender<Option<PathBuf>>,
}

struct Book {
    chosen: Vec<Chosen>,
    awaited: Vec<Awaited>,
    running: Vec<Running>,
    /// The newest first, each with the tab it came from.
    ended: VecDeque<(String, String)>,
}

static BOOK: Mutex<Book> = Mutex::new(Book::new());

fn book() -> MutexGuard<'static, Book> {
    BOOK.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Book {
    const fn new() -> Self {
        Self { chosen: Vec::new(), awaited: Vec::new(), running: Vec::new(), ended: VecDeque::new() }
    }

    fn choose(&mut self, view: &str, host: &str, folder: Option<PathBuf>) {
        self.chosen.retain(|c| c.view != view);
        if let Some(folder) = folder {
            self.chosen.push(Chosen { view: view.to_owned(), host: host.to_owned(), folder });
        }
    }

    /// One command waits in a tab at a time: a new one takes the place of another.
    fn wait_for(&mut self, view: &str, folder: &Path, prefix: &str, extension: &'static str, end: Sender<Option<PathBuf>>) {
        self.awaited.retain(|a| a.view != view);
        self.awaited.push(Awaited { view: view.to_owned(), folder: folder.to_path_buf(), prefix: prefix.to_owned(), extension, end });
    }

    fn folder(&self, view: &str, host: Option<&str>) -> Option<&Path> {
        self.chosen.iter().find(|c| c.view == view && Some(c.host.as_str()) == host).map(|c| c.folder.as_path())
    }

    /// The path a download that starts now is written to: in the folder of the command that waits for it, or in the tab's chosen one,
    /// under a name no file there and no running download has; else (none chosen, or it is gone) the one the engine `offered`.
    fn start(&mut self, view: &str, host: Option<&str>, url: Url, offered: &Path, started_at: String) -> PathBuf {
        let at = self
            .awaited
            .iter()
            .position(|a| a.view == view && offered.extension().is_some_and(|kind| kind.eq_ignore_ascii_case(a.extension)));
        let awaited = at.map(|at| self.awaited.remove(at));
        let taken = |p: &Path| p.exists() || self.running.iter().any(|r| same(&r.path, p));
        let path = match (&awaited, self.folder(view, host).filter(|f| f.is_dir()), offered.file_name()) {
            (Some(a), _, Some(name)) => free(&a.folder, Path::new(&format!("{}{}", a.prefix, name.to_string_lossy())), taken),
            (None, Some(folder), Some(name)) => free(folder, Path::new(name), taken),
            _ => offered.to_path_buf(),
        };
        self.running.push(Running {
            view: view.to_owned(),
            url,
            path: path.clone(),
            started_at,
            awaited: awaited.map(|a| a.end),
            told: false,
        });
        path
    }

    /// Takes out the running download of `url` in `view`: the oldest, when the page asked for one address twice.
    fn end(&mut self, view: &str, url: &Url) -> Option<Running> {
        let at = self.running.iter().position(|r| r.view == view && r.url == *url)?;
        Some(self.running.remove(at))
    }

    /// Whether the person is to be told now that `path` is held: once per tab, while one that was told is still there.
    fn tell_held(&mut self, view: &str, path: &Path, quiet: Duration) -> bool {
        if self.running.iter().any(|r| r.view == view && r.told) {
            return false;
        }
        let held = self.running.iter_mut().find(|r| r.view == view && r.path == path && r.held(quiet));
        held.map(|r| r.told = true).is_some()
    }

    fn unended(&self) -> Option<String> {
        let count = self.running.len();
        (count > 0).then(|| {
            format!(
                "Casement was not closed: downloads that have not ended: {count}. A close deletes their files. /tab downloads lists them; copy what is on disk to another folder. /quit anyway closes."
            )
        })
    }

    fn keep(&mut self, view: &str, text: &str) {
        self.ended.push_front((view.to_owned(), text.to_owned()));
        self.ended.truncate(KEPT);
    }

    /// The text of `/tab downloads`. `locked` says whether a tab's account is locked: its files are counted, not named.
    fn list(&self, locked: impl Fn(&str) -> bool) -> String {
        let mut lines: Vec<String> =
            self.chosen.iter().map(|c| format!("The files the page on {} downloads go to {}.", c.host, c.folder.display())).collect();
        lines.extend(self.running.iter().map(|r| {
            let name = name_of(&r.path, locked(&r.view));
            if r.held(QUIET) {
                format!("Downloading {name}: {HELD}")
            } else {
                format!("Downloading {name}.")
            }
        }));
        lines.extend(
            self.ended.iter().map(|(view, text)| if locked(view) { "A download of a locked account.".to_owned() } else { text.clone() }),
        );
        if lines.is_empty() {
            return "No page has downloaded a file since Casement started.".to_owned();
        }
        lines.join("\n")
    }
}

/// Whether two paths name one file: Windows does not tell `A.pdf` from `a.pdf`.
fn same(a: &Path, b: &Path) -> bool {
    // By their parts, so that `C:/d/a` and `C:\d\a` are one file too.
    let parts = |p: &Path| p.components().map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase()).collect::<Vec<_>>();
    parts(a) == parts(b)
}

/// `name` in `folder`, or the first `name (2)`, `name (3)` that is not `taken`: a download never writes over a file.
fn free(folder: &Path, name: &Path, taken: impl Fn(&Path) -> bool) -> PathBuf {
    // A folder typed with `/` is written with the separator of this system: the engine stops a download whose path mixes both.
    let folder: PathBuf = folder.components().collect();
    let first = folder.join(name);
    if !taken(&first) {
        return first;
    }
    let stem = name.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let extension = name.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2_u32..).map(|n| folder.join(format!("{stem} ({n}){extension}"))).find(|p| !taken(p)).unwrap_or(first)
}

/// The file's name as it is said: of a locked account, only that there is a file.
fn name_of(path: &Path, locked: bool) -> String {
    match path.file_name() {
        Some(name) if !locked => name.to_string_lossy().into_owned(),
        _ => "a file".to_owned(),
    }
}

/// The two lines that say how a download ended: what happened, and where the file is or why there is none.
fn ended_lines(path: &Path, bytes: Option<u64>, locked: bool) -> (String, String) {
    let name = name_of(path, locked);
    match bytes {
        Some(bytes) => (format!("Saved {name} ({bytes} bytes)."), format!("It is in {}.", path.parent().unwrap_or(path).display())),
        None => (format!("Did not save {name}."), "The download stopped before its end.".to_owned()),
    }
}

/// What the panel is told.
#[derive(Clone, Serialize)]
struct Told {
    text: String,
}

fn tell(app: &AppHandle, text: String) {
    if let Err(e) = app.emit_to("lumi", TOLD, Told { text }) {
        eprintln!("downloads: the panel could not be told: {e}");
    }
}

/// The number of the tab a page webview belongs to.
fn tab_of(view: &str) -> Option<u32> {
    view.strip_prefix("page-")?.parse().ok()
}

fn locked(app: &AppHandle, view: &str) -> bool {
    tab_of(view).is_some_and(|id| crate::tabs::closed_tab(app, id))
}

/// The address of the tab's own page, when it is an https one.
fn top(view: &Webview) -> Option<Url> {
    view.url().ok().filter(|url| url.scheme() == "https" && url.host_str().is_some())
}

/// The download hook of a page webview: every download is let through, its folder is the tab's, and its end is said.
pub(crate) fn handler(app: AppHandle) -> impl Fn(Webview, DownloadEvent<'_>) -> bool + Send + Sync + 'static {
    move |view, event| {
        match event {
            DownloadEvent::Requested { url, destination } => {
                let page = top(&view);
                let host = page.as_ref().and_then(Url::host_str);
                let path = book().start(view.label(), host, url, destination, crate::app_state::stamp_now());
                tell(&app, format!("Downloading {}. /tab downloads lists the files.", name_of(&path, locked(&app, view.label()))));
                watch(app.clone(), view.label().to_owned(), path.clone());
                *destination = path;
            }
            DownloadEvent::Finished { url, path, success } => ended(&app, view.label(), &url, path, success),
            _ => {}
        }
        true
    }
}

fn ended(app: &AppHandle, view: &str, url: &Url, path: Option<PathBuf>, success: bool) {
    // An end with no start on record is said too (Codex review, 2026-12-23): a download the engine took up again, for one.
    let mut run = book().end(view, url);
    let awaited = run.as_mut().and_then(|r| r.awaited.take());
    let started_at = run.as_ref().map_or_else(crate::app_state::stamp_now, |r| r.started_at.clone());
    let path = path.or_else(|| run.map(|r| r.path)).unwrap_or_default();
    // The engine's word that it ended is not enough: the file is looked at.
    let bytes = if success { std::fs::metadata(&path).ok().map(|m| m.len()) } else { None };
    if let Some(end) = awaited {
        // Nobody is there when the command stopped waiting: the file is said below all the same.
        let _ = end.send(bytes.is_some().then(|| path.clone()));
    }
    let (what, where_) = ended_lines(&path, bytes, locked(app, view));
    let text = format!("{what} {where_}");
    book().keep(view, &text);
    tell(app, text.clone());
    if let Some(id) = tab_of(view) {
        crate::toast::show(app, id, &ToastText { title: what, body: where_, attribution: None }, "download", None);
    }
    if let Some(application) = crate::tabs::app_for_page_label(app, view) {
        let app = app.clone();
        // Off the interface thread: the database can be busy with an import.
        tauri::async_runtime::spawn_blocking(move || {
            crate::app_state::note_ran(&app, &application, "download", &started_at, &text);
        });
    }
}

/// Whether the page of `view` may start several files by itself: its files were given a folder on the host it is on now, or a command
/// waits for one.
pub(crate) fn lets_several(view: &Webview) -> bool {
    let page = top(view);
    let host = page.as_ref().and_then(Url::host_str);
    let book = book();
    book.folder(view.label(), host).is_some() || book.awaited.iter().any(|a| a.view == view.label())
}

/// What a close would lose, or none when every download ended.
pub(crate) fn lost_by_a_close() -> Option<String> {
    book().unended()
}

/// Says once per tab that the engine holds a file, some seconds after the download to `path` began.
fn watch(app: AppHandle, view: String, path: PathBuf) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(QUIET * 2).await;
        if book().tell_held(&view, &path, QUIET) {
            tell(&app, format!("{}: {HELD} /tab downloads lists the files.", name_of(&path, locked(&app, &view))));
        }
    });
}

/// The next file of one tab, for a command that asked the page for it. When it is dropped nothing is waited for any more, and the
/// tab's files go where they went.
pub(crate) struct NextFile {
    view: String,
    end: Receiver<Option<PathBuf>>,
}

/// Sends the next file of `view` that is of the kind `extension` to `folder`, under the page's own name with `prefix` before it.
pub(crate) fn next_file(view: &Webview, folder: &Path, prefix: &str, extension: &'static str) -> NextFile {
    let (told, end) = channel();
    let view = view.label().to_owned();
    book().wait_for(&view, folder, prefix, extension, told);
    NextFile { view, end }
}

impl NextFile {
    /// The file, once it is whole on disk.
    pub(crate) fn wait(&self, most: Duration) -> Result<PathBuf, String> {
        match self.end.recv_timeout(most) {
            Ok(Some(path)) => Ok(path),
            Ok(None) => Err("the download stopped before its end".to_owned()),
            Err(_) => Err(format!("no file arrived in {} s", most.as_secs())),
        }
    }
}

impl Drop for NextFile {
    fn drop(&mut self) {
        book().awaited.retain(|a| a.view != self.view);
    }
}

/// Says that a page's further file was refused, and takes the refusal out of the profile, so that the next one is said too.
pub(crate) fn refused(app: &AppHandle, view: &Webview) {
    let Some(page) = top(view) else { return };
    let text = format!(
        "The page on {} tried to download one more file by itself and Casement did not let it. /tab downloads [@<app>] to <folder> lets it.",
        page.host_str().unwrap_or_default()
    );
    book().keep(view.label(), &text);
    tell(app, text);
    ask_again(view, &page);
}

/// Takes what the profile keeps about several downloads for the origin of `page` away, so that the engine asks each time and
/// `watchers.rs` answers: yes for a tab whose files were given a folder. Done for each new tab at its application's start address too: a
/// refusal an earlier build left there is silent for good (read in ChatGPT's profile on 2026-12-23: `automatic_downloads`,
/// `chatgpt.com`, block, saved 2026-12-10). Always the same state is written, never "allow", so two tabs of one profile cannot undo
/// each other (Codex review, 2026-12-23). Queued from another thread, so that it reaches the engine after a refusal being answered now;
/// nothing waits for it, and a failure is only printed.
#[cfg(windows)]
#[allow(unsafe_code)]
pub(crate) fn ask_again(view: &Webview, page: &Url) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2Profile4, ICoreWebView2_13, COREWEBVIEW2_PERMISSION_KIND_MULTIPLE_AUTOMATIC_DOWNLOADS,
        COREWEBVIEW2_PERMISSION_STATE_DEFAULT,
    };
    use webview2_com::SetPermissionStateCompletedHandler;
    use windows::core::{Interface, HSTRING};

    fn failed(why: &str) {
        eprintln!("downloads: what the profile keeps about several downloads stays: {why}");
    }
    let (view, origin) = (view.clone(), page.origin().ascii_serialization());
    tauri::async_runtime::spawn_blocking(move || {
        let queued = view.with_webview(move |platform| {
            let asked = (|| -> windows::core::Result<()> {
                // SAFETY: runs on the interface thread that owns the controller, which `with_webview` hands out live.
                let core = unsafe { platform.controller().CoreWebView2() }?;
                let v13 = core.cast::<ICoreWebView2_13>()?;
                // SAFETY: `v13` is a live interface; `Profile` takes no pointer argument and returns an owned reference.
                let profile = unsafe { v13.Profile() }?.cast::<ICoreWebView2Profile4>()?;
                let set = SetPermissionStateCompletedHandler::create(Box::new(|result| {
                    if let Err(e) = result {
                        failed(&e.message());
                    }
                    Ok(())
                }));
                // SAFETY: `profile` is live; the origin is an `HSTRING` that outlives the call, which copies it; WebView2 keeps its own
                // reference to `set`.
                unsafe {
                    profile.SetPermissionState(
                        COREWEBVIEW2_PERMISSION_KIND_MULTIPLE_AUTOMATIC_DOWNLOADS,
                        &HSTRING::from(origin.as_str()),
                        COREWEBVIEW2_PERMISSION_STATE_DEFAULT,
                        &set,
                    )
                }
            })();
            if let Err(e) = asked {
                failed(&e.message());
            }
        });
        if let Err(e) = queued {
            failed(&e.to_string());
        }
    });
}

#[cfg(not(windows))]
pub(crate) fn ask_again(_view: &Webview, _page: &Url) {}

#[tauri::command]
pub(crate) async fn tab_downloads(args: String, app: AppHandle) -> Result<String, String> {
    let (target, folder) = match parse(&args)? {
        Asked::List => return Ok(book().list(|view| locked(&app, view))),
        Asked::Folder { target, folder } => (target, folder),
    };
    if let Some(missing) = folder.as_ref().filter(|f| !f.is_dir()) {
        return Err(format!("{} is not a folder on this computer.", missing.display()));
    }
    let view = crate::tabs::page_for(&app, target).await?;
    let page = top(&view).ok_or("The page has no https address, so its files stay in the Downloads folder.")?;
    let host = page.host_str().unwrap_or_default().to_owned();
    book().choose(view.label(), &host, folder.clone());
    ask_again(&view, &page);
    Ok(match folder {
        Some(folder) => format!(
            "The files the page on {host} downloads in this tab go to {}, until /tab downloads to default or the tab closes. Nothing was downloaded yet.",
            folder.display()
        ),
        None => format!("The files the page on {host} downloads go to the Downloads folder again."),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    /// A folder of its own for one test, empty at the start.
    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("casement-downloads-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn a_line_lists_or_names_a_folder_and_maybe_an_application() {
        assert_eq!(parse("  ").unwrap(), Asked::List);
        let to = |target, folder: &str| Asked::Folder { target, folder: Some(PathBuf::from(folder)) };
        assert_eq!(parse(r"to B:\docs").unwrap(), to(None, r"B:\docs"));
        assert_eq!(parse(r#"@outlook to "B:\my docs""#).unwrap(), to(Some("outlook"), r"B:\my docs"));
        assert_eq!(parse("@outlook to default").unwrap(), Asked::Folder { target: Some("outlook"), folder: None });
        for wrong in ["to", "to ", r"B:\docs", "@outlook", r"@ to B:\docs", r#"to "B:\docs"#, r"tob B:\docs", r#"to """#] {
            assert_eq!(parse(wrong).unwrap_err(), USAGE, "{wrong}");
        }
        assert!(parse("to docs").unwrap_err().starts_with("The folder must be whole"));
    }

    #[test]
    fn a_whole_file_the_engine_did_not_end_is_said_once_and_a_close_is_told() {
        let docs = folder("held");
        let mut book = Book::new();
        assert_eq!(book.unended(), None);
        book.choose("page-1", "files.example", Some(docs.clone()));
        let at = url("blob:https://files.example/1");
        let path = book.start("page-1", Some("files.example"), at.clone(), Path::new("a.eml"), String::new());
        assert!(!book.tell_held("page-1", &path, Duration::ZERO), "no file on disk yet");
        std::fs::write(&path, b"mail").unwrap();
        assert!(!book.tell_held("page-1", &path, Duration::from_secs(3600)), "it may still grow");
        assert!(book.tell_held("page-1", &path, Duration::ZERO));
        assert!(!book.tell_held("page-1", &path, Duration::ZERO), "said once");
        assert!(book.unended().unwrap().contains("not ended: 1."));
        book.end("page-1", &at).unwrap();
        assert_eq!(book.unended(), None);
        std::fs::remove_dir_all(&docs).unwrap();
    }

    #[test]
    fn a_file_goes_to_the_folder_of_its_tab_on_the_host_it_was_chosen_for_and_to_no_other() {
        let docs = folder("host");
        let offered = Path::new(r"C:\Users\me\Downloads\term.pdf");
        let mut book = Book::new();
        book.choose("page-1", "files.example", Some(docs.clone()));
        let mut start =
            |view: &str, host: Option<&str>| book.start(view, host, url("https://files.example/a?token=x"), offered, String::new());
        assert_eq!(start("page-1", Some("files.example")), docs.join("term.pdf"));
        assert_eq!(start("page-1", Some("other.example")), offered);
        assert_eq!(start("page-1", None), offered);
        assert_eq!(start("page-2", Some("files.example")), offered);
        book.choose("page-1", "files.example", None);
        assert_eq!(book.start("page-1", Some("files.example"), url("https://files.example/a"), offered, String::new()), offered);
        std::fs::remove_dir_all(&docs).unwrap();
        book.choose("page-1", "files.example", Some(docs));
        assert_eq!(
            book.start("page-1", Some("files.example"), url("https://files.example/a"), offered, String::new()),
            offered,
            "a folder that is gone"
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_typed_with_forward_slashes_is_written_with_this_systems_separator() {
        // As text: two paths that differ only in their separator are equal as paths.
        assert_eq!(free(Path::new("C:/d/sub"), Path::new("a.eml"), |_| false).to_string_lossy(), r"C:\d\sub\a.eml");
        let first = |p: &Path| p.to_string_lossy() == r"C:\d\sub\a.eml";
        assert_eq!(free(Path::new("C:/d/sub"), Path::new("a.eml"), first).to_string_lossy(), r"C:\d\sub\a (2).eml");
        assert!(same(Path::new("C:/d/A.eml"), Path::new(r"c:\d\a.eml")));
        assert!(!same(Path::new(r"C:\d\a.eml"), Path::new(r"C:\d\b.eml")));
    }

    #[test]
    fn a_download_never_takes_the_name_of_a_file_or_of_a_running_download() {
        let docs = folder("names");
        std::fs::write(docs.join("plan.docx"), b"mine").unwrap();
        let mut book = Book::new();
        book.choose("page-1", "h", Some(docs.clone()));
        let mut start = |name: &str| book.start("page-1", Some("h"), url("https://h/a"), &Path::new(r"C:\d").join(name), String::new());
        assert_eq!(start("plan.docx"), docs.join("plan (2).docx"));
        assert_eq!(start("PLAN.docx"), docs.join("PLAN (3).docx"), "the second name is taken by the running one");
        assert_eq!(start("notes"), docs.join("notes"));
        assert_eq!(start("notes"), docs.join("notes (2)"));
        std::fs::remove_dir_all(&docs).unwrap();
    }

    #[test]
    fn a_file_a_command_waits_for_goes_to_its_folder_once_and_the_command_is_told() {
        let docs = folder("awaited");
        std::fs::write(docs.join("2026 Ata.eml"), b"mine").unwrap();
        let (told, end) = channel();
        let mut book = Book::new();
        book.wait_for("page-1", &docs, "2026 ", "eml", told);
        let mut start = |view: &str, name: &str| {
            let offered = Path::new(r"C:\d").join(name);
            let path = book.start(view, Some("h"), url("https://h/a"), &offered, String::new());
            (path, offered)
        };
        // Another tab, and a file of another kind, are not the one waited for.
        for (view, name) in [("page-2", "Ata.eml"), ("page-1", "Ata.pdf"), ("page-1", "Ata")] {
            let (path, offered) = start(view, name);
            assert_eq!(path, offered);
        }
        assert_eq!(start("page-1", "Ata.EML").0, docs.join("2026 Ata (2).EML"), "never over a file that is there");
        let (second, offered) = start("page-1", "Ata.eml");
        assert_eq!(second, offered, "one file is waited for, not all of them");
        let first = book.running.iter_mut().find_map(|r| r.awaited.take()).unwrap();
        first.send(None).unwrap();
        assert_eq!(end.recv().unwrap(), None);
        std::fs::remove_dir_all(&docs).unwrap();
    }

    #[test]
    fn one_address_asked_twice_ends_twice_and_an_unknown_one_ends_nothing() {
        let mut book = Book::new();
        for at in ["first", "second"] {
            book.start("page-1", None, url("https://h/a"), Path::new(r"C:\d\a.pdf"), at.to_owned());
        }
        assert!(book.end("page-2", &url("https://h/a")).is_none());
        assert_eq!(book.end("page-1", &url("https://h/a")).unwrap().started_at, "first");
        assert_eq!(book.end("page-1", &url("https://h/a")).unwrap().started_at, "second");
        assert!(book.end("page-1", &url("https://h/a")).is_none());
    }

    #[test]
    fn the_end_says_where_the_file_is_or_that_there_is_none_and_a_locked_account_s_file_has_no_name() {
        let path = Path::new(r"B:\docs\term.pdf");
        assert_eq!(ended_lines(path, Some(12), false), ("Saved term.pdf (12 bytes).".to_owned(), r"It is in B:\docs.".to_owned()));
        assert_eq!(ended_lines(path, None, false).0, "Did not save term.pdf.");
        assert_eq!(ended_lines(path, Some(12), true).0, "Saved a file (12 bytes).");
        let mut book = Book::new();
        assert_eq!(book.list(|_| false), "No page has downloaded a file since Casement started.");
        book.start("page-1", None, url("https://h/a?token=x"), path, String::new());
        book.keep("page-1", "Saved old.pdf (1 bytes). It is in B:\\docs.");
        let open = book.list(|_| false);
        assert!(open.contains("Downloading term.pdf.") && open.contains("old.pdf") && !open.contains("token"), "{open}");
        let closed = book.list(|_| true);
        assert!(!closed.contains("term.pdf") && !closed.contains("old.pdf"), "{closed}");
        for n in 0..KEPT + 5 {
            book.keep("page-1", &n.to_string());
        }
        assert_eq!(book.ended.len(), KEPT);
    }
}
