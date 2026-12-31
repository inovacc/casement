//! The tabs. A tab is at Home (the applications grid, drawn by the main webview), or it holds the Browser application (a bar and
//! a start page drawn by the main webview, then a page webview below the bar), or it holds a site application (Instagram and
//! the others: one page webview that fills the area under the tab strip, no bar).
//!
//! A tab's page webview is made the first time the tab needs one, with the label `page-<tab id>` and a data directory of its
//! own per profile (`<app data>/profiles/<profile>`), so each application keeps its own cookies and sign-in. The webview's
//! profile cannot change after it is made: another profile means closing it and making a new one.
//!
//! The state is behind one `Mutex`. The lock is never held across a call that reaches the window or a webview: those wait for
//! the main thread, and the page-load hook (which runs there) takes the same lock to record the address.

use crate::apps::{self, Kind, WEB_PROFILE};
use crate::{layout, Panes, BAR, TABS};
use serde::Serialize;
use std::cell::Cell;
use std::sync::Mutex;
use std::time::Instant;
use tauri::webview::{PageLoadEvent, WebviewBuilder};
use tauri::{AppHandle, Emitter, Manager, Url, Webview, WebviewUrl};

const UNAVAILABLE: &str = "The tabs are unavailable.";
/// The answer of every browser command when the active tab is not the Browser application.
pub(crate) const NOT_A_BROWSER: &str = "This tab is not a browser.";

/// What a tab holds, which decides what is drawn in it and where its page webview starts.
#[derive(Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum TabKind {
    #[default]
    Home,
    Browser,
    Site,
}

struct Tab {
    id: u32,
    /// The application's id (`apps.rs`); none at Home.
    app: Option<String>,
    /// The browser profile the page webview was made with: the application's own for its default account, the account's
    /// (`<family>--<id>`, `accounts.rs`) for an added one.
    profile: Option<String>,
    /// The id of the added account the tab is in; `None` for the application's default account, the session it always had.
    account: Option<String>,
    /// The added account's name, for the tab's title and the strip; `None` with `account`.
    account_name: Option<String>,
    /// The page webview. `None` until the tab first needs one (a Home tab never has one).
    view: Option<Webview>,
    url: String,
    title: String,
    /// A Browser tab only: its start page (search box and site grid) is shown, whether or not a page webview exists behind it.
    start: bool,
    /// When the tab was last the active one, as a count that grows with every change of the tabs; 0 for a tab that
    /// never was. The pack host reads the most recently active page of an application (`pack_host.rs`).
    seen: u64,
    /// The tab's account is locked behind the PIN and not unlocked now (`lock.rs`). Set from the lock's state by [`with`] before
    /// any code reads the tab, so it is never older than the call that reads it. A closed tab has no page ([`Tab::page`]), no area,
    /// no address and a title of only its application and account.
    closed: bool,
    /// What the page's title last said of unread and what the person was told of it (`unread.rs`). Kept while the account is locked, so
    /// the count is there when it is unlocked, but [`Tab::info`] and the total show nothing of it then.
    unread: crate::unread::SlotCount,
    /// The page showed a notification of its own this run: its count rises raise no toast of their own (`unread::shows_count_toast`).
    page_notifying: bool,
    /// A toast of this tab is in the notification centre; the person opening the tab clears it (`toast::clear`).
    toasted: bool,
    /// The job working in this tab and since when; a busy tab is never handed to another job ([`take_page`], BACKLOG B-136).
    busy: Option<(String, std::time::Instant)>,
    /// When its page was last looked at or worked in (`rest.rs`).
    used: Cell<Instant>,
    /// The page sleeps; the next use of it wakes it ([`Tab::page`]).
    asleep: Cell<bool>,
    /// Read when it fell asleep: nothing was typed in it and its address loads it again.
    comes_back: bool,
    /// Its page was closed for want of use; the next use makes it again at `url` ([`bring_back`]).
    away: bool,
    /// Opened by `/tab new`: `/tab close` may close it.
    by_line: bool,
}

impl Tab {
    fn new(id: u32) -> Self {
        Tab {
            id,
            app: None,
            profile: None,
            account: None,
            account_name: None,
            view: None,
            url: String::new(),
            title: "Home".into(),
            start: false,
            seen: 0,
            closed: false,
            unread: crate::unread::SlotCount::default(),
            page_notifying: false,
            toasted: false,
            busy: None,
            used: Cell::new(Instant::now()),
            asleep: Cell::new(false),
            comes_back: false,
            away: false,
            by_line: false,
        }
    }

    /// The count the tab shows: none while the account is locked (a locked tab tells nothing of its page).
    fn shown_unread(&self) -> u32 {
        if self.closed {
            0
        } else {
            self.unread.seen()
        }
    }

    /// Whether this tab's application reads its unread count from the page title (`apps::Unread::Title`).
    fn reads_title(&self) -> bool {
        self.app.as_deref().and_then(apps::find).is_some_and(|a| a.unread() == apps::Unread::Title)
    }

    fn kind(&self) -> TabKind {
        match self.app.as_deref().and_then(apps::find) {
            None => TabKind::Home,
            Some(a) if a.kind == Kind::Browser => TabKind::Browser,
            Some(_) => TabKind::Site,
        }
    }

    /// "Home"; the application's name for a site, then ` · ` and the account's name in an added account; for the browser
    /// "Browser", or the page's host once a page is open.
    fn retitle(&mut self) {
        self.title = match self.kind() {
            TabKind::Home => "Home".to_owned(),
            TabKind::Site => {
                self.app.as_deref().and_then(apps::find).map_or_else(String::new, |a| site_title(a.name, self.account_name.as_deref()))
            }
            TabKind::Browser => {
                let host = if self.view.is_some() || self.away {
                    Url::parse(&self.url).ok().and_then(|u| u.host_str().map(str::to_owned))
                } else {
                    None
                };
                host.unwrap_or_else(|| "Browser".to_owned())
            }
        };
    }

    /// The webview when it is on screen: none at Home, none while the browser's start page covers it, and none while the tab's
    /// account is locked (`lock.rs`): every lookup of a page (`page_of`, `pages_of`, `page_of_account`, `active_page`, `page_in`,
    /// `views`) goes through here, so a closed tab is refused by all of them. The webview itself keeps running behind it (the reference shell's
    /// Pin mode: the page goes on, only the person's view of it and every caller's access are shut).
    /// None, too, while its document holds a value the person typed through Casement (`page_value.rs`).
    fn page(&self) -> Option<Webview> {
        if crate::page_value::holds(self.id) {
            return None;
        }
        self.shown()
    }

    /// [`Self::page`] for the window, the person's own buttons and what reads nothing of it.
    /// Being handed out is a use: a sleeping page is woken.
    fn shown(&self) -> Option<Webview> {
        let page = self.peek()?;
        self.used.set(Instant::now());
        if self.asleep.replace(false) {
            crate::rest::wake(&page);
        }
        Some(page)
    }

    /// [`Self::page`] for a caller that only looks at what is open: no use of it, and it stays asleep.
    fn peek(&self) -> Option<Webview> {
        page_shown(self.kind(), self.start, self.closed).then(|| self.view.clone()).flatten()
    }

    /// Why no caller gets its page, when that is the lock or a value the person typed in it.
    fn refusal(&self) -> Option<String> {
        if self.closed {
            Some(locked_message(self.app.as_deref()))
        } else {
            crate::page_value::holds(self.id).then(|| crate::page_value::WITHHELD.to_owned())
        }
    }

    /// How the page is, for `/tab list`.
    fn rest(&self) -> &'static str {
        if self.away {
            "page closed"
        } else if self.asleep.get() {
            "asleep"
        } else {
            "awake"
        }
    }

    fn info(&self) -> TabInfo {
        let kind = self.kind();
        TabInfo {
            id: self.id,
            app: self.app.clone(),
            account: self.account.clone(),
            account_name: self.account_name.clone(),
            kind,
            // A locked tab tells nothing of its page: no address, and a title of only the application and the account.
            title: if self.closed { locked_title(self.app.as_deref(), self.account_name.as_deref()) } else { self.title.clone() },
            url: if self.closed { String::new() } else { self.url.clone() },
            home: kind == TabKind::Home,
            start: kind == TabKind::Browser && self.start,
            locked: self.closed,
            unread: self.shown_unread(),
            resting: self.away || self.asleep.get(),
        }
    }
}

/// Whether a tab's page webview has an area and answers lookups: not at the Browser's start page, and not while the account is
/// locked. It takes no tab, so it is tested with no webview.
fn page_shown(kind: TabKind, start: bool, closed: bool) -> bool {
    !closed && !(kind == TabKind::Browser && start)
}

/// A locked tab's title: `<Application> · <account>`, the default account being called [`crate::accounts::DEFAULT_NAME`] (a tab in
/// the default account holds no account name; a rename of the default account is not known here).
fn locked_title(application: Option<&str>, account_name: Option<&str>) -> String {
    match application.and_then(apps::find) {
        Some(def) => site_title(def.name, Some(account_name.unwrap_or(crate::accounts::DEFAULT_NAME))),
        None => "Locked".to_owned(),
    }
}

/// What a refusal says when the tab it was aimed at is locked.
fn locked_message(application: Option<&str>) -> String {
    let name = application.and_then(apps::find).map_or("This application", |def| def.name);
    format!("{name} is locked. Unlock it in its tab.")
}

struct Inner {
    tabs: Vec<Tab>,
    active: u32,
    next: u32,
    /// The count [`Tab::seen`] is stamped from.
    clock: u64,
}

impl Inner {
    /// Sets every tab's `closed` from the lock's state at this moment, and tells the lock which account the person is on, so its
    /// grace after leaving one starts and ends (`lock::LockState::closed_flags`). The tab's profile names its account.
    fn apply_lock(&mut self, lock: &crate::lock::LockState) {
        let selected = self.active().and_then(|t| t.profile.clone());
        let flags = {
            let profiles: Vec<Option<&str>> = self.tabs.iter().map(|t| t.profile.as_deref()).collect();
            lock.closed_flags(selected.as_deref(), &profiles)
        };
        for (tab, closed) in self.tabs.iter_mut().zip(flags) {
            tab.closed = closed;
        }
    }

    /// The active tab is stamped as the one seen last, and what it shows is no longer news (the reference shell's `set_shown`, `notify.rs:605`). The
    /// answer is the tab whose toasts are now to leave the notification centre, when it had any.
    fn stamp(&mut self) -> Option<u32> {
        self.clock += 1;
        let now = self.clock;
        let tab = self.active_mut()?;
        tab.seen = now;
        tab.unread.attend();
        std::mem::take(&mut tab.toasted).then_some(tab.id)
    }

    /// The unread total over every tab that shows a count: a locked tab adds nothing (`Tab::shown_unread`).
    fn unread_total(&self) -> u32 {
        crate::unread::total(self.tabs.iter().map(Tab::shown_unread))
    }

    /// The tabs that hold one of `applications` in its default account: the active one first, then the most recently active. A
    /// tab in an added account is not the application's page for a caller that means "the application" (`accounts.rs`).
    fn recent(&self, applications: &[&str]) -> Vec<&Tab> {
        self.ordered(applications, false)
    }

    /// As [`Self::recent`], whatever account the tabs are in.
    fn recent_any(&self, applications: &[&str]) -> Vec<&Tab> {
        self.ordered(applications, true)
    }

    fn ordered(&self, applications: &[&str], any_account: bool) -> Vec<&Tab> {
        let tabs = self.tabs.iter().map(|t| (t.id, t.seen, t.app.as_deref(), t.account.as_deref()));
        let order = recent_order(self.active, tabs, applications, any_account);
        order.into_iter().filter_map(|id| self.tabs.iter().find(|t| t.id == id)).collect()
    }

    fn fresh(&mut self) -> u32 {
        self.next += 1;
        self.next
    }

    fn active(&self) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.id == self.active)
    }

    fn active_mut(&mut self) -> Option<&mut Tab> {
        let id = self.active;
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    fn snapshot(&self) -> TabsView {
        TabsView { tabs: self.tabs.iter().map(Tab::info).collect(), active: self.active }
    }
}

/// The text of a site tab: the application's name, then ` · ` and the account's name when the tab is in an added account.
fn site_title(application: &str, account_name: Option<&str>) -> String {
    match account_name {
        Some(name) => format!("{application} · {name}"),
        None => application.to_owned(),
    }
}

/// Whether a tab (its application and its added account, none for the default) is a page `applications` and `account` mean:
/// the account is compared as it is, so `None` asks for the default account only.
fn holds(tab_app: Option<&str>, tab_account: Option<&str>, applications: &[&str], account: Option<&str>) -> bool {
    tab_app.is_some_and(|a| applications.contains(&a)) && tab_account == account
}

/// The ids of the tabs (`(id, last seen, application, added account)`) that hold one of `applications`: the active one first,
/// then the most recently active. A tab in an added account counts only with `any_account`. It takes no tab, so it is tested
/// with no webview.
fn recent_order<'a>(
    active: u32,
    tabs: impl Iterator<Item = (u32, u64, Option<&'a str>, Option<&'a str>)>,
    applications: &[&str],
    any_account: bool,
) -> Vec<u32> {
    let mut found: Vec<(u32, u64)> = tabs
        .filter(|(_, _, app, account)| app.is_some_and(|a| applications.contains(&a)) && (any_account || account.is_none()))
        .map(|(id, seen, _, _)| (id, seen))
        .collect();
    found.sort_by_key(|(id, seen)| std::cmp::Reverse((*id == active, *seen)));
    found.into_iter().map(|(id, _)| id).collect()
}

/// The managed state: one tab at Home to begin with.
pub(crate) struct Tabs(Mutex<Inner>);

impl Tabs {
    pub(crate) fn new() -> Self {
        Tabs(Mutex::new(Inner { tabs: vec![Tab::new(1)], active: 1, next: 1, clock: 0 }))
    }
}

/// One tab as the strip and the main webview draw it. `start` is true for a Browser tab whose start page is shown.
#[derive(Clone, Serialize)]
pub(crate) struct TabInfo {
    id: u32,
    app: Option<String>,
    /// The added account's id; none in the application's default account.
    account: Option<String>,
    /// The added account's name; none with `account`.
    account_name: Option<String>,
    kind: TabKind,
    title: String,
    url: String,
    home: bool,
    start: bool,
    /// The tab's account is locked behind the PIN: the main window draws the lock panel in the page area (`src/lock-screen.ts`).
    locked: bool,
    /// How many unread the page's title says (`unread.rs`); 0 when there is none, the application has no rule, or the tab is locked.
    unread: u32,
    /// Its page sleeps or was closed for want of use (`rest.rs`); the strip draws it dimmed.
    resting: bool,
}

#[derive(Clone, Serialize)]
pub(crate) struct TabsView {
    tabs: Vec<TabInfo>,
    active: u32,
}

/// What `layout` needs: the active tab's kind, the webview that gets an area (if any) and every other webview, which gets none.
#[derive(Default)]
pub(crate) struct Views {
    pub kind: TabKind,
    pub shown: Option<Webview>,
    pub hidden: Vec<Webview>,
}

fn with<R>(app: &AppHandle, f: impl FnOnce(&mut Inner) -> R) -> Result<R, String> {
    let state = app.state::<Tabs>();
    let mut inner = state.0.lock().map_err(|_| UNAVAILABLE.to_owned())?;
    // Lock order: the tabs, then the lock's own state, which is held for the length of this call only and never calls back here.
    if let Some(lock) = app.try_state::<crate::lock::LockState>() {
        inner.apply_lock(&lock);
    }
    Ok(f(&mut inner))
}

/// The active tab's page webview; none at Home, in a Browser tab showing its start page, in a tab with no page yet, or in a tab
/// whose account is locked.
pub(crate) fn active_page(app: &AppHandle) -> Option<Webview> {
    with(app, |i| i.active().and_then(Tab::page)).ok().flatten()
}

/// Whether the active tab's account is locked and not unlocked now (Lumi's context says only that, `engine.rs`).
pub(crate) fn active_locked(app: &AppHandle) -> bool {
    with(app, |i| i.active().is_some_and(|t| t.closed)).unwrap_or(false)
}

/// Whether tab `id` is closed by the lock. A tab that is gone is not.
pub(crate) fn closed_tab(app: &AppHandle, id: u32) -> bool {
    with(app, |i| i.tabs.iter().find(|t| t.id == id).is_some_and(|t| t.closed)).unwrap_or(false)
}

/// The refusal for a caller aimed at the active tab, when that tab is locked or holds a value the person typed; `None` otherwise.
pub(crate) fn active_locked_message(app: &AppHandle) -> Option<String> {
    with(app, |i| i.active().and_then(Tab::refusal)).ok().flatten()
}

/// The refusal for a caller aimed at `application` in `account` (an added account's id, none for the default), when the tab that
/// holds it is locked; `None` when no such tab is.
fn locked_tab_message(app: &AppHandle, application: &str, account: Option<&str>) -> Option<String> {
    let account = account.filter(|a| *a != crate::accounts::DEFAULT_ID);
    with(app, |i| i.tabs.iter().filter(|t| holds(t.app.as_deref(), t.account.as_deref(), &[application], account)).find_map(Tab::refusal))
        .ok()
        .flatten()
}

/// The tabs and the layout are drawn again, after the lock's state changed (`lock.rs`).
pub(crate) fn lock_changed(app: &AppHandle) -> Result<(), String> {
    changed(app)
}

/// The application of the active tab; none at Home.
pub(crate) fn active_app(app: &AppHandle) -> Option<String> {
    with(app, |i| i.active().and_then(|t| t.app.clone())).ok().flatten()
}

/// The registered site app carried by a page webview label, if it is one of this shell's tabs.
pub(crate) fn app_for_page_label(app: &AppHandle, label: &str) -> Option<String> {
    let id = label.strip_prefix("page-")?.parse::<u32>().ok()?;
    with(app, |i| i.tabs.iter().find(|tab| tab.id == id).and_then(|tab| tab.app.clone())).ok().flatten()
}

/// The page webview of a tab that holds one of `applications`: the active tab's when it holds one of them, else the
/// first such tab's that has a page. None when no such tab shows a page. Asked by the page host (`page_host.rs`) for
/// a runtime, which never names a tab. Only a tab in the application's default account counts: a caller that means "the
/// application's page" is never handed another account's ([`page_of_account`] asks for one on purpose).
pub(crate) fn page_of(app: &AppHandle, applications: &[&str]) -> Option<Webview> {
    page_of_in(app, applications, None)
}

/// [`page_of`] for one application's added account `account` (its id), or its default account when `account` is none or
/// `default`.
pub(crate) fn page_of_account(app: &AppHandle, application: &str, account: Option<&str>) -> Option<Webview> {
    page_of_in(app, &[application], account.filter(|a| *a != crate::accounts::DEFAULT_ID))
}

fn page_of_in(app: &AppHandle, applications: &[&str], account: Option<&str>) -> Option<Webview> {
    let away = with(app, |i| {
        let held = |t: &&Tab| holds(t.app.as_deref(), t.account.as_deref(), applications, account);
        let has = i.tabs.iter().filter(held).any(|t| t.peek().is_some());
        i.tabs.iter().filter(held).filter(|t| !has && t.away).max_by_key(|t| t.seen).map(|t| t.id)
    });
    if let Ok(Some(id)) = away {
        bring_back_for_work(app, id);
    }
    with(app, |i| {
        let held = |t: &&Tab| holds(t.app.as_deref(), t.account.as_deref(), applications, account);
        i.active().filter(held).and_then(Tab::page).or_else(|| i.tabs.iter().filter(held).find_map(Tab::page))
    })
    .ok()
    .flatten()
}

/// A job's hold on one tab (operator, 2026-12-11: "esta pestaña tiene trabajo que hacer, pero puedes abrir otra, para no
/// sobreescribir la misma pestaña siempre"). While it lives the tab is busy and [`take_page`] hands it to no other job; dropping it,
/// on success or failure alike, frees the tab.
pub(crate) struct Lease {
    app: AppHandle,
    tab: u32,
}

impl Drop for Lease {
    fn drop(&mut self) {
        let _ = with(&self.app, |i| {
            if let Some(tab) = i.tabs.iter_mut().find(|t| t.id == self.tab) {
                tab.busy = None;
            }
        });
    }
}

/// Which tab of `candidates` a job may take: a free one that is not the selected tab, the most recently seen first. The selected
/// tab is the one a person is reading and is never taken (BUGS `B-job-takes-the-tab-a-person-reads`: a refine left the
/// person's chat for a new one). None when there is none, so a new tab is opened behind the selected one. `(id, busy, active, seen)` per tab that holds the application and shows a page.
fn free_tab(candidates: &[(u32, bool, bool, u64)]) -> Option<u32> {
    candidates.iter().filter(|(_, busy, active, _)| !busy && !active).max_by_key(|(_, _, _, seen)| *seen).map(|(id, ..)| *id)
}

/// The page of a tab of `application` (its default account) for `job`, held by the returned [`Lease`]: a free tab when there is one,
/// else a new tab opened behind the selected one at `start` (the application's start page when none). The third value is true when
/// the tab was opened for this job.
pub(crate) fn take_page(app: &AppHandle, application: &str, job: &str, start: Option<Url>) -> Result<(Webview, Lease, bool), String> {
    let taken = with(app, |i| {
        let active = i.active;
        let candidates: Vec<(u32, bool, bool, u64)> = i
            .tabs
            .iter()
            .filter(|t| {
                holds(t.app.as_deref(), t.account.as_deref(), &[application], None) && (t.peek().is_some() || (t.away && !t.closed))
            })
            .map(|t| (t.id, t.busy.is_some(), t.id == active, t.seen))
            .collect();
        let id = free_tab(&candidates)?;
        let tab = i.tabs.iter_mut().find(|t| t.id == id)?;
        tab.busy = Some((job.to_owned(), std::time::Instant::now()));
        Some(id)
    })?;
    if let Some(tab) = taken {
        let lease = Lease { app: app.clone(), tab };
        bring_back_for_work(app, tab);
        return page_in(app, tab).map(|page| (page, lease, false)).ok_or_else(|| NO_PAGE.to_owned());
    }
    let url = match start {
        Some(url) => url,
        None => {
            let def = apps::find(application).ok_or_else(|| format!("Unknown application: {application}"))?;
            let start = def.start.ok_or_else(|| format!("{} has no start page", def.name))?;
            Url::parse(start).map_err(|e| e.to_string())?
        }
    };
    let (tab, page) = open_background_for(app, application, url, Some(job))?;
    Ok((page, Lease { app: app.clone(), tab }, true))
}

/// One line per busy tab: its id, its application, the job in it and for how long, for `/agent status`.
pub(crate) fn busy_lines(app: &AppHandle) -> Vec<String> {
    // `/agent status` can arrive while Casement starts, before the tabs are managed: no tab is busy yet (asking `with` then
    // would abort the start, B-start-aborts-before-the-tabs-exist).
    if app.try_state::<Tabs>().is_none() {
        return Vec::new();
    }
    with(app, |i| {
        i.tabs
            .iter()
            .filter_map(|t| {
                let (job, since) = t.busy.as_ref()?;
                Some(format!("tab {} ({}): busy with {job} for {} s", t.id, t.app.as_deref().unwrap_or("home"), since.elapsed().as_secs()))
            })
            .collect()
    })
    .unwrap_or_default()
}

/// The page webviews of the tabs that hold one of `applications` in their default account, each with its tab's id and its
/// application: the active tab first, then the most recently active. Asked by the pack host, which picks the first whose live
/// address its pack reads.
pub(crate) fn pages_of(app: &AppHandle, applications: &[&'static str]) -> Vec<(u32, &'static str, Webview)> {
    let away = with(app, |i| {
        let tabs = i.recent(applications);
        let has = tabs.iter().any(|t| t.peek().is_some());
        tabs.iter().find(|t| !has && t.away).map(|t| t.id)
    });
    if let Ok(Some(id)) = away {
        bring_back_for_work(app, id);
    }
    with(app, |i| {
        i.recent(applications)
            .into_iter()
            .filter_map(|t| {
                let application = applications.iter().copied().find(|a| Some(*a) == t.app.as_deref())?;
                Some((t.id, application, t.page()?))
            })
            .collect()
    })
    .unwrap_or_default()
}

/// The active tab's id.
pub(crate) fn active_id(app: &AppHandle) -> Option<u32> {
    with(app, |i| i.active().map(|t| t.id)).ok().flatten()
}

/// Every tab's page webview with its tab's id (the page log taps the ones open when it is turned on). A locked tab's is not among
/// them: nothing may read its page.
pub(crate) fn all_pages(app: &AppHandle) -> Vec<(u32, Webview)> {
    with(app, |i| i.tabs.iter().filter(|t| !t.closed).filter_map(|t| Some((t.id, t.view.clone()?))).collect()).unwrap_or_default()
}

/// The page webview of the tab `id`, when it has one on screen.
pub(crate) fn page_in(app: &AppHandle, id: u32) -> Option<Webview> {
    with(app, |i| i.tabs.iter().find(|t| t.id == id).and_then(Tab::page)).ok().flatten()
}

/// [`page_in`] for what reads nothing of it: also a page that holds a value the person typed.
pub(crate) fn shown_in(app: &AppHandle, id: u32) -> Option<Webview> {
    with(app, |i| i.tabs.iter().find(|t| t.id == id).and_then(Tab::shown)).ok().flatten()
}

/// Whether an address is the browser's own new tab page, which WebView2 does not have: `chrome://newtab`,
/// `chrome://new-tab-page` and what the engine turns them into, `chrome-search://local-ntp`.
fn native_new_tab(url: &Url) -> bool {
    match (url.scheme(), url.host_str()) {
        ("chrome", Some(host)) => host == "newtab" || host == "new-tab-page",
        ("chrome-search", Some(host)) => host == "local-ntp",
        _ => false,
    }
}

/// Whether a page-load event ends a tab's pending script run: the start of a navigation does, its end does not
/// (docs/designs/packs-and-page-scripts.md, R-15).
fn leaves(event: PageLoadEvent) -> bool {
    matches!(event, PageLoadEvent::Started)
}

/// The tab's page left (a navigation started, or the tab closed): the pack host ends its pending run.
fn left(app: &AppHandle, id: u32) {
    crate::page_value::left(app, id);
    if let Some(packs) = app.try_state::<std::sync::Arc<crate::pack_host::PackHost>>() {
        packs.left(id);
    }
}

pub(crate) fn active_kind(app: &AppHandle) -> TabKind {
    with(app, |i| i.active().map(Tab::kind)).ok().flatten().unwrap_or_default()
}

/// The page of the active tab for a browser command: an error unless the tab is the Browser application, `None` when it has no page on screen.
pub(crate) fn browser_page(app: &AppHandle) -> Result<Option<Webview>, String> {
    if active_kind(app) != TabKind::Browser {
        return Err(NOT_A_BROWSER.to_owned());
    }
    with(app, |i| i.active().and_then(Tab::shown))
}

pub(crate) fn views(app: &AppHandle) -> Views {
    with(app, |i| {
        let mut v = Views::default();
        for t in &i.tabs {
            let on_screen = if t.id == i.active {
                v.kind = t.kind();
                v.shown = t.shown();
                v.shown.is_some()
            } else {
                false
            };
            if !on_screen {
                if let Some(w) = &t.view {
                    v.hidden.push(w.clone());
                }
            }
        }
        v
    })
    .unwrap_or_default()
}

/// Tells the main webview the tabs changed (the same payload as `tabs_list`).
pub(crate) fn emit(app: &AppHandle) {
    if let Ok((view, total)) = with(app, |i| (i.snapshot(), i.unread_total())) {
        let _ = app.emit_to("main", "tabs-changed", view);
        // The total follows every change of the tabs: a count, a closed tab, a lock (`shell::show_unread`).
        crate::shell::show_unread(app, total);
    }
}

/// What a count the title reported asks for, with what the toast needs of the tab (`unread.rs`).
pub(crate) struct Unrest {
    pub step: crate::unread::Step,
    pub app_name: &'static str,
    pub account_name: Option<String>,
    pub locked: bool,
    /// The page announces by itself: a count rise raises no toast.
    pub page_notifying: bool,
}

/// Tab `id`'s page now shows `count` unread. `None` when the tab is gone or its application reads no count from the title. `front` is
/// whether the main window is in front, so the person may be looking at the tab (`unread::attended`).
pub(crate) fn unread_seen(app: &AppHandle, id: u32, count: u32, front: bool, now: std::time::Instant) -> Option<Unrest> {
    advance(app, id, front, |tab, silent| tab.unread.observe(count, silent, now))
}

/// The wait a [`crate::unread::Step::Later`] asked for is over for tab `id`.
pub(crate) fn unread_flushed(app: &AppHandle, id: u32, front: bool, now: std::time::Instant) -> Option<Unrest> {
    advance(app, id, front, |tab, silent| tab.unread.flush(silent, now))
}

fn advance(app: &AppHandle, id: u32, front: bool, step: impl FnOnce(&mut Tab, bool) -> crate::unread::Step) -> Option<Unrest> {
    with(app, |i| {
        let active = i.active;
        let tab = i.tabs.iter_mut().find(|t| t.id == id)?;
        if !tab.reads_title() {
            return None;
        }
        let def = tab.app.as_deref().and_then(apps::find)?;
        let silent = crate::unread::attended(active, id, front);
        let step = step(tab, silent);
        if matches!(step, crate::unread::Step::Notify { .. }) && !tab.page_notifying {
            tab.toasted = true;
        }
        Some(Unrest {
            step,
            app_name: def.name,
            account_name: tab.account_name.clone(),
            locked: tab.closed,
            page_notifying: tab.page_notifying,
        })
    })
    .ok()
    .flatten()
}

/// What a notification a page showed needs of its tab.
pub(crate) struct PageNote {
    pub app_name: &'static str,
    pub account_name: Option<String>,
    pub locked: bool,
    /// The person is looking at the tab: no toast.
    pub attended: bool,
}

/// Tab `id`'s page showed a notification of its own: from now on its count rises raise no toast (the reference shell `notify.rs:485`, `page_notifying`).
/// `None` when the tab is gone or is not a site. When the toast will be shown the tab is marked so opening it clears it.
pub(crate) fn page_noted(app: &AppHandle, id: u32, front: bool) -> Option<PageNote> {
    with(app, |i| {
        let active = i.active;
        let tab = i.tabs.iter_mut().find(|t| t.id == id)?;
        let def = tab.app.as_deref().and_then(apps::find).filter(|a| a.kind == Kind::Site)?;
        tab.page_notifying = true;
        let attended = crate::unread::attended(active, id, front);
        if crate::unread::shows_page_notification(attended) {
            tab.toasted = true;
        }
        Some(PageNote { app_name: def.name, account_name: tab.account_name.clone(), locked: tab.closed, attended })
    })
    .ok()
    .flatten()
}

/// A click on a toast of tab `id`: the tab is selected, the window shown, and the page told its notification was clicked (it opens the
/// conversation, as a browser's click on its notification would). Runs on the thread Windows calls the toast's handler on.
pub(crate) fn open_from_toast(app: &AppHandle, id: u32, clicked: Option<u64>) {
    if let Err(e) = select(app, id) {
        eprintln!("toast: tab {id} was not selected: {e}");
    }
    crate::shell::open_window(app);
    #[cfg(windows)]
    if let Some(key) = clicked {
        // The notification object belongs to the UI thread (`page_notify::report_clicked`).
        let _ = app.run_on_main_thread(move || crate::page_notify::report_clicked(key));
    }
    #[cfg(not(windows))]
    let _ = clicked;
}

/// After every change: the webviews are laid out again and the main webview is told. (`with`, which every step of it goes through,
/// has brought the tabs' lock state up to date first.)
fn changed(app: &AppHandle) -> Result<(), String> {
    if let Ok(Some(seen)) = with(app, Inner::stamp) {
        crate::toast::clear(app, seen);
    }
    // The tab now shown may be one whose page was closed for want of use.
    if let Some(id) = active_id(app) {
        if let Err(e) = bring_back(app, id) {
            eprintln!("rest: the page of tab {id} could not be opened again: {e}");
        }
    }
    let laid = layout(&app.state::<Panes>()).map_err(|e| e.to_string());
    emit(app);
    laid
}

/// The one builder of every page webview: the permission watchers, the browser layer for what no watcher refused, the
/// page-load hook, and the profile's own data directory.
fn page_builder(app: &AppHandle, id: u32, profile: &str, url: Url) -> Result<WebviewBuilder<tauri::Wry>, String> {
    let dir = apps::profiles_root(app)?.join(profile);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let reporter = app.clone();
    // The page handles its own drag and drop (a file dropped on an upload area, an element moved): on Windows Tauri takes
    // WebView2's handler unless it is turned off (`tauri-2.12.7/src/webview/mod.rs:1050`).
    let builder = WebviewBuilder::new(format!("page-{id}"), WebviewUrl::External(url))
        .additional_browser_args(crate::engine_args::ENGINE_ARGS)
        .disable_drag_drop_handler();
    #[cfg(windows)]
    let builder = if profile == "jira" {
        if let Some(extension_root) = crate::jira_rovo::enabled_extension_root(app)? {
            builder.browser_extensions_enabled(true).extensions_path(extension_root)
        } else {
            builder
        }
    } else {
        builder
    };
    // The browser the application presents (`apps::Browser`, the reference shell's manifest `browser`) and its desktop tokens: set on the builder,
    // so the first request already carries them, whenever the engine's own agent is known (`remember_engine_agent`); `create_view`
    // sets it right after creation when it is not yet. Every account of the family gets the same (`apps::app_of_profile`).
    let builder = match apps::app_of_profile(profile).and_then(|a| apps::user_agent_for(a, engine_agent())) {
        Some(agent) => builder.user_agent(&agent),
        None => builder,
    };
    // An added account (`<family>--<id>`) runs the page scripts of its family's application, as its default account does.
    let scripts_app = apps::APPS.iter().find(|a| a.profile == crate::accounts::family_of(profile)).map(|a| a.id);
    // The unread count, read the way the reference shell's manifest says (`apps::Unread::Title`): each time the engine reports a new title, as the reference shell
    // does (`host.rs:1925`), never by asking the page. The title goes no further than `unread::count_from_title`. An application of
    // the family with no such rule has no hook; each tab's own application is checked again where the count lands (`advance`).
    let family = crate::accounts::family_of(profile);
    let reads_title = apps::APPS.iter().any(|a| a.profile == family && a.unread() == apps::Unread::Title);
    let builder = if reads_title {
        let titled = app.clone();
        builder.on_document_title_changed(move |_view, title| crate::unread::title_changed(&titled, id, &title))
    } else {
        builder
    };
    // What a diagnostic run leaves out of its pages, to find which of Casement's own parts a page reacts to: the names in the
    // environment variable `CASEMENT_PAGE_WITHOUT`, among `watchers`, `cookies`, `adjust`, `loaded`. Unset: nothing is left out.
    let without = |name: &str| std::env::var("CASEMENT_PAGE_WITHOUT").is_ok_and(|v| v.split(',').any(|n| n.trim() == name));
    let empty = || String::from("void 0;");
    let after_load = !without("loaded");
    Ok(builder
        .data_directory(dir)
        // The permission watchers run in every frame of the page, before the page's own scripts (spec/26 section 27.4).
        .initialization_script_for_all_frames(if without("watchers") { empty() } else { crate::watchers::script() })
        // It is part of what keeps a typed password out of the kept calls, so no diagnostic run leaves it out.
        .initialization_script_for_all_frames(crate::adjust::secret_fields())
        // A cookie banner is accepted at once, in every frame (a consent manager may draw it in a frame of its own).
        .initialization_script_for_all_frames(if without("cookies") { empty() } else { crate::adjust::cookies() })
        // The site's page adjustments (LinkedIn's payment banner hidden), top frame only (`adjust.rs`).
        .initialization_script(if without("adjust") { empty() } else { crate::adjust::script() })
        // A request no watcher refused reaches the browser layer: recorded as `uncaught` and refused (27.4).
        .on_permission_request(crate::watchers::browser_layer(app.clone()))
        // What the page downloads: into the folder chosen for this tab, and its end is said (`downloads.rs`).
        .on_download(crate::downloads::handler(app.clone()))
        // The browser's own new tab page does not exist in WebView2: a page that moves its tab there ends on an error page
        // (2026-12-09, recorded with `/diagnose act @jira 12 /jira rovo open newtab`: Rovo's new_tab_page.html asked for
        // chrome-search://local-ntp/local-ntp.html and got net::ERR_INVALID_URL). That navigation is refused and the page stays.
        .on_navigation(move |url: &Url| {
            let refused = native_new_tab(url);
            if refused {
                eprintln!("tabs: page {id} asked for the browser's own new tab page ({}); refused, the page stays", url.scheme());
            }
            !refused
        })
        // A link with `target="_blank"` or a `window.open` asks for a new window, which a tab never had: the request was
        // dropped and the click did nothing (2026-12-04, operator: "le doy clic y no responde"; Gmail's signed-out page has
        // two "Sign in" links to accounts.google.com/AccountChooser/signinchooser with target _blank, read in the live tab).
        // An address of the tab's own application opens in the tab itself (proven there the same day: setting
        // `location.href` to that link reached accounts.google.com/v3/signin/identifier); any other opens in a Browser tab.
        .on_new_window({
            let opener = app.clone();
            let pace = Mutex::new(Pace::default());
            move |url: Url, features| {
                eprintln!("tabs: page {id} asked for a new window on {}", url.host_str().unwrap_or("no host"));
                // A sign-in popup is a real window of the tab: the page that opened it waits for its answer and closes it
                // (2026-12-10, Reddit's Google button, built with `ux_mode=popup`: moved into the tab, the sign-in had no
                // window to answer to; `docs/BUGS.md` B-google-sign-in-popup-is-moved-into-the-tab). Only a window the page
                // gave a size to (a popup, not a `target="_blank"` link) on one of the application's sign-in hosts; the
                // window is built here, not left to the engine, so that it carries guards of its own (`sign_in_window`).
                if sign_in_popup(scripts_app, &url, features.size().is_some()) {
                    // One sign-in window per tab at a time, and paced like a new tab: a script cannot pile them up.
                    let mine = format!("signin-{id}-");
                    if opener.webview_windows().keys().any(|label| label.starts_with(&mine)) {
                        eprintln!("tabs: page {id}: its sign-in window is already open; a second one refused");
                        return tauri::webview::NewWindowResponse::Deny;
                    }
                    if !pace.lock().unwrap_or_else(|e| e.into_inner()).admit(std::time::Instant::now()) {
                        eprintln!("tabs: page {id}: a sign-in window asked for too soon or too often, refused");
                        return tauri::webview::NewWindowResponse::Deny;
                    }
                    return match sign_in_window(&opener, id, features) {
                        Ok(window) => {
                            eprintln!("tabs: page {id}: a sign-in popup, opened as a window");
                            tauri::webview::NewWindowResponse::Create { window }
                        }
                        Err(e) => {
                            eprintln!("tabs: page {id}: the sign-in window could not be made ({e}); refused");
                            tauri::webview::NewWindowResponse::Deny
                        }
                    };
                }
                // Any other popup stays refused, as the page watcher refused it before the host took this answer
                // (`src/watchers-boot.ts`); a request with no size is a link to a new tab and is routed below.
                if features.size().is_some() {
                    eprintln!("tabs: page {id}: a popup that is not a sign-in, refused");
                    return tauri::webview::NewWindowResponse::Deny;
                }
                // A script can ask for a new tab without a person's act, and the page watcher no longer refuses it: one
                // request is routed, another inside `NEW_TAB_GAP` of it is dropped, and so is one past `NEW_TAB_MOST` in
                // `NEW_TAB_SPAN` (`Pace`).
                if !pace.lock().unwrap_or_else(|e| e.into_inner()).admit(std::time::Instant::now()) {
                    eprintln!("tabs: page {id}: a new tab asked for too soon or too often, dropped");
                    return tauri::webview::NewWindowResponse::Deny;
                }
                let opener = opener.clone();
                std::thread::spawn(move || new_window(&opener, id, url));
                tauri::webview::NewWindowResponse::Deny
            }
        })
        .on_page_load(move |view, payload| {
            // Before anything else: a script's value that arrives from now on may belong to another document.
            if leaves(payload.event()) {
                left(&reporter, id);
            }
            page_url(&reporter, id, payload.url());
            // A locked account's page goes on loading behind its lock, and Casement does nothing with it: no cookie decision, no
            // vault fill, no job reading, no icon, no application script, no measure (`lock.rs`). What the load would have done is
            // not made up when the tab is unlocked; a reload of the page runs it.
            if closed_tab(&reporter, id) {
                return;
            }
            // A page that finished loading: its cookie banner is decided (`consent.rs`).
            if after_load && payload.event() == PageLoadEvent::Finished {
                crate::consent::loaded(&reporter, &view, payload.url());
                // A page on an entry's site or application: the vault signs in by itself (`vault/fill.rs`, H-197).
                crate::vault::fill::loaded(&reporter, id, view.label(), payload.url());
                // A page of a job board: read and scored by itself (`job_sources.rs`).
                crate::job_sources::loaded(&reporter, id, view.label(), payload.url());
                // Its icon, for Home and the tab strip (`icons.rs`).
                crate::icons::loaded(&reporter, id, view.label(), payload.url());
                // The application's own page scripts, read from its folder at this load (`app_store.rs`): a script changed on disk
                // runs at the next load, with no restart. Each acts only on its own host.
                if let (Some(app_id), Ok(root)) = (scripts_app, crate::app_store::root(&reporter)) {
                    for script in crate::app_store::scripts_for(&root, app_id) {
                        if let Err(e) = view.eval(script.as_str()) {
                            eprintln!("apps: a page script of {app_id} was not run: {e}");
                        }
                    }
                }
            }
            crate::measure::page_loaded(&reporter, payload.event(), payload.url());
        }))
}

/// Makes a tab's page webview, `top` logical pixels below the window's top, at the area the page has now.
fn create_view(app: &AppHandle, id: u32, profile: &str, url: Url, top: f64) -> Result<Webview, String> {
    let panes = app.state::<Panes>();
    let (at, size) = crate::page_area(&panes, top).map_err(|e| e.to_string())?;
    // A page of a locked account is made with no area, so it is never on screen before the next layout hides it (`lock.rs`).
    let size = if app.try_state::<crate::lock::LockState>().is_some_and(|lock| lock.profile_closed(profile)) {
        tauri::LogicalSize::new(0.0, 0.0)
    } else {
        size
    };
    // The engine's agent was not read yet (the window's webview answers a moment after start): the presentation is set on the page
    // right after it is made, from the engine's agent read on the page itself (`present_late`).
    let late = apps::app_of_profile(profile).filter(|_| engine_agent().is_none());
    let first_url = url.as_str().to_owned();
    let builder = page_builder(app, id, profile, url)?;
    let view = panes.window.add_child(builder, at, size).map_err(|e| e.to_string())?;
    // A `/diagnose act` recording that is open takes the tab in before anything else is done with it (`diagnose.rs`): the receivers
    // are added and the domains asked for without waiting, so the page's first navigation and its redirects are in the record.
    let tab_app = with(app, |i| i.tabs.iter().find(|t| t.id == id).and_then(|t| t.app.clone())).ok().flatten();
    crate::diagnose::tab_created(&view, tab_app.as_deref(), &first_url);
    if let Some(def) = late {
        present_late(&view, def);
    }
    // A webview made under a label an earlier one had (another profile in the same tab) is a new page to tap.
    crate::devtools::untapped(view.label());
    crate::devtools::tap(app, &view, id);
    // Its calls and their answers, from its first one and for as long as it lives (`calls.rs`).
    crate::calls::attach(app, &view, id);
    // No advertisements in any page (`page_clean.rs`).
    crate::page_clean::apply(&view);
    // Casement's own tools in its right click (`page_menu.rs`).
    crate::page_menu::attach(app, &view);
    save_passwords(&view);
    // The page's own notifications: Notifications saved as allowed in the profile for the application's origin (so the page reads
    // `Notification.permission` as `granted`) and shown as Casement's toast (`page_notify.rs`). The tab's application is the one the
    // tab holds; the profile's first application stands in when the tab does not hold one yet.
    let held = with(app, |i| i.tabs.iter().find(|t| t.id == id).and_then(|t| t.app.clone())).ok().flatten();
    if let Some(def) = held.as_deref().and_then(apps::find).or_else(|| apps::app_of_profile(profile)) {
        crate::page_notify::attach(app, &view, id, def);
        if let Some(start) = def.start.and_then(|start| Url::parse(start).ok()) {
            crate::downloads::ask_again(&view, &start);
        }
    }
    Ok(view)
}

/// The engine's own `navigator.userAgent`, read from a webview of this run before anything changed it (the main window's, at start;
/// else the first page that needed it). the reference shell reads it the same way, from its window (`src/host.ts:21`, `user_agent_base`), and
/// derives every tab's agent from it (`host.rs:3282`); it is never written in this code.
static ENGINE_AGENT: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// The engine's user agent, once read.
fn engine_agent() -> Option<&'static str> {
    ENGINE_AGENT.get().map(String::as_str)
}

/// The user agent `platform`'s webview sends now (`ICoreWebView2Settings2::UserAgent`).
#[cfg(windows)]
fn agent_of(platform: &tauri::webview::PlatformWebview) -> Option<String> {
    use webview2_com::take_pwstr;
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Settings2;
    use windows::core::{Interface, PWSTR};
    // SAFETY: runs on the interface thread that owns the controller, which `with_webview` hands out live; the string is the engine's
    // allocation, taken once by `take_pwstr`.
    unsafe {
        let core = platform.controller().CoreWebView2().ok()?;
        let settings = core.Settings().ok()?.cast::<ICoreWebView2Settings2>().ok()?;
        let mut agent = PWSTR::null();
        settings.UserAgent(&mut agent).ok()?;
        Some(take_pwstr(agent))
    }
}

/// Reads the engine's user agent from `view` (the main window's webview, at start) and keeps it for the page webviews. The read is
/// queued to the webview's own thread, so it lands a moment after this returns.
pub(crate) fn remember_engine_agent(view: &Webview) {
    #[cfg(windows)]
    let _ = view.with_webview(|platform| {
        if let Some(agent) = agent_of(&platform) {
            let _ = ENGINE_AGENT.set(agent);
        }
    });
    #[cfg(not(windows))]
    let _ = view;
}

/// Presents `view` as `def` asks (`apps::user_agent_for`) when the page was made before the engine's agent was known: reads the
/// agent from the page itself (it has not been changed) and sets the composed one. It applies to the page's next navigation; the
/// request that was already under way when the page was made keeps the engine's own agent.
fn present_late(view: &Webview, def: &'static apps::App) {
    #[cfg(windows)]
    let _ = view.with_webview(move |platform| {
        use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Settings2;
        use windows::core::{Interface, HSTRING};
        let Some(engine) = agent_of(&platform) else { return };
        let _ = ENGINE_AGENT.set(engine.clone());
        let Some(agent) = apps::user_agent_for(def, Some(&engine)) else { return };
        // SAFETY: as in `agent_of`.
        unsafe {
            let Ok(core) = platform.controller().CoreWebView2() else { return };
            let Ok(settings) = core.Settings().and_then(|s| s.cast::<ICoreWebView2Settings2>()) else { return };
            let _ = settings.SetUserAgent(&HSTRING::from(agent.as_str()));
        }
    });
    #[cfg(not(windows))]
    let _ = (view, def);
}

/// Edge's own password manager in every tab (operator, 2026-11-27: "que me pregunte si quiere guardarlo, como Google y Edge"):
/// WebView2 ships it off; with these two settings on, a sign-in typed in a page brings Edge's "Save password?" bubble, and the
/// next visit fills it, kept by the engine in the tab's profile. It takes effect from the page's next navigation.
fn save_passwords(view: &Webview) {
    #[cfg(windows)]
    let _ = view.with_webview(|platform| {
        use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Settings4;
        use windows::core::Interface;
        // SAFETY: runs on the interface thread that owns the controller, which `with_webview` hands out live.
        unsafe {
            let Ok(core) = platform.controller().CoreWebView2() else { return };
            let Ok(settings) = core.Settings().and_then(|s| s.cast::<ICoreWebView2Settings4>()) else { return };
            let _ = settings.SetIsPasswordAutosaveEnabled(true);
            let _ = settings.SetIsGeneralAutofillEnabled(true);
        }
    });
}

/// A page loaded or navigated: the tab keeps its address, and the bar hears it when the tab is the active one.
fn page_url(app: &AppHandle, id: u32, url: &Url) {
    let known = with(app, |i| {
        let active = i.active;
        i.tabs.iter_mut().find(|t| t.id == id).map(|t| {
            t.url = url.as_str().to_owned();
            t.retitle();
            // A locked tab's address is not announced to the bar (the tab info blanks it too).
            t.id == active && !t.closed
        })
    });
    if let Ok(Some(is_active)) = known {
        if is_active {
            crate::announce_url(app, url);
        }
        emit(app);
    }
}

/// Keeps a freshly made webview in its tab and leaves the browser's start page for it. A tab closed meanwhile takes the webview with it.
fn store_view(app: &AppHandle, id: u32, view: Webview) -> Result<(), String> {
    let kept = with(app, |i| match i.tabs.iter_mut().find(|t| t.id == id) {
        Some(t) => {
            t.view = Some(view.clone());
            t.start = false;
            t.retitle();
            true
        }
        None => false,
    })?;
    if !kept {
        let _ = view.close();
    }
    Ok(())
}

/// Recreates the most recently active page of an app in its existing profile, preserving its visible address.
/// Used when the operator changes whether that profile loads a browser extension.
pub(crate) fn recreate_app_page(app: &AppHandle, application: &str) -> Result<bool, String> {
    let page = with(app, |inner| {
        let id = inner.recent(&[application]).first().map(|tab| tab.id)?;
        let tab = inner.tabs.iter_mut().find(|tab| tab.id == id)?;
        let profile = tab.profile.clone()?;
        let url = Url::parse(&tab.url).ok()?;
        let view = tab.view.take()?;
        Some((id, profile, url, view))
    })?;
    let Some((id, profile, url, old)) = page else { return Ok(false) };
    left(app, id);
    let _ = old.close();
    let view = create_view(app, id, &profile, url, TABS)?;
    store_view(app, id, view)?;
    changed(app)?;
    Ok(true)
}

/// Makes the page of a tab that was put away again, at the address it was on. Nothing is done for any other tab. The caller calls
/// [`changed`] after it.
fn bring_back(app: &AppHandle, id: u32) -> Result<bool, String> {
    let away = with(app, |i| {
        let tab = i.tabs.iter_mut().find(|t| t.id == id && t.away && page_shown(t.kind(), t.start, t.closed))?;
        let (profile, url) = (tab.profile.clone()?, Url::parse(&tab.url).ok()?);
        tab.away = false;
        tab.used.set(Instant::now());
        Some((profile, url, if tab.kind() == TabKind::Browser { TABS + BAR } else { TABS }))
    })?;
    let Some((profile, url, top)) = away else { return Ok(false) };
    match create_view(app, id, &profile, url, top) {
        Ok(view) => store_view(app, id, view).map(|()| true),
        Err(e) => {
            with(app, |i| {
                if let Some(tab) = i.tabs.iter_mut().find(|t| t.id == id) {
                    tab.away = true;
                }
            })?;
            Err(e)
        }
    }
}

/// [`bring_back`] for a caller that works in the page next: it waits, some seconds at most, until the page has loaded.
fn bring_back_for_work(app: &AppHandle, id: u32) {
    match bring_back(app, id) {
        Ok(true) => {}
        Ok(false) => return,
        Err(e) => return eprintln!("rest: the page of tab {id} could not be opened again: {e}"),
    }
    let _ = changed(app);
    // The interface thread runs the page's answers: it never waits for one.
    if std::thread::current().name() == Some("main") {
        return;
    }
    let Some(page) = page_in(app, id) else { return };
    let until = Instant::now() + std::time::Duration::from_secs(20);
    while Instant::now() < until {
        let state = crate::site_map::run::eval(&page, r#"location.href !== "about:blank" && document.readyState === "complete""#);
        if state.is_ok_and(|loaded| loaded == serde_json::Value::Bool(true)) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

/// The settings of the rest: the minutes, or none while it is off.
fn rest_limits(app: &AppHandle) -> Option<(u64, u64)> {
    let store = app.try_state::<crate::theme::Store>()?;
    let settings = store.0.lock().ok()?;
    settings.tabs_rest()
}

/// `/tab rest [on|off|<minutes> [<minutes>]]`: whether and when unused tabs rest (`rest.rs`).
#[tauri::command]
pub(crate) async fn tab_rest(args: String, app: AppHandle) -> Result<String, String> {
    use crate::rest::Asked;
    let asked = crate::rest::parse(&args)?;
    let store = app.try_state::<crate::theme::Store>().ok_or("The settings are unavailable.")?;
    let mut settings = store.0.lock().map_err(|_| "The settings are unavailable right now.")?;
    match asked {
        Asked::Show => {}
        Asked::On => settings.set_tabs_rest(true, None)?,
        Asked::Off => settings.set_tabs_rest(false, None)?,
        Asked::Limits(sleep, away) => settings.set_tabs_rest(true, Some((sleep, away)))?,
    }
    Ok(crate::rest::told(settings.tabs_rest()))
}

/// Looks at the tabs from time to time, for as long as Casement runs, and lets the unused ones rest.
pub(crate) fn watch_rest(app: AppHandle) {
    let started = std::thread::Builder::new().name("tabs-rest".into()).spawn(move || loop {
        std::thread::sleep(crate::rest::EVERY);
        if let Err(e) = rest_now(&app) {
            eprintln!("rest: {e}");
        }
    });
    if let Err(e) = started {
        eprintln!("rest: unused tabs will not rest: {e}");
    }
}

/// Whether the camera or the microphone is allowed to what tab holds: the page may be listening while it is not looked at.
fn hears(app: &AppHandle, application: &str, url: &str) -> bool {
    let key = if application == "browser" {
        Url::parse(url).ok().and_then(|u| u.host_str().map(crate::watchers::browser_grant_key)).unwrap_or_default()
    } else {
        application.to_owned()
    };
    let Some(store) = app.try_state::<crate::theme::Store>() else { return true };
    let Ok(settings) = store.0.lock() else { return true };
    ["camera", "microphone"].iter().any(|word| settings.site_capability(&key, word))
}

/// One look at every tab.
fn rest_now(app: &AppHandle) -> Result<(), String> {
    use crate::rest::{decide, Act, Facts};
    let Some(limits) = rest_limits(app) else { return Ok(()) };
    // A file still coming, or a recording of the pages, needs them all as they are.
    if crate::downloads::lost_by_a_close().is_some() || crate::diagnose::recording() {
        return Ok(());
    }
    let looked = with(app, |i| {
        if let Some(active) = i.active() {
            active.used.set(Instant::now());
        }
        let active = i.active;
        i.tabs
            .iter()
            .filter_map(|t| {
                let (view, application) = (t.view.clone()?, t.app.clone()?);
                let facts = Facts {
                    active: t.id == active,
                    held: t.busy.is_some() || crate::awake::held(view.label()),
                    tells: t.page_notifying || apps::find(&application).is_none_or(crate::rest::tells),
                    asleep: t.asleep.get(),
                    comes_back: t.comes_back,
                    unused: crate::rest::last_use(view.label(), t.used.get()).elapsed(),
                };
                Some((t.id, view, application, t.url.clone(), facts))
            })
            .collect::<Vec<_>>()
    })?;
    let mut any = false;
    for (id, view, application, url, mut facts) in looked {
        // Asked only of a tab whose time came: the settings and the page itself are read for it.
        if decide(facts, limits) == Act::Keep {
            continue;
        }
        facts.held = hears(app, &application, &url);
        match decide(facts, limits) {
            Act::Keep => {}
            Act::Sleep => {
                let aloud = || crate::site_map::run::read(&view, crate::rest::ALOUD).is_ok_and(|on| on == serde_json::Value::Bool(true));
                if crate::rest::plays(&view) || aloud() {
                    continue;
                }
                // Read while it is awake: a sleeping page answers nothing.
                let typed = crate::site_map::run::read(&view, crate::rest::TYPED);
                let whole = typed.is_ok_and(|typed| typed == serde_json::Value::Bool(false))
                    && view.url().is_ok_and(|url| crate::rest::loads_again(&url));
                any |= with(app, |i| {
                    let active = i.active;
                    let Some(tab) = i.tabs.iter_mut().find(|t| t.id == id && t.id != active && t.busy.is_none()) else { return false };
                    if crate::rest::last_use(view.label(), tab.used.get()).elapsed() < facts.unused {
                        return false;
                    }
                    tab.asleep.set(true);
                    tab.comes_back = whole;
                    // Under the tabs' lock, so a use that comes now wakes it after this and not before.
                    crate::rest::sleep(&view);
                    true
                })?;
            }
            Act::PutAway => {
                let Ok(address) = view.url() else { continue };
                let taken = with(app, |i| {
                    let active = i.active;
                    let tab = i.tabs.iter_mut().find(|t| t.id == id && t.id != active && t.busy.is_none() && t.asleep.get())?;
                    tab.url = address.to_string();
                    tab.away = true;
                    tab.asleep.set(false);
                    tab.view.take()
                })?;
                let Some(page) = taken else { continue };
                left(app, id);
                crate::diagnose::tab_closed(page.label());
                crate::rest::forget(page.label());
                let _ = page.close();
                any = true;
            }
        }
    }
    if any {
        emit(app);
    }
    Ok(())
}

/// Opens `url` for a read the shell makes on its own (the hunter's, `web.rs`) in the most recently active Browser tab,
/// active or not: its start page is set aside, and with no webview yet one is made with the web profile. Error when no
/// Browser tab is open.
pub(crate) fn navigate_browser(app: &AppHandle, url: Url) -> Result<Webview, String> {
    let found = with(app, |i| i.recent(&["browser"]).first().map(|t| (t.id, t.view.clone())))?;
    let Some((id, existing)) = found else { return Err("a Browser tab is not open in Casement; open it and try again".to_owned()) };
    with(app, |i| {
        if let Some(t) = i.tabs.iter_mut().find(|t| t.id == id) {
            t.start = false;
        }
    })?;
    let view = match existing {
        Some(view) => {
            view.navigate(url).map_err(|e| e.to_string())?;
            view
        }
        None => {
            let view = create_view(app, id, WEB_PROFILE, url, TABS + BAR)?;
            store_view(app, id, view.clone())?;
            view
        }
    };
    changed(app)?;
    Ok(view)
}

/// Opens application `id` in a tab of its own when no tab shows it, for a Lumi command that drives the application with
/// no one opening its tab (operator, 2026-11-25: "Siempre tienes que intentar hacer interacción entre Lumi y la
/// aplicación seleccionada"). The tab that was selected stays selected. Called off the async runtime (a command's
/// blocking thread).
pub(crate) fn ensure_app(app: &AppHandle, id: &str) -> Result<(), String> {
    let def = apps::find(id).ok_or_else(|| format!("Unknown application: {id}"))?;
    // Only the default account counts as the application being open: a tab in an added account is another session.
    if with(app, |i| i.tabs.iter().any(|t| t.app.as_deref() == Some(def.id) && t.account.is_none()))? {
        return Ok(());
    }
    let before = with(app, |i| {
        let before = i.active;
        let fresh = i.fresh();
        i.tabs.push(Tab::new(fresh));
        i.active = fresh;
        before
    })?;
    let opened = tauri::async_runtime::block_on(app_open(def.id.to_owned(), None, None, app.clone()));
    with(app, |i| {
        if i.tabs.iter().any(|t| t.id == before) {
            i.active = before;
        }
    })?;
    changed(app)?;
    opened
}

/// Opens site application `id` at `url` in a new tab of its own, always a new one, and leaves the selected tab selected:
/// each consult of `chatgpt_consult.rs` works in its own ChatGPT temporary chat (operator, 2026-11-27: "más de una pestaña
/// con chat temporario para atender la demanda"). Answers the tab's id and its page; [`tab_close`] ends it.
pub(crate) fn open_background(app: &AppHandle, id: &str, url: Url) -> Result<(u32, Webview), String> {
    open_background_for(app, id, url, None)
}

/// [`open_background`], the tab marked busy with `job` from the moment it exists, so no other job can take it before its own does
/// (Codex on PR 46).
fn open_background_for(app: &AppHandle, id: &str, url: Url, job: Option<&str>) -> Result<(u32, Webview), String> {
    let def = apps::find(id).ok_or_else(|| format!("Unknown application: {id}"))?;
    let tab = with(app, |i| {
        let fresh = i.fresh();
        let mut t = Tab::new(fresh);
        t.app = Some(def.id.to_owned());
        t.profile = Some(def.profile.to_owned());
        t.url = url.as_str().to_owned();
        t.retitle();
        t.busy = job.map(|job| (job.to_owned(), std::time::Instant::now()));
        i.tabs.push(t);
        fresh
    })?;
    let view = match create_view(app, tab, def.profile, url, TABS) {
        Ok(v) => v,
        Err(e) => {
            let _ = with(app, |i| i.tabs.retain(|t| t.id != tab));
            let _ = changed(app);
            return Err(e);
        }
    };
    store_view(app, tab, view.clone())?;
    crate::app_state::note_opened(app, def.id);
    if let Some(supervisor) = app.try_state::<crate::supervisor::Supervisor>() {
        supervisor.tab_shows(tab, def.domain);
    }
    changed(app)?;
    Ok((tab, view))
}

/// Selects the most recently active tab of application `id`, so its page is drawn while a Lumi command works in it
/// (LinkedIn draws only the first screen of a list in a tab in the background, found 2026-11-25).
pub(crate) fn select_app(app: &AppHandle, id: &str) -> Result<(), String> {
    let found = with(app, |i| {
        let tab = i.recent(&[id]).first().map(|t| t.id);
        if let Some(tab) = tab {
            i.active = tab;
            i.stamp();
        }
        tab
    })?;
    if found.is_none() {
        return Err(format!("{id} is not open"));
    }
    changed(app)
}

/// Whether `url` is on the site an application starts at (its host, or a subdomain of it, `www.` aside).
/// Whether `url` belongs to an application: the site it starts at, or one of the others its account lives on ([`apps::also`]).
/// Where a page's request for a new window goes (see `page_builder`): the tab itself for an address of its application, a
/// new Browser tab for any other. Only http and https addresses are followed.
fn new_window(app: &AppHandle, id: u32, url: Url) {
    if !matches!(url.scheme(), "http" | "https") {
        eprintln!("tabs: a new window to a {} address was not opened", url.scheme());
        return;
    }
    let of = with(app, |i| i.tabs.iter().find(|t| t.id == id).and_then(|t| t.app.clone())).ok().flatten();
    let own = of.as_deref().and_then(apps::find).is_some_and(|d| of_app(d, &url));
    let done = match (own, page_in(app, id)) {
        (true, Some(view)) => view.navigate(url).map_err(|e| e.to_string()),
        _ => open_new_browser_url(app, url),
    };
    if let Err(e) = done {
        eprintln!("tabs: a page's new window was not opened: {e}");
    }
}

/// Whether `url` is an address of `def`: its start site, the other sites its account lives on ([`apps::also`]), and the reference shell's
/// per-application host lists (`apps::own_hosts`, `apps::sign_in_hosts`; docs/BACKLOG.md B-110 slice 9). The same rule decides a
/// page's new window (`new_window`): known, it opens in the tab; any other address goes to a Browser tab.
fn of_app(def: &apps::App, url: &Url) -> bool {
    def.start.into_iter().chain(apps::also(def.id).iter().copied()).any(|home| same_site(home, url))
        || (matches!(url.scheme(), "http" | "https") && url.host_str().is_some_and(|host| apps::knows(def, host)))
}

/// Whether a page's request for a new window is a sign-in popup of its application `of`: an https address on one of the
/// application's sign-in hosts (`apps::sign_in_hosts`) or on a well-known identity provider's (`apps::FEDERATED_SIGN_IN`), asked
/// for with a size. A link that opens a new tab has none; a tab of no application gets no sign-in window.
fn sign_in_popup(of: Option<&str>, url: &Url, sized: bool) -> bool {
    sized
        && url.scheme() == "https"
        && of.zip(url.host_str()).is_some_and(|(app, host)| {
            apps::sign_in_hosts(app).iter().chain(apps::FEDERATED_SIGN_IN).any(|domain| apps::under_host(host, domain))
        })
}

/// The shortest time between two new tabs one page may ask for (the downloads watcher's two seconds, spec/26 section 27.4).
const NEW_TAB_GAP: std::time::Duration = std::time::Duration::from_secs(2);

/// Whether a request at `now` comes too soon after the one routed at `last`.
fn too_soon(last: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    last.is_some_and(|last| now.saturating_duration_since(last) < NEW_TAB_GAP)
}

/// The most new tabs and sign-in windows one page gets inside `NEW_TAB_SPAN`.
const NEW_TAB_MOST: usize = 10;
/// The span `NEW_TAB_MOST` is counted over, ending at each request (a rolling span, not a fixed one).
const NEW_TAB_SPAN: std::time::Duration = std::time::Duration::from_secs(600);

/// What one tab was granted: the times of its last new tabs and sign-in windows, at most `NEW_TAB_MOST`, oldest first.
#[derive(Default)]
struct Pace {
    granted: std::collections::VecDeque<std::time::Instant>,
}

impl Pace {
    /// Whether a request at `now` is granted, and kept when it is: not inside `NEW_TAB_GAP` of the last one, and not
    /// when `NEW_TAB_MOST` were already granted in the `NEW_TAB_SPAN` that ends at `now`.
    fn admit(&mut self, now: std::time::Instant) -> bool {
        if too_soon(self.granted.back().copied(), now) {
            return false;
        }
        while self.granted.front().is_some_and(|first| now.saturating_duration_since(*first) >= NEW_TAB_SPAN) {
            self.granted.pop_front();
        }
        if self.granted.len() >= NEW_TAB_MOST {
            return false;
        }
        self.granted.push_back(now);
        true
    }
}

/// The window of a sign-in popup, tied to the page that asked for it (`window_features` gives it that page's engine
/// environment, so its profile and cookies). Its guards: every permission request goes to the browser layer, which
/// refuses it; it opens no window of its own; it follows only https addresses. It may leave the sign-in host: a sign-in
/// passes through other hosts before it answers the page (not restricted here, and not proven safe to restrict).
fn sign_in_window(app: &AppHandle, id: u32, features: tauri::webview::NewWindowFeatures) -> Result<tauri::WebviewWindow, String> {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let blank = Url::parse("about:blank").map_err(|e| e.to_string())?;
    let window = tauri::WebviewWindowBuilder::new(app, format!("signin-{id}-{n}"), WebviewUrl::External(blank))
        .window_features(features)
        .disable_drag_drop_handler()
        .title("Sign in")
        .on_permission_request(crate::watchers::browser_layer(app.clone()))
        .on_navigation(|url: &Url| matches!(url.scheme(), "https" | "about"))
        .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
        .on_document_title_changed(|window, title| {
            let _ = window.set_title(&title);
        })
        .build()
        .map_err(|e| e.to_string())?;
    #[cfg(windows)]
    close_when_emptied(window.clone());
    Ok(window)
}

/// Closes a sign-in window once its page is gone. When the page calls `window.close()`, the engine layer destroys only the
/// page's own child window (`wry`, `webview2/mod.rs`, the `WindowCloseRequested` handler) and the frame stays, blank
/// (2026-12-10: a finished sign-in left a white "Sign In - Google Accounts" window behind the application). Looked at
/// twice a second while the window exists; ends when the window is closed, by this or by the person.
#[cfg(windows)]
fn close_when_emptied(window: tauri::WebviewWindow) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{GetWindow, GW_CHILD};
    std::thread::spawn(move || {
        let mut seen = false;
        let mut waited = 0u32;
        loop {
            std::thread::sleep(std::time::Duration::from_millis(500));
            let Ok(frame) = window.hwnd() else { return };
            // SAFETY: `GetWindow` only reads the window tree; a handle that is no longer a window makes it fail.
            let has_page = unsafe { GetWindow(HWND(frame.0), GW_CHILD) }.is_ok_and(|child| !child.is_invalid());
            if has_page {
                seen = true;
            } else if seen {
                eprintln!("tabs: a sign-in window lost its page; closed");
                let _ = window.close();
                return;
            } else {
                waited += 1;
                if waited > 20 {
                    return;
                }
            }
        }
    });
}

#[cfg(test)]
mod sign_in_popup_tests {
    use super::*;

    #[test]
    fn a_job_takes_a_free_tab_the_active_first_and_none_when_all_are_busy() {
        // (id, busy, active, seen)
        assert_eq!(free_tab(&[]), None);
        assert_eq!(free_tab(&[(1, true, true, 9)]), None, "the only tab is busy: a new one is opened");
        assert_eq!(free_tab(&[(1, true, true, 9), (2, false, false, 3)]), Some(2), "a busy active tab is passed over");
        assert_eq!(free_tab(&[(1, false, false, 9), (2, false, true, 3)]), Some(1), "the selected tab is a person's: the other free one");
        assert_eq!(free_tab(&[(2, false, true, 3)]), None, "only the selected tab holds it: a new one is opened");
        assert_eq!(
            free_tab(&[(1, false, false, 3), (2, false, false, 9), (3, true, false, 12)]),
            Some(2),
            "else the most recently seen free tab"
        );
    }

    #[test]
    fn a_second_new_tab_is_too_soon_until_the_gap_has_passed() {
        let first = std::time::Instant::now();
        assert!(!too_soon(None, first));
        assert!(too_soon(Some(first), first));
        assert!(too_soon(Some(first), first + NEW_TAB_GAP - std::time::Duration::from_millis(1)));
        assert!(!too_soon(Some(first), first + NEW_TAB_GAP));
        assert!(too_soon(Some(first + NEW_TAB_GAP), first), "a clock that went back counts as no time passed");
    }

    #[test]
    fn a_page_gets_at_most_so_many_new_tabs_in_the_span() {
        let start = std::time::Instant::now();
        let mut pace = Pace::default();
        assert!(pace.admit(start));
        assert!(!pace.admit(start + std::time::Duration::from_millis(1)), "inside the gap");
        let most = u32::try_from(NEW_TAB_MOST).unwrap();
        // The rest of the ten, bunched at the end of the span that began at `start`.
        let late = start + NEW_TAB_SPAN - NEW_TAB_GAP * most;
        for n in 1..most {
            assert!(pace.admit(late + NEW_TAB_GAP * n), "request {n} is inside the count");
        }
        assert!(!pace.admit(start + NEW_TAB_SPAN - std::time::Duration::from_millis(1)), "inside the gap of the last");
        assert!(pace.admit(start + NEW_TAB_SPAN), "the first one left the span, so one more fits");
        assert!(!pace.admit(start + NEW_TAB_SPAN + NEW_TAB_GAP), "ten are still inside the span that ends here");
        assert!(pace.admit(late + NEW_TAB_GAP + NEW_TAB_SPAN), "the second one left the span");
    }

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn only_a_sized_https_window_on_the_applications_sign_in_host_is_a_popup() {
        let google = url("https://accounts.google.com/gsi/select");
        assert!(sign_in_popup(Some("reddit"), &google, true));
        assert!(!sign_in_popup(Some("reddit"), &google, false), "a link to a new tab has no size");
        assert!(!sign_in_popup(None, &google, true), "a tab of no application");
        assert!(sign_in_popup(Some("whatsapp"), &google, true), "a well-known provider, from an application with no list");
        assert!(sign_in_popup(Some("glassdoor"), &url("https://appleid.apple.com/auth/authorize"), true));
        assert!(!sign_in_popup(Some("glassdoor"), &google, false), "no size: a link, not a popup");
        assert!(!sign_in_popup(Some("glassdoor"), &url("https://ads.example/popup"), true), "any other host stays refused");
        assert!(!sign_in_popup(Some("glassdoor"), &url("https://facebook.com.evil.example/"), true));
        assert!(!sign_in_popup(Some("glassdoor"), &url("https://oauth.telegram.org/auth"), true), "another application's own list");
        assert!(!sign_in_popup(Some("reddit"), &url("http://accounts.google.com/"), true), "not https");
        assert!(!sign_in_popup(Some("reddit"), &url("https://accounts.google.com.evil.example/"), true));
        assert!(!sign_in_popup(Some("reddit"), &url("https://www.reddit.com/login"), true), "its own host is not a sign-in host");
        assert!(sign_in_popup(Some("teams"), &url("https://login.microsoftonline.com/common/oauth2"), true));
    }
}

fn same_site(start: &str, url: &Url) -> bool {
    let bare = |h: &str| h.trim_start_matches("www.").to_owned();
    let home = Url::parse(start).ok().and_then(|u| u.host_str().map(bare));
    let there = url.host_str().map(bare);
    matches!((&home, &there), (Some(h), Some(t)) if t == h || t.ends_with(&format!(".{h}")))
}

/// Opens an address in the active Browser tab; with no webview yet, one is made with the web profile (the tab's first navigation).
pub(crate) fn open_url(app: &AppHandle, url: Url) -> Result<(), String> {
    let (id, kind, existing, of, closed) = with(app, |i| i.active().map(|t| (t.id, t.kind(), t.view.clone(), t.app.clone(), t.closed)))?
        .ok_or_else(|| UNAVAILABLE.to_owned())?;
    if closed {
        return Err(locked_message(of.as_deref()));
    }
    if kind != TabKind::Browser {
        // A site's own tab goes to another page of the same site, in its own profile and session (2026-11-27: Reclame Aqui's
        // "Minhas reclamações" could not be reached, the tab is not a browser). Any other address stays the Browser's.
        let same = of.as_deref().and_then(apps::find).is_some_and(|d| of_app(d, &url));
        return match (same, existing) {
            (true, Some(view)) => view.navigate(url).map_err(|e| e.to_string()),
            _ => Err(NOT_A_BROWSER.to_owned()),
        };
    }
    match existing {
        Some(view) => {
            with(app, |i| {
                if let Some(t) = i.active_mut() {
                    t.start = false;
                }
            })?;
            changed(app)?;
            view.navigate(url).map_err(|e| e.to_string())
        }
        None => {
            let view = create_view(app, id, WEB_PROFILE, url, TABS + BAR)?;
            store_view(app, id, view)?;
            changed(app)
        }
    }
}

/// Opens a user-requested HTTPS address in a fresh in-app Browser tab, preserving the current site tab.
pub(crate) fn open_new_browser_url(app: &AppHandle, url: Url) -> Result<(), String> {
    tauri::async_runtime::block_on(tab_new(Some(url.to_string()), None, app.clone())).map(drop)
}

/// The address the active tab's page is on now, read from its webview (2026-11-29, BUGS.md B-tab-url-unreadable: a site
/// tab has no address bar, and the Browser's bar did not follow a single-page portal). `/tab url` shows it.
#[tauri::command]
pub(crate) async fn tab_url(app: AppHandle) -> Result<String, String> {
    let (id, view) = with(&app, |i| i.active().and_then(|t| Some((t.id, t.page()?))))?
        .ok_or_else(|| active_locked_message(&app).unwrap_or_else(|| "The active tab shows no page.".to_owned()))?;
    view.url().map(|u| told_in(id, &u)).map_err(|e| e.to_string())
}

/// The address of a page in tab `id`, as it is told: without its query while that may hold a value the person typed (`page_value.rs`).
fn told_in(id: u32, url: &Url) -> String {
    let mut url = url.clone();
    if crate::page_value::bare(id) {
        url.set_query(None);
        url.set_fragment(None);
    }
    told_address(&url)
}

/// The longest query value an address is told with.
const TOLD_VALUE: usize = 32;
/// Query names whose value is never told, whatever its length (compared in lower case, as a part of the name).
const SECRET_NAMES: [&str; 12] =
    ["token", "key", "secret", "code", "sig", "auth", "session", "password", "passwd", "jwt", "nonce", "state"];

/// An address as `/tab url` tells it (BUGS B-tab-url-prints-a-sign-in-token: a sign-in address was told with its `token=`
/// value whole, into the reply file and Lumi's panel). The scheme, host and path stay; no user or password; each query name
/// stays, and its value stays only when it is short and its name does not look like a secret's, otherwise it is told as its
/// length; a fragment that carries values (`=`) is told as its length too.
pub(crate) fn told_address(url: &Url) -> String {
    let mut told = url.clone();
    let _ = told.set_username("");
    let _ = told.set_password(None);
    told.set_query(None);
    told.set_fragment(None);
    let mut out = told.to_string();
    let pairs: Vec<String> = url
        .query_pairs()
        .map(|(name, value)| {
            let lower = name.to_lowercase();
            let secret = SECRET_NAMES.iter().any(|word| lower.contains(word));
            let count = value.chars().count();
            if value.is_empty() {
                name.into_owned()
            } else if secret || count > TOLD_VALUE {
                format!("{name}=<{count} characters>")
            } else {
                let kept: String = url::form_urlencoded::byte_serialize(value.as_bytes()).collect();
                format!("{name}={kept}")
            }
        })
        .collect();
    if !pairs.is_empty() {
        out.push('?');
        out.push_str(&pairs.join("&"));
    }
    match url.fragment() {
        Some(fragment) if fragment.contains('=') => out.push_str(&format!("#<{} characters>", fragment.chars().count())),
        Some(fragment) if !fragment.is_empty() => {
            out.push('#');
            out.push_str(fragment);
        }
        _ => {}
    }
    out
}

/// How long `/tab run` waits for a line whose value is a promise.
const RUN_WAIT: std::time::Duration = std::time::Duration::from_secs(20);
/// Where the page keeps a promise's outcome between two readings.
const RUN_POLL: &str = r#"JSON.stringify(window.__casementRun || { error: "nothing was asked" })"#;
/// What `/tab run` answers for `@` alone, and for `@<app>` with no line after it.
const RUN_USAGE: &str =
    "Usage: /tab run [@<app>[:<account>]|@<number>] <javascript>. With @<app> the line runs in that application's open tab, \
    without selecting it; with :<account> (an id or a name) in that added account's tab; with @<number> in the tab /tab list gives that \
    number.";

/// The application a `/tab run` line is aimed at, and the line itself: `@instagram 1+1` is `(Some("instagram"), "1+1")`. The
/// word is what follows the `@` up to the first white space, as typed (the caller folds its case); the line is what follows
/// that white space. A line that does not start with `@`, leading white space aside, has no target and comes back whole, as it
/// was given, so it runs as it always did. `@` alone, and `@<app>` alone, give an empty line, and `@ x` an empty word.
fn target_of(expression: &str) -> (Option<&str>, &str) {
    let Some(rest) = expression.trim_start().strip_prefix('@') else { return (None, expression) };
    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    let (word, line) = rest.split_at(end);
    (Some(word), line.trim_start())
}

/// The application and the account a `/tab run` target word names: `whatsapp:work` is `("whatsapp", Some("work"))`, `whatsapp`
/// is `("whatsapp", None)`. The account is what follows the first `:`, as typed (empty for `whatsapp:`).
fn split_account(word: &str) -> (&str, Option<&str>) {
    match word.split_once(':') {
        Some((application, account)) => (application, Some(account)),
        None => (word, None),
    }
}

/// The page's console, for Lumi and the agent channel (operator, 2026-11-26: a web behaviour is proven in the live page before it
/// is written; 2026-12-04, BACKLOG B-95: Casement had no way to run a line there). The line runs in the active tab's page as
/// written, not through `eval`, so a page whose policy forbids `eval` (Jira) still runs it; its value comes back as JSON, a
/// promise's once it settles. What the line prints is the asker's choice: counts and booleans, never a field's value or a token.
/// A line that starts with `@<app> ` runs instead in that application's page (`page_of`: its active tab, else its first tab
/// that has a page) and selects nothing: a tab that is not selected has an area of 0 by 0 (`layout`), and the active tab was the
/// only page a line could reach.
#[tauri::command]
pub(crate) async fn tab_run(expression: String, app: AppHandle) -> Result<String, String> {
    let (target, line) = target_of(&expression);
    if target.is_some() && line.is_empty() {
        return Err(RUN_USAGE.to_owned());
    }
    let view = page_for(&app, target).await?;
    crate::awake::for_a_while(&view);
    let (label, line) = (view.label().to_owned(), line.to_owned());
    let answer = tauri::async_runtime::spawn_blocking(move || run_in(&view, &line)).await.map_err(|e| e.to_string())??;
    // Locked, or a value typed in it, while the line ran: what it gave is not told.
    match locked_page(&app, &label) {
        Some(why) => Err(why),
        None => Ok(answer.to_string()),
    }
}

/// The page a target word names: the active tab's with `None`, else `<app>` or `<app>:<account>`, or the number of a tab as `/tab list`
/// gives it (what follows the `@` of `/tab run`). A locked tab has no page and is refused with "<App> is locked. Unlock it in its tab." (`locked_message`).
/// Shared by `/tab run` and `/diagnose` (`diagnose.rs`).
pub(crate) async fn page_for(app: &AppHandle, target: Option<&str>) -> Result<Webview, String> {
    let Some(word) = target else {
        return active_page(app).ok_or_else(|| active_locked_message(app).unwrap_or_else(|| NO_PAGE.to_owned()));
    };
    let (named, account) = split_account(word);
    let id = named.to_lowercase();
    if id.is_empty() || account == Some("") {
        return Err(RUN_USAGE.to_owned());
    }
    if let (Ok(number), None) = (id.parse::<u32>(), account) {
        return page_numbered(app, number);
    }
    match account {
        None => page_of(app, &[id.as_str()])
            .ok_or_else(|| locked_tab_message(app, &id, None).unwrap_or_else(|| format!("{id} has no open tab. /app {id} opens it."))),
        Some(wanted) => {
            let def = apps::find(&id).ok_or_else(|| format!("Unknown application: {id}"))?;
            let account = crate::accounts::resolve_for(app, def.profile, Some(wanted)).await?;
            page_of_account(app, def.id, Some(&account.id)).ok_or_else(|| {
                locked_tab_message(app, def.id, Some(&account.id)).unwrap_or_else(|| {
                    format!("{id} has no open tab in the account {}. /app {id} as {} opens it.", account.name, account.id)
                })
            })
        }
    }
}

/// The page of the tab `id`, whatever tab is on screen, or why there is none.
fn page_numbered(app: &AppHandle, id: u32) -> Result<Webview, String> {
    bring_back_for_work(app, id);
    with(app, |i| match i.tabs.iter().find(|t| t.id == id) {
        None => Err(format!("There is no tab {id}. /tab list gives the numbers.")),
        Some(tab) => tab.page().ok_or_else(|| tab.refusal().unwrap_or_else(|| format!("Tab {id} shows no page."))),
    })?
}

/// [`page_for`] for what reads nothing of the page, loading it again and `/tab ask`: also one that holds a value the person typed.
pub(crate) async fn page_for_typed(app: &AppHandle, target: Option<&str>) -> Result<Webview, String> {
    let refused = match page_for(app, target).await {
        Err(why) if why == crate::page_value::WITHHELD => why,
        other => return other,
    };
    let (word, account) = target.map_or((None, None), |word| {
        let (named, account) = split_account(word);
        (Some(named.to_lowercase()), account)
    });
    with(app, |i| {
        let named = |t: &&Tab| match word.as_deref() {
            None => t.id == i.active,
            Some(word) => word.parse() == Ok(t.id) || holds(t.app.as_deref(), t.account.as_deref(), &[word], account),
        };
        i.tabs.iter().filter(|t| crate::page_value::holds(t.id)).find(named).and_then(Tab::shown)
    })?
    .ok_or(refused)
}

pub(crate) const NO_PAGE: &str = "The active tab shows no page.";

/// The active tab's page, or why there is none: a locked account is said as locked, never as "no page" (BUGS
/// `B-lock-other-callers-say-no-page`).
pub(crate) fn active_page_or_why(app: &AppHandle) -> Result<Webview, String> {
    active_page(app).ok_or_else(|| no_active_page(app))
}

/// Why the active tab gives no page: the locked sentence when its account is locked, else [`NO_PAGE`].
pub(crate) fn no_active_page(app: &AppHandle) -> String {
    active_locked_message(app).unwrap_or_else(|| NO_PAGE.to_owned())
}

/// What a line is answered when the page took it and said nothing in the wait: its script is busy or hung (BUGS
/// B-hung-page-cannot-be-seen-or-reloaded: this case used to be reported as a line that is not valid JavaScript).
pub(crate) const NOT_ANSWERING: &str =
    "The page gave no answer in 5 s: its script is busy or hung, and the line may still have run (read the page before sending it again). /tab reload [@<app>] loads the page again.";

pub(crate) const RELOAD_USAGE: &str = "Use /tab reload, /tab reload @<app> or /tab reload @<number>.";

/// The application `/tab reload` names, when it names one: nothing is the active tab, `@<app>` or `@<app>:<account>` that tab.
fn reload_target(args: &str) -> Result<Option<&str>, String> {
    let word = args.trim();
    match word.strip_prefix('@') {
        Some(name) if !name.is_empty() && !name.contains(char::is_whitespace) => Ok(Some(name)),
        None if word.is_empty() => Ok(None),
        _ => Err(RELOAD_USAGE.to_owned()),
    }
}

/// `/tab reload [@<app>]`: the engine loads the page of the active tab, or of that application's tab, again. Asked of the
/// engine and not of the page, so a page whose script is hung is reloaded too.
#[tauri::command]
pub(crate) async fn tab_reload(target: String, app: AppHandle) -> Result<String, String> {
    let view = page_for_typed(&app, reload_target(&target)?).await?;
    reload(&view)?;
    Ok("Asked the engine to load the page again.".to_owned())
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn reload(view: &Webview) -> Result<(), String> {
    use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
    use windows::core::HSTRING;

    let (done, wait) = std::sync::mpsc::channel::<Result<(), String>>();
    view.with_webview(move |platform| {
        // SAFETY: runs on the interface thread that owns the controller, which `with_webview` hands out live.
        let asked = unsafe { platform.controller().CoreWebView2() }.and_then(|core| {
            // Seen 2026-12-22 on the local build: with the page's script in a 60 s loop, `Reload` alone waited behind it and
            // the page loaded again only when the loop ended. The script that is running is ended first; the engine takes
            // that as an interrupt, which a busy script cannot hold back. Its answer is not waited for.
            let ended = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_result, _json| Ok(())));
            // SAFETY: `core` is live on its own thread; the strings outlive the call and the engine keeps its own reference
            // to the handler.
            let _ = unsafe { core.CallDevToolsProtocolMethod(&HSTRING::from("Runtime.terminateExecution"), &HSTRING::from("{}"), &ended) };
            // SAFETY: as above.
            unsafe { core.Reload() }
        });
        let _ = done.send(asked.map_err(|e| e.message()));
    })
    .map_err(|e| e.to_string())?;
    wait.recv_timeout(std::time::Duration::from_secs(10)).map_err(|_| "The engine did not take the reload in 10 s.".to_owned())?
}

#[cfg(not(windows))]
fn reload(_view: &Webview) -> Result<(), String> {
    Err("Reloading a page from the engine is written for Windows only.".to_owned())
}

/// Runs one line in `view` and waits for it: `{"value": …}` or `{"error": "…"}`. Blocks; call it off the interface thread.
pub(crate) fn run_in(view: &Webview, expression: &str) -> Result<serde_json::Value, String> {
    let not_run = |e: String| {
        if e == crate::site_map::run::NO_ANSWER {
            NOT_ANSWERING.to_owned()
        } else {
            "The page did not run the line: it is not valid JavaScript, or the page refused it.".to_owned()
        }
    };
    let mut answer = crate::site_map::run::eval(view, &run_script(expression)).map_err(not_run)?;
    let until = std::time::Instant::now() + RUN_WAIT;
    while answer.get("pending").and_then(serde_json::Value::as_bool) == Some(true) {
        if std::time::Instant::now() > until {
            return Err(format!("The page's promise did not settle in {} s.", RUN_WAIT.as_secs()));
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
        answer = crate::site_map::run::eval(view, RUN_POLL)?;
    }
    Ok(answer)
}

/// The line wrapped so its value, or its promise's, or its error comes back as one JSON text.
fn run_script(expression: &str) -> String {
    format!(
        "(() => {{ const k = \"__casementRun\"; try {{ const v = (\n{expression}\n); \
         if (v && typeof v.then === \"function\") {{ window[k] = {{ pending: true }}; \
         v.then(x => {{ window[k] = {{ value: x === undefined ? null : x }}; }}, e => {{ window[k] = {{ error: String(e) }}; }}); \
         return JSON.stringify({{ pending: true }}); }} \
         return JSON.stringify({{ value: v === undefined ? null : v }}); }} \
         catch (e) {{ return JSON.stringify({{ error: String(e) }}); }} }})()"
    )
}

/// The refusal for the tab that holds the page webview `label`, when that tab is locked now or holds a value the person typed.
fn locked_page(app: &AppHandle, label: &str) -> Option<String> {
    let of = |t: &&Tab| t.view.as_ref().is_some_and(|view| view.label() == label);
    with(app, |i| i.tabs.iter().find(of).and_then(Tab::refusal)).ok().flatten()
}

/// One line of `/tab list`: `* 3 | Gmail | https://mail.google.com/mail/u/0/`, the star on the active tab.
fn list_line(id: u32, active: bool, title: &str, told: &str) -> String {
    format!("{} {id} | {title} | {told}", if active { "*" } else { " " })
}

/// `/tab list`: every open tab with its number, its application and the address its page is on, told as `/tab url` tells it. A
/// locked tab is named as locked and nothing of its page is said. It selects nothing and raises no window (BACKLOG B-153).
#[tauri::command]
pub(crate) async fn tab_list(app: AppHandle) -> Result<String, String> {
    let rows = with(&app, |i| {
        i.tabs
            .iter()
            .map(|t| {
                (
                    t.id,
                    t.id == i.active,
                    t.title.clone(),
                    t.closed,
                    t.peek(),
                    t.away.then(|| t.url.clone()),
                    t.rest(),
                    t.used.get().elapsed().as_secs() / 60,
                )
            })
            .collect::<Vec<_>>()
    })?;
    let lines: Vec<String> = rows
        .into_iter()
        .map(|(id, active, title, closed, page, away, rest, unused)| {
            let told = match page {
                _ if closed => "locked".to_owned(),
                None if away.is_some() => away
                    .as_deref()
                    .and_then(|url| Url::parse(url).ok())
                    .map_or_else(|| "address not known".to_owned(), |url| told_in(id, &url)),
                None => "no page".to_owned(),
                Some(page) => {
                    let told = page.url().map_or_else(|_| "address not known".to_owned(), |url| told_in(id, &url));
                    // Locked while its address was read: nothing of the page is said.
                    if closed_tab(&app, id) {
                        "locked".to_owned()
                    } else {
                        told
                    }
                }
            };
            let line = list_line(id, active, &title, &told);
            if active || closed || told == "no page" {
                line
            } else {
                format!("{line} | {rest}, unused for {unused} min")
            }
        })
        .collect();
    Ok(format!("Open tabs: {} (* is the active one). /tab text <number> reads one.\n{}", lines.len(), lines.join("\n")))
}

/// How many characters `/tab text` answers at a time.
const TEXT_PIECE: usize = 8000;
const TEXT_USAGE: &str = "Use /tab text [<number> | @<app>[:<account>]] [from <character>]. /tab list gives the numbers.";

/// The tab a `/tab text` line names.
#[derive(Debug, PartialEq)]
enum TextOf<'a> {
    Active,
    Tab(u32),
    App(&'a str),
}

/// What a `/tab text` line asks: the tab, and the character to start at (0 is the first).
fn text_request(args: &str) -> Result<(TextOf<'_>, usize), String> {
    let usage = || TEXT_USAGE.to_owned();
    let mut words = args.split_whitespace().peekable();
    let of = match words.peek().copied() {
        None => TextOf::Active,
        Some(word) if word.eq_ignore_ascii_case("from") => TextOf::Active,
        Some(word) => {
            words.next();
            match word.strip_prefix('@') {
                Some(name) if !name.is_empty() => TextOf::App(name),
                Some(_) => return Err(usage()),
                None => TextOf::Tab(word.parse().map_err(|_| usage())?),
            }
        }
    };
    let from = match words.next() {
        None => 0,
        Some(word) if word.eq_ignore_ascii_case("from") => words.next().and_then(|n| n.parse().ok()).ok_or_else(usage)?,
        Some(_) => return Err(usage()),
    };
    if words.next().is_some() {
        return Err(usage());
    }
    Ok((of, from))
}

/// A piece of a page's text and where it stands in the whole.
fn text_piece(from: usize, total: usize, text: &str) -> String {
    if total == 0 {
        return "The page shows no text.".to_owned();
    }
    if from >= total {
        return format!("The page's text has {total} characters; there is nothing from {from} on.");
    }
    let end = from.saturating_add(text.chars().count()).min(total);
    let left = total - end;
    let next = if left == 0 { "the end".to_owned() } else { format!("{left} left, go on with from {end}") };
    format!("Characters {from} to {end} of {total}, {next}.\n{text}")
}

/// `/tab text [<number> | @<app>] [from <character>]`: the text a page shows, [`TEXT_PIECE`] characters at a time, in the tab named
/// and without selecting it. Frames of other sites and what the page has not drawn are not in it; a page that changes between two
/// pieces moves its characters. A locked tab is refused (BACKLOG B-153).
#[tauri::command]
pub(crate) async fn tab_text(args: String, app: AppHandle) -> Result<String, String> {
    let (of, from) = text_request(&args)?;
    let view = match of {
        TextOf::Active => page_for(&app, None).await?,
        TextOf::App(name) => page_for(&app, Some(name)).await?,
        TextOf::Tab(id) => page_numbered(&app, id)?,
    };
    crate::awake::for_a_while(&view);
    let label = view.label().to_owned();
    let line = format!(
        "(() => {{ const t = Array.from(document.body ? document.body.innerText : \"\"); \
         return {{ total: t.length, text: t.slice({from}, {from} + {TEXT_PIECE}).join(\"\") }}; }})()"
    );
    let answer = tauri::async_runtime::spawn_blocking(move || run_in(&view, &line)).await.map_err(|e| e.to_string())??;
    // Locked while the page was read: what it gave is not told.
    if let Some(locked) = locked_page(&app, &label) {
        return Err(locked);
    }
    let value = &answer["value"];
    match (value["total"].as_u64().and_then(|n| usize::try_from(n).ok()), value["text"].as_str()) {
        (Some(total), Some(text)) => Ok(text_piece(from, total, text)),
        _ => Err("The page did not give its text.".to_owned()),
    }
}

#[cfg(test)]
mod tab_text_tests {
    use super::*;

    #[test]
    fn a_text_line_names_a_tab_and_where_to_start() {
        assert_eq!(text_request(""), Ok((TextOf::Active, 0)));
        assert_eq!(text_request("from 8000"), Ok((TextOf::Active, 8000)));
        assert_eq!(text_request("3"), Ok((TextOf::Tab(3), 0)));
        assert_eq!(text_request(" 3  FROM 16000 "), Ok((TextOf::Tab(3), 16000)));
        assert_eq!(text_request("@whatsapp:work from 1"), Ok((TextOf::App("whatsapp:work"), 1)));
        for wrong in ["@", "gmail", "-1", "3 4", "3 from", "3 from x", "3 from -1", "3 from 5 6", "99999999999"] {
            assert_eq!(text_request(wrong), Err(TEXT_USAGE.to_owned()), "{wrong}");
        }
    }

    #[test]
    fn a_piece_says_where_it_stands_and_where_to_go_on() {
        assert_eq!(text_piece(0, 0, ""), "The page shows no text.");
        assert_eq!(text_piece(0, 5, "ação!"), "Characters 0 to 5 of 5, the end.\nação!");
        assert_eq!(text_piece(2, 9, "abc"), "Characters 2 to 5 of 9, 4 left, go on with from 5.\nabc");
        assert_eq!(text_piece(4, 5, "z"), "Characters 4 to 5 of 5, the end.\nz");
        assert_eq!(text_piece(5, 5, ""), "The page's text has 5 characters; there is nothing from 5 on.");
    }

    #[test]
    fn the_active_tab_is_marked_in_the_list() {
        assert_eq!(list_line(3, true, "Gmail", "https://mail.google.com/"), "* 3 | Gmail | https://mail.google.com/");
        assert_eq!(list_line(12, false, "Nubank", "locked"), "  12 | Nubank | locked");
    }
}

#[tauri::command]
pub(crate) async fn tabs_list(app: AppHandle) -> Result<TabsView, String> {
    with(&app, |i| i.snapshot())
}

/// Whether a tab that holds `tab_app` in `tab_account` holds something other than `app` in `account`: another application, or
/// another account of the same one. A tab at Home (no application) holds nothing.
fn holds_another(tab_app: Option<&str>, tab_account: Option<&str>, app: &str, account: Option<&str>) -> bool {
    tab_app.is_some_and(|held| held != app || tab_account != account)
}

/// A new tab, selected: at Home, or a Browser tab at `address` (BUGS `B-tab-new-takes-no-address`). An address that is not
/// one is refused before a tab is made.
#[tauri::command]
pub(crate) async fn tab_new(address: Option<String>, by_line: Option<bool>, app: AppHandle) -> Result<u32, String> {
    let url = address.as_deref().map(crate::normalize).transpose()?;
    let id = with(&app, |i| {
        let id = i.fresh();
        i.tabs.push(Tab { by_line: by_line == Some(true), ..Tab::new(id) });
        i.active = id;
        id
    })?;
    changed(&app)?;
    match url {
        Some(url) => app_open("browser".to_owned(), Some(url.to_string()), None, app).await.map(|()| id),
        None => Ok(id),
    }
}

/// Why a line does not close a tab; `None` when it may.
fn kept_open(by_line: bool, on_screen: bool, busy: bool, locked: bool) -> Option<&'static str> {
    match (by_line, on_screen, busy || locked) {
        (false, ..) => Some("That tab was not opened with /tab new: only the person closes it."),
        (_, true, _) => Some("That tab is the one on screen: only the person closes it."),
        (_, _, true) => Some("That tab is locked or a job works in it."),
        _ => None,
    }
}

/// `/tab close <number>`: closes a tab that `/tab new` opened, never one of the person's (BUGS B-tabs-opened-by-a-line-stay).
#[tauri::command]
pub(crate) async fn tab_end(args: String, app: AppHandle) -> Result<String, String> {
    let word = args.trim();
    let id = word.strip_prefix('@').unwrap_or(word).parse::<u32>();
    let id =
        id.map_err(|_| "Use /tab close <number>. /tab new says the number of the tab it opens, and /tab list gives them all.".to_owned())?;
    let kept = with(&app, |i| {
        let active = i.active;
        i.tabs.iter().find(|t| t.id == id).map(|t| kept_open(t.by_line, t.id == active, t.busy.is_some(), t.closed))
    })?;
    match kept {
        None => Err(format!("There is no tab {id}. /tab list gives the numbers.")),
        Some(Some(why)) => Err(why.to_owned()),
        Some(None) => tab_close(id, app).await.map(|()| format!("Closed tab {id}.")),
    }
}

#[tauri::command]
pub(crate) async fn tab_select(id: u32, app: AppHandle) -> Result<(), String> {
    select(&app, id)
}

/// Makes tab `id` the active one, when it exists.
pub(crate) fn select(app: &AppHandle, id: u32) -> Result<(), String> {
    with(app, |i| {
        if i.tabs.iter().any(|t| t.id == id) {
            i.active = id;
        }
    })?;
    changed(app)
}

/// Closes a tab and its webview. The last tab is replaced by a fresh one at Home; closing the active tab selects its neighbour.
#[tauri::command]
pub(crate) async fn tab_close(id: u32, app: AppHandle) -> Result<(), String> {
    let began = std::time::Instant::now();
    let gone = with(&app, |i| {
        let at = i.tabs.iter().position(|t| t.id == id)?;
        let tab = i.tabs.remove(at);
        if i.tabs.is_empty() {
            let fresh = i.fresh();
            i.tabs.push(Tab::new(fresh));
            i.active = fresh;
        } else if i.active == id {
            i.active = i.tabs[at.min(i.tabs.len() - 1)].id;
        }
        Some(tab.view)
    })?;
    let Some(view) = gone else { return Ok(()) };
    // A script still running in the closed tab has no page any more.
    left(&app, id);
    // The closed tab holds no domain any more. Closing it ends no runtime: one that nothing holds now is asked to stop only when
    // its idle time is over, and a runtime that ends, however it ends, closes or blanks no tab (`supervisor/mod.rs`).
    if let Some(supervisor) = app.try_state::<crate::supervisor::Supervisor>() {
        supervisor.tab_shows(id, None);
    }
    if let Some(view) = view {
        // A `/diagnose act` recording that holds this tab says it closed.
        crate::diagnose::tab_closed(view.label());
        let _ = view.close();
    }
    // A close that takes long says which part did (docs/BUGS.md B-app-close-qwen-no-answer): the page, or the window after it.
    let page = began.elapsed();
    let shown = changed(&app);
    if began.elapsed() > std::time::Duration::from_secs(2) {
        eprintln!("tabs: page {id} took {} ms to close, the page {} ms of them", began.elapsed().as_millis(), page.as_millis());
    }
    shown
}

/// Closes the active instance of an application, or its most recently active tab when another app is selected, whatever
/// account that tab is in (`Inner::recent_any`): closing is about the application's tabs, not about one session.
#[tauri::command]
pub(crate) async fn app_close(id: String, app: AppHandle) -> Result<(), String> {
    let def = apps::find(&id).ok_or_else(|| format!("Unknown application: {id}"))?;
    let tab =
        with(&app, |inner| inner.recent_any(&[def.id]).first().map(|tab| tab.id))?.ok_or_else(|| format!("{} is not open.", def.name))?;
    tab_close(tab, app).await
}

/// Opens an application in the active tab. The browser shows its start page and makes its webview at the first navigation; a site
/// makes its webview now, on its start address, with the application's own profile. A webview of another profile is closed first.
///
/// `address`, when given, is where the application opens instead of its start: one navigation, not the start page and then
/// the address (2026-11-29, BUGS.md B-jobs-search-reverts: Job Search showed the search, then fell back to its start). A
/// site only goes to an address of its own site; the Browser goes anywhere.
///
/// `account`, when given, is the application's added account the tab opens in (an id or a name, `accounts.rs`): its own profile
/// folder, so its own session. None, or `default`, is the application's own profile, the session it always had. An added
/// account's folder is made empty.
#[tauri::command]
pub(crate) async fn app_open(id: String, address: Option<String>, account: Option<String>, app: AppHandle) -> Result<(), String> {
    let def = apps::find(&id).ok_or_else(|| format!("Unknown application: {id}"))?;
    let account = crate::accounts::resolve_for(&app, def.profile, account.as_deref()).await?;
    if def.kind == Kind::Browser && !account.is_default() {
        return Err("The Browser has no accounts: it opens any address in one session.".to_owned());
    }
    let (profile, account_id, account_name) = (
        account.profile.clone(),
        (!account.is_default()).then(|| account.id.clone()),
        (!account.is_default()).then(|| account.name.clone()),
    );
    let target = match address.as_deref().map(str::trim).filter(|a| !a.is_empty()) {
        Some(typed) => Some(crate::normalize(typed)?),
        None => None,
    };
    if let (Kind::Site, Some(url)) = (def.kind, &target) {
        if !of_app(def, url) {
            return Err(NOT_A_BROWSER.to_owned());
        }
    }
    let only_one = app
        .try_state::<crate::theme::Store>()
        .map(|store| {
            store.0.lock().map(|settings| settings.single_instance()).map_err(|_| "Preferences are unavailable right now.".to_owned())
        })
        .transpose()?
        .unwrap_or(false);
    if only_one && def.kind == Kind::Site {
        let existing = with(&app, |i| {
            let active = i.active;
            let id = i
                .tabs
                .iter()
                .filter(|tab| tab.app.as_deref() == Some(def.id) && tab.account == account_id)
                .max_by_key(|tab| (tab.id == active, tab.seen))
                .map(|tab| tab.id);
            if let Some(id) = id {
                i.active = id;
                i.stamp();
            }
            id
        })?;
        if existing.is_some() {
            changed(&app)?;
            return target.map_or(Ok(()), |url| open_url(&app, url));
        }
    }
    // The page of another application, or of another account, is not thrown away to make room: this one opens in a new tab
    // (BUGS B-app-open-replaces-tab: opening YouTube closed the ChatGPT chat the tab was on).
    // Asked with no address while the application already has a tab in that account, that tab is selected as it is: a second
    // tab at the start page would hide the page the first one is on.
    let selected = with(&app, |i| {
        let other = i.active_mut().is_some_and(|t| holds_another(t.app.as_deref(), t.account.as_deref(), def.id, account_id.as_deref()));
        if !other {
            return false;
        }
        let existing = target
            .is_none()
            .then(|| {
                i.tabs.iter().filter(|t| t.app.as_deref() == Some(def.id) && t.account == account_id).max_by_key(|t| t.seen).map(|t| t.id)
            })
            .flatten();
        match existing {
            Some(id) => {
                i.active = id;
                i.stamp();
                true
            }
            None => {
                let id = i.fresh();
                i.tabs.push(Tab::new(id));
                i.active = id;
                false
            }
        }
    })?;
    if selected {
        return changed(&app);
    }
    // A webview of the same profile is kept; one of another profile is taken out of the tab, to be closed below.
    let (tab, keep, stale) = with(&app, |i| {
        i.active_mut().map(|t| {
            if t.profile.as_deref() == Some(profile.as_str()) {
                (t.id, t.view.clone(), None)
            } else {
                (t.id, None, t.view.take())
            }
        })
    })?
    .ok_or_else(|| UNAVAILABLE.to_owned())?;
    if let Some(stale) = stale {
        left(&app, tab);
        let _ = stale.close();
    }
    let opened = match (def.kind, def.start) {
        (Kind::Site, Some(start)) => {
            let url = match target.clone() {
                Some(url) => url,
                None => Url::parse(start).map_err(|e| e.to_string())?,
            };
            match keep {
                Some(view) => {
                    view.navigate(url).map_err(|e| e.to_string())?;
                    Some(view)
                }
                None => Some(create_view(&app, tab, &profile, url, TABS)?),
            }
        }
        _ => keep,
    };
    let shown = with(&app, |i| match i.tabs.iter_mut().find(|t| t.id == tab) {
        Some(t) => {
            t.app = Some(def.id.to_owned());
            t.profile = Some(profile.clone());
            t.account = account_id.clone();
            t.account_name = account_name.clone();
            t.view = opened;
            (t.away, t.comes_back) = (false, false);
            t.asleep.set(false);
            t.start = def.kind == Kind::Browser;
            t.url = match (def.kind, &target) {
                (Kind::Site, Some(url)) => url.to_string(),
                _ => def.start.map_or_else(|| t.url.clone(), str::to_owned),
            };
            t.retitle();
            true
        }
        // The tab was closed while the application opened.
        None => false,
    })?;
    // Only now, with the tab showing the application, does the tab hold the application's domain and no other. The
    // domain's runtime starts beside the tab, on its own thread: the tab is open whether or not it does
    // (`supervisor/mod.rs`). A tab that failed to open the application, or that is gone, holds nothing new.
    if shown {
        if def.kind == Kind::Site {
            crate::app_state::note_opened(&app, def.id);
        }
        if let Some(supervisor) = app.try_state::<crate::supervisor::Supervisor>() {
            supervisor.tab_shows(tab, def.domain);
        }
    }
    changed(&app)?;
    // The Browser has no start address: its page is made at the first navigation, the address's.
    match (def.kind, target) {
        (Kind::Browser, Some(url)) if shown => open_url(&app, url),
        _ => Ok(()),
    }
}

/// The Browser tab's own way back to its start page (the page webview stays, with its history, and has no area meanwhile).
#[tauri::command]
pub(crate) async fn browser_start(app: AppHandle) -> Result<(), String> {
    let done = with(&app, |i| match i.active_mut() {
        Some(t) if t.kind() == TabKind::Browser => {
            t.start = true;
            true
        }
        _ => false,
    })?;
    if !done {
        return Err(NOT_A_BROWSER.to_owned());
    }
    changed(&app)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_told_without_the_values_a_secret_could_be_in() {
        let told = |text: &str| told_address(&Url::parse(text).expect("an address"));
        assert_eq!(told("https://vagas.example/job?id=123&lang=pt"), "https://vagas.example/job?id=123&lang=pt");
        assert_eq!(told("https://id.example/login?token=abc&continue=x"), "https://id.example/login?token=<3 characters>&continue=x");
        assert_eq!(told("https://id.example/cb?access_token=a1b2c3"), "https://id.example/cb?access_token=<6 characters>");
        // 32 characters are told, 33 are not.
        let (edge, past) = ("a".repeat(32), "a".repeat(33));
        assert_eq!(told(&format!("https://a.example/?q={edge}")), format!("https://a.example/?q={edge}"));
        assert_eq!(told(&format!("https://a.example/?q={past}")), "https://a.example/?q=<33 characters>");
        assert_eq!(told("https://user:pw@a.example/p?flag"), "https://a.example/p?flag");
        assert_eq!(told("https://a.example/p#section-2"), "https://a.example/p#section-2");
        assert_eq!(told("https://a.example/p#access_token=abc&x=1"), "https://a.example/p#<20 characters>");
        assert_eq!(told("https://a.example/p"), "https://a.example/p");
        // a kept value stays encoded, so what is told is still an address
        assert_eq!(told("https://a.example/s?q=rust+programming&sp=Eg%3D%3D"), "https://a.example/s?q=rust+programming&sp=Eg%3D%3D");
    }

    #[test]
    fn a_tab_holds_another_page_only_when_its_application_or_its_account_differs() {
        assert!(!holds_another(None, None, "youtube", None), "a tab at Home is used");
        assert!(!holds_another(Some("youtube"), None, "youtube", None), "the same application navigates its own tab");
        assert!(holds_another(Some("chatgpt"), None, "youtube", None), "another application keeps its tab");
        assert!(holds_another(Some("gmail"), None, "gmail", Some("work")), "another account keeps its tab");
        assert!(holds_another(Some("gmail"), Some("work"), "gmail", None));
        assert!(!holds_another(Some("gmail"), Some("work"), "gmail", Some("work")));
    }

    #[test]
    fn reload_names_the_active_tab_or_one_application() {
        assert_eq!(reload_target(""), Ok(None));
        assert_eq!(reload_target("  "), Ok(None));
        assert_eq!(reload_target("@chatgpt"), Ok(Some("chatgpt")));
        assert_eq!(reload_target(" @whatsapp:work "), Ok(Some("whatsapp:work")));
        assert_eq!(reload_target("@"), Err(RELOAD_USAGE.to_owned()));
        assert_eq!(reload_target("chatgpt"), Err(RELOAD_USAGE.to_owned()));
        assert_eq!(reload_target("@chatgpt now"), Err(RELOAD_USAGE.to_owned()));
    }

    /// docs/designs/packs-and-page-scripts.md, R-10 step 6 and A-6: the active tab first, else the one active most recently.
    /// The test holds no `Tab`: a tab owns a webview handle, and its drop pulls the window system into the test binary.
    #[test]
    fn the_tabs_of_an_application_come_the_active_one_first_then_the_most_recently_active() {
        // (id, last seen, application): tab 1 was active first, then 4, then 2, then 3.
        let tabs = [
            (1, 1, Some("jobs"), None),
            (2, 3, Some("jobs"), None),
            (3, 4, Some("linkedin"), None),
            (4, 2, Some("jobs"), None),
            (5, 0, None, None),
        ];
        let order = |active: u32, applications: &[&str]| recent_order(active, tabs.iter().copied(), applications, false);
        // Tab 3 is active and is not Job Search: of the three that are, the one active last comes first.
        assert_eq!(order(3, &["jobs"]), [2, 4, 1]);
        assert_eq!(order(1, &["jobs"]), [1, 2, 4], "the active tab first, whatever its stamp");
        assert_eq!(order(1, &["jobs", "linkedin"]), [1, 3, 2, 4]);
        assert!(order(3, &["browser"]).is_empty());
        assert!(order(5, &[]).is_empty(), "a tab at Home is no application's");
    }

    /// Several accounts of one application (B-111): a lookup that means "the application" sees only its default account's tabs,
    /// the active tab in an added account included; closing sees them all.
    #[test]
    fn a_default_account_lookup_ignores_a_tab_in_an_added_account() {
        // (id, last seen, application, added account): tab 3 is the active one and the most recent, in Teams' "work" account.
        let tabs = [
            (1, 1, Some("teams"), None),
            (2, 2, Some("teams"), Some("work")),
            (3, 5, Some("teams"), Some("work")),
            (4, 3, Some("teams"), None),
        ];
        assert_eq!(recent_order(3, tabs.iter().copied(), &["teams"], false), [4, 1], "the default account's tabs only");
        assert_eq!(recent_order(3, tabs.iter().copied(), &["teams"], true), [3, 4, 2, 1], "every account's, for closing");
        let only_added = [(2, 2, Some("teams"), Some("work"))];
        assert!(recent_order(2, only_added.iter().copied(), &["teams"], false).is_empty(), "no default tab: the application is not open");
    }

    #[test]
    fn a_page_is_asked_for_by_application_and_account_and_none_means_the_default_account() {
        assert!(holds(Some("teams"), None, &["teams"], None));
        assert!(!holds(Some("teams"), Some("work"), &["teams"], None), "a default lookup is not handed an added account");
        assert!(holds(Some("teams"), Some("work"), &["teams"], Some("work")));
        assert!(!holds(Some("teams"), None, &["teams"], Some("work")));
        assert!(!holds(Some("teams"), Some("home"), &["teams"], Some("work")));
        assert!(!holds(Some("slack"), None, &["teams"], None) && !holds(None, None, &["teams"], None));
    }

    /// B-111 S3: `Tab::page` answers through `page_shown`, so a closed tab yields no page whatever its kind or start page. The test
    /// holds no `Tab` and makes no webview (a tab owns a webview handle and its drop pulls the window system into the test binary).
    #[test]
    fn a_closed_tab_has_no_page_and_an_open_one_has_it_unless_the_browsers_start_page_covers_it() {
        assert!(page_shown(TabKind::Site, false, false));
        assert!(!page_shown(TabKind::Site, false, true), "a locked site tab shows no page");
        assert!(!page_shown(TabKind::Site, true, true));
        assert!(!page_shown(TabKind::Browser, true, false), "the start page still covers the browser's page");
        assert!(page_shown(TabKind::Browser, false, false));
        assert!(!page_shown(TabKind::Browser, false, true));
        assert!(page_shown(TabKind::Home, false, false), "Home has no webview to ask for, the answer is about the rule only");
    }

    #[test]
    fn a_locked_tab_is_titled_with_only_its_application_and_account_and_refusals_say_it_is_locked() {
        assert_eq!(locked_title(Some("whatsapp"), Some("Work")), "WhatsApp · Work");
        assert_eq!(locked_title(Some("whatsapp"), None), "WhatsApp · Default", "the default account has no name in the tab");
        assert_eq!(locked_title(None, None), "Locked");
        assert_eq!(locked_title(Some("no-such-app"), Some("x")), "Locked");
        assert_eq!(locked_message(Some("whatsapp")), "WhatsApp is locked. Unlock it in its tab.");
        assert_eq!(locked_message(None), "This application is locked. Unlock it in its tab.");
    }

    #[test]
    fn a_site_tab_in_an_added_account_is_titled_with_the_accounts_name() {
        assert_eq!(site_title("WhatsApp", None), "WhatsApp");
        assert_eq!(site_title("WhatsApp", Some("Work")), "WhatsApp · Work");
    }

    #[test]
    fn a_run_target_may_name_an_account_after_a_colon() {
        assert_eq!(target_of("@whatsapp:work 1+1"), (Some("whatsapp:work"), "1+1"));
        assert_eq!(split_account("whatsapp:work"), ("whatsapp", Some("work")));
        assert_eq!(split_account("whatsapp"), ("whatsapp", None));
        assert_eq!(split_account("whatsapp:"), ("whatsapp", Some("")), "an empty account is the caller's to refuse");
        assert_eq!(split_account("whatsapp:a:b"), ("whatsapp", Some("a:b")), "only the first colon splits");
        assert_eq!(split_account(":work"), ("", Some("work")));
        assert_eq!(
            target_of("@whatsapp:Corporate Team document.title"),
            (Some("whatsapp:Corporate"), "Team document.title"),
            "a name with a space is not a target; use its id"
        );
    }

    #[test]
    fn only_the_browser_s_own_new_tab_page_is_refused() {
        for refused in ["chrome://newtab/", "chrome://new-tab-page", "chrome-search://local-ntp/local-ntp.html"] {
            assert!(native_new_tab(&Url::parse(refused).unwrap()), "{refused}");
        }
        for kept in [
            "chrome://settings/",
            "chrome-search://most-visited/title.html",
            "chrome-extension://npbjhobkibekbklkghlhfhieggcggpdb/new_tab_page.html?rovoNtp=true",
            "https://newtab/",
            "https://local-ntp/local-ntp.html",
        ] {
            assert!(!native_new_tab(&Url::parse(kept).unwrap()), "{kept}");
        }
    }

    /// R-15: the start of a navigation ends a pending run; its end changes nothing.
    #[test]
    fn only_the_start_of_a_navigation_ends_a_tab_s_pending_run() {
        assert!(leaves(PageLoadEvent::Started));
        assert!(!leaves(PageLoadEvent::Finished));
    }

    /// BUGS `B-tabs-opened-by-a-line-stay`: a line closes only what a line opened, and never the tab the person has in front.
    #[test]
    fn a_line_closes_only_a_tab_a_line_opened_that_nobody_is_in() {
        assert_eq!(kept_open(true, false, false, false), None);
        for (by_line, on_screen, busy, locked) in
            [(false, false, false, false), (true, true, false, false), (true, false, true, false), (true, false, false, true)]
        {
            assert!(kept_open(by_line, on_screen, busy, locked).is_some(), "{by_line} {on_screen} {busy} {locked}");
        }
    }

    /// `/tab run`: the line is placed as written (a page that forbids `eval` still runs it) between its own lines, so a trailing
    /// comment cannot swallow the wrapper, and a quote in it needs no escaping.
    #[test]
    fn a_line_runs_in_the_page_as_written_and_comes_back_as_json() {
        let s = run_script("fetch(\"/rest/api/3/myself\").then(r => r.status) // who");
        assert!(s.contains("(\nfetch(\"/rest/api/3/myself\").then(r => r.status) // who\n)"), "{s}");
        assert!(!s.contains("eval("), "{s}");
        assert!(s.starts_with("(() => {") && s.ends_with("})()"), "{s}");
    }

    /// `/tab run @<app> <line>`: the application is the word after the `@`, and the line what follows the white space after it.
    #[test]
    fn a_line_that_starts_with_an_at_sign_is_aimed_at_that_application() {
        assert_eq!(target_of("@instagram 1+1"), (Some("instagram"), "1+1"));
        assert_eq!(target_of("@google-chat document.title"), (Some("google-chat"), "document.title"));
        assert_eq!(target_of("  @instagram \t 1+1"), (Some("instagram"), "1+1"), "white space before and after the word");
        assert_eq!(target_of("@instagram\n(async () => 1)()\n// done"), (Some("instagram"), "(async () => 1)()\n// done"));
        assert_eq!(target_of("@instagram 1+1  \n"), (Some("instagram"), "1+1  \n"), "the end of the line is left as it was");
        assert_eq!(target_of("@Instagram 1+1"), (Some("Instagram"), "1+1"), "the case is the caller's to fold");
        assert_eq!(target_of("@instagram a @ b"), (Some("instagram"), "a @ b"), "only the first `@` names a target");
    }

    #[test]
    fn a_line_with_no_leading_at_sign_has_no_target_and_comes_back_whole() {
        for line in ["1+1", "  1+1", "a@b", "x = '@instagram 1'", "document.title // @instagram", ""] {
            assert_eq!(target_of(line), (None, line));
        }
    }

    #[test]
    fn an_at_sign_with_no_application_or_no_line_leaves_that_part_empty() {
        assert_eq!(target_of("@instagram"), (Some("instagram"), ""));
        assert_eq!(target_of("@instagram   "), (Some("instagram"), ""));
        assert_eq!(target_of("@"), (Some(""), ""));
        assert_eq!(target_of("@ 1+1"), (Some(""), "1+1"));
    }

    /// B-jobs-search-reverts: a site's tab opens at an address of its own site (a subdomain too, `www.` aside), never at
    /// another site's, nor at one whose host only ends with the same letters.
    #[test]
    fn an_application_opens_only_at_an_address_of_its_own_site() {
        let at = |s: &str| Url::parse(s).expect("an address");
        let jobs = "https://www.linkedin.com/jobs/";
        assert!(same_site(jobs, &at("https://www.linkedin.com/jobs/search/?keywords=B3&f_TPR=r604800")));
        assert!(same_site(jobs, &at("https://linkedin.com/feed/")));
        assert!(same_site(jobs, &at("https://br.linkedin.com/company/b3-s-a")));
        assert!(!same_site(jobs, &at("https://example.org/")));
        assert!(!same_site(jobs, &at("https://notlinkedin.com/")));
        assert!(!same_site(jobs, &at("about:blank")));
        assert!(!same_site("not an address", &at("https://www.linkedin.com/")));
        // Jira: the account signs up on www.atlassian.com, signs in on id.atlassian.com, and keeps its sites on <name>.atlassian.net
        let jira = apps::find("jira").expect("jira");
        for there in [
            "https://start.atlassian.com/",
            "https://www.atlassian.com/software/jira/free",
            "https://id.atlassian.com/signup",
            "https://inovacc.atlassian.net/jira",
        ] {
            assert!(of_app(jira, &at(there)), "{there}");
        }
        assert!(!of_app(jira, &at("https://notatlassian.net/")) && !of_app(jira, &at("https://www.linkedin.com/")));
        // Google: each app keeps to its own host and Google's sign-in page, not to another Google app
        let chat = apps::find("google-chat").expect("google-chat");
        let calendar = apps::find("google-calendar").expect("google-calendar");
        assert!(of_app(chat, &at("https://chat.google.com/u/0/app/home")) && of_app(chat, &at("https://accounts.google.com/v3/signin")));
        assert!(of_app(calendar, &at("https://calendar.google.com/calendar/u/0/r")) && !of_app(calendar, &at("https://chat.google.com/")));
        assert!(of_app(apps::find("gmail").expect("gmail"), &at("https://accounts.google.com/")));
        assert_eq!((chat.profile, calendar.profile), ("gmail", "gmail"), "one Google sign-in serves the three");
        // an application with no other site keeps to its own
        assert!(!of_app(apps::find("linkedin").expect("linkedin"), &at("https://www.atlassian.com/")));
    }

    #[test]
    fn a_new_window_stays_in_the_tab_for_reference_shell_s_own_and_sign_in_hosts_and_leaves_for_any_other() {
        let at = |s: &str| Url::parse(s).expect("an address");
        let teams = apps::find("teams").expect("teams");
        for stays in [
            "https://teams.live.com/v2/",
            "https://teams.cloud.microsoft/",
            "https://login.microsoftonline.com/common/oauth2/authorize",
            "https://login.live.com/",
        ] {
            assert!(of_app(teams, &at(stays)), "{stays}");
        }
        for leaves in
            ["https://evilteams.live.com/", "https://teams.live.com.evil.example/", "https://example.org/", "mailto:a@example.test"]
        {
            assert!(!of_app(teams, &at(leaves)), "{leaves}");
        }
        let slack = apps::find("slack").expect("slack");
        assert!(of_app(slack, &at("https://acme.slack.com/")) && of_app(slack, &at("https://acme.okta.com/")));
        assert!(!of_app(slack, &at("https://notslack.com/")));
        assert!(of_app(apps::find("facebook").expect("facebook"), &at("https://www.messenger.com/t/1")));
    }
}

/// `/tab allow camera|microphone` (operator, 2026-12-16: a school's enrollment page in the Browser asked for the camera to take
/// the student's photo and the Browser, which grants nothing, refused it). The person, with the Browser tab on the site, allows
/// that one host the camera or the microphone; the grant is kept in the settings as `browser:<host>` and read by
/// `watchers::answer`, for the top page of that host only. Nothing else is granted, and no other site gains anything.
#[tauri::command]
pub(crate) async fn tab_allow(media: String, app: AppHandle) -> Result<String, String> {
    let media = media.trim().to_lowercase();
    let word = match media.as_str() {
        "camera" | "câmera" | "cámara" | "camara" => "camera",
        "microphone" | "microfone" | "micrófono" | "microfono" => "microphone",
        _ => return Err("Use /tab allow camera or /tab allow microphone, with the Browser tab on the site.".to_owned()),
    };
    let page = browser_page(&app)?.ok_or("The Browser tab shows no page.")?;
    let url = page.url().map_err(|_| "The page's address is unavailable.")?;
    let host = url.host_str().filter(|_| url.scheme() == "https").ok_or("Only an https page can be allowed.")?.to_owned();
    let store = app.try_state::<crate::theme::Store>().ok_or("The settings are unavailable.")?;
    let mut settings = store.0.lock().map_err(|_| "The settings are unavailable right now.")?;
    settings.set_site_capability(&crate::watchers::browser_grant_key(&host), word, true)?;
    Ok(format!("The Browser now lets {host} use the {word}. Reload the page so it asks again."))
}
