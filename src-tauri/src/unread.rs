//! Unread per tab, the total in the tray and a toast for what a tab announces (docs/BACKLOG.md B-110, slices 5 and 6), brought from
//! the reference shell, which this file follows where Casement is the same and names where it is not ("flag, don't fake").
//!
//! What is brought, with where each rule lives in the reference shell (its own repository):
//! - **The count is read from the page title** when the engine reports a new one (`on_document_title_changed`), never by polling:
//!   `src-tauri/src/host.rs:1925-1933`. The title is parsed by [`count_from_title`] (`host.rs:1631-1663`, its tests `:3429-3468`) and
//!   dropped: it is in no event, no log and no state.
//! - **A rise is news; a baseline is not.** [`SlotCount`] is the reference shell's `notify.rs:56-141`: the first count a page shows is the baseline
//!   (unread messages already there at the start are not announced), a count above the last one told about raises one toast with the
//!   number that is new, a count at or below it only lowers the baseline, at most one toast per tab in [`RATE_LIMIT`] (10 s,
//!   `notify.rs:50`), the rises in between joined into one later toast, and looking at the tab makes its count old news.
//! - **A tab whose page announces by itself is not announced twice.** Once a page showed a notification of its own, its count rises
//!   raise no toast (`notify.rs:402`, `:727-734`).
//! - **The total** is the sum of the tabs' counts, in the tray's tooltip (`tray.rs:49-52`, `:115-127`) and on the taskbar button as an
//!   overlay disc (`notify.rs:866-883`, drawn by [`crate::badge`]); a tab's count is a badge on the tab (`src/tabs.ts`).
//!
//! What differs from the reference shell, and why:
//! - **No accounts, profiles, mute or per-account silence.** the reference shell's `silent` (`notify.rs:151`) also reads a global mute, a profile's
//!   notifications switch and an account's silence; Casement has none of those settings, so a toast is quiet only when the person is
//!   looking at that tab ([`attended`], the reference shell's `notify.rs:144`). Each is a row in docs/BUGS.md.
//! - **The unit is the tab,** not the slot: two tabs of one application (two accounts, `accounts.rs`) each have a count and the total
//!   sums every tab once. the reference shell's `totals` (`notify.rs:200`) sums slots.
//! - **A locked tab shows nothing** (the reference shell has no lock; Casement's is `lock.rs`): its count is kept so it is there when the tab is
//!   unlocked, but it is not in the tab's badge, not in the total, and its toast says only `<Application> · <account>` and
//!   `New activity`, never a number, a title or a body ([`count_toast`], [`page_toast`]).
//! - **English only:** Casement has no language setting, so the texts are fixed (the reference shell's `language.rs:137-158` has three).
//! - **A count is not capped by the title parser** (the reference shell's `unwrap_or(u32::MAX)`, kept); the total saturates at `u32::MAX`
//!   ([`total`]) instead of overflowing.
//! - **Slack and Outlook** (`"unread": "page"`) read no count: they need the reference shell's injector (`page_unread.rs`), which Casement has not.

use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};

/// At most one toast per tab in this time (the reference shell `notify.rs:50`).
pub(crate) const RATE_LIMIT: Duration = Duration::from_secs(10);

/// How long a lower count must stand before it becomes the baseline. Not the reference shell's (it lowers the baseline at once, `notify.rs:56-141`):
/// in Casement a job loads a tab's page again and again (Instagram's saved posts, one page per post), each load shows the title
/// without a count and then with the same count, and every return was announced as that many new
/// (`docs/BUGS.md` `B-unread-toast-repeats-on-every-page-load`, seen live 2026-12-09).
pub(crate) const FALL_SETTLE: Duration = Duration::from_secs(30);

/// The most characters of a page's own title and body a toast carries: a notification's text is a line or two, and the XML of a toast
/// is not a place for a page that sends a megabyte. (Not the reference shell's: it passes the text whole.)
const MAX_TITLE_CHARS: usize = 120;
const MAX_BODY_CHARS: usize = 300;

/// The unread count a page title carries, or 0: a leading `(3)` or `(99+)` (WhatsApp, Teams, Discord, Instagram, Facebook, LinkedIn)
/// or Gmail's inbox, `Inbox (12)`, named in the account's language. A count may be grouped by thousands, `7,240`, `7.240` or `7 240`.
/// A page that puts its count elsewhere reads as 0. the reference shell's `unread_count` (`host.rs:1631-1663`), line for line; a number past
/// `u32::MAX` reads as `u32::MAX` there and here.
pub(crate) fn count_from_title(title: &str) -> u32 {
    /// Gmail's inbox, as English, Spanish and Portuguese accounts title it.
    const INBOXES: [&str; 3] = ["Inbox (", "Recibidos (", "Caixa de entrada ("];
    fn leading(after_paren: &str) -> Option<u32> {
        let end = after_paren
            .find(|c: char| !(c.is_ascii_digit() || matches!(c, ',' | '.' | ' ' | '\u{a0}' | '\u{202f}')))
            .unwrap_or(after_paren.len());
        let (number, tail) = after_paren.split_at(end);
        let closed = tail.starts_with(')') || tail.starts_with("+)");
        // The first group is 1 to 3 digits (any length when ungrouped), every later group exactly 3.
        let mut groups = number.split([',', '.', ' ', '\u{a0}', '\u{202f}']);
        let first = groups.next().unwrap_or_default();
        let rest: Vec<&str> = groups.collect();
        let grouped = rest.iter().all(|g| g.len() == 3 && g.bytes().all(|b| b.is_ascii_digit()));
        let first_ok = !first.is_empty() && (rest.is_empty() || first.len() <= 3);
        if !closed || !first_ok || !grouped {
            return None;
        }
        let digits: String = number.chars().filter(char::is_ascii_digit).collect();
        Some(digits.parse().unwrap_or(u32::MAX))
    }
    let title = title.trim_start();
    title
        .strip_prefix('(')
        .and_then(leading)
        .or_else(|| INBOXES.iter().find_map(|inbox| title.find(inbox).and_then(|at| leading(&title[at + inbox.len()..]))))
        .unwrap_or(0)
}

/// The sum of the tabs' counts, saturating at `u32::MAX` (a count the title parser read as `u32::MAX` must not overflow the sum).
pub(crate) fn total(counts: impl IntoIterator<Item = u32>) -> u32 {
    counts.into_iter().try_fold(0u32, u32::checked_add).unwrap_or(u32::MAX)
}

/// The tray's tooltip for `total` unread: the product's name, and the count when there is one (the reference shell `language.rs:137-147`, English).
pub(crate) fn tooltip(total: u32) -> String {
    match total {
        0 => "Casement".to_owned(),
        n => format!("Casement \u{2014} {n} unread"),
    }
}

/// What a count looks like on a tab or the taskbar: nothing for 0, the number up to 99, `99+` above (the reference shell `src/notify.ts:45`,
/// `notify.rs:311-318`).
pub(crate) fn badge_label(count: u32) -> String {
    match count {
        0 => String::new(),
        1..=99 => count.to_string(),
        _ => "99+".to_owned(),
    }
}

/// What one count update asks for (the reference shell `notify.rs:56-64`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    /// Nothing to say.
    Quiet,
    /// Raise a toast: `new` unread since the last one.
    Notify { new: u32 },
    /// A rise is waiting for the rate limit: look again after this long (once per wait).
    Later(Duration),
}

/// What is known of one tab's unread count, and what the person has been told of it (the reference shell `notify.rs:66-141`).
#[derive(Debug, Clone, Default)]
pub(crate) struct SlotCount {
    /// The last count the page showed.
    seen: u32,
    /// The count already told about, or seen by the person; a rise above it is news.
    told: u32,
    /// When the last toast went out.
    last_sent: Option<Instant>,
    /// Whether a [`Step::Later`] is already out, so a second one is not asked for.
    waiting: bool,
    /// Whether the page has reported a count yet; the first is the baseline and raises nothing.
    primed: bool,
    /// A count below the baseline that is not believed yet: the count, and when the fall began ([`FALL_SETTLE`]).
    fell: Option<(u32, Instant)>,
}

impl SlotCount {
    /// The count the page last showed.
    pub(crate) fn seen(&self) -> u32 {
        self.seen
    }

    /// The page now shows `count`. `silent` is true when nothing is to be raised (the person is looking at the tab): the baseline
    /// moves to the count and nothing is asked for.
    pub(crate) fn observe(&mut self, count: u32, silent: bool, now: Instant) -> Step {
        self.seen = count;
        if !self.primed {
            self.primed = true;
            self.told = count;
            return Step::Quiet;
        }
        if silent {
            self.told = count;
            self.fell = None;
            return Step::Quiet;
        }
        self.settle(now);
        if count < self.told {
            // A fall is not believed at once: a page that loads again shows no count and then the same count
            // (`B-unread-toast-repeats-on-every-page-load`). The time of the first fall is kept; the count is the latest one.
            let since = self.fell.map_or(now, |(_, since)| since);
            self.fell = Some((count, since));
        } else {
            self.fell = None;
        }
        self.decide(now)
    }

    /// The wait a [`Step::Later`] asked for is over.
    pub(crate) fn flush(&mut self, silent: bool, now: Instant) -> Step {
        self.waiting = false;
        if silent {
            self.told = self.seen;
            self.fell = None;
            return Step::Quiet;
        }
        self.settle(now);
        self.decide(now)
    }

    /// The person looked at the tab: what it shows is no longer news.
    pub(crate) fn attend(&mut self) {
        self.told = self.seen;
        self.fell = None;
    }

    /// A fall that has stood for [`FALL_SETTLE`] becomes the baseline.
    fn settle(&mut self, now: Instant) {
        if let Some((low, since)) = self.fell {
            if now.saturating_duration_since(since) >= FALL_SETTLE {
                self.told = low;
                self.fell = None;
            }
        }
    }

    fn decide(&mut self, now: Instant) -> Step {
        if self.seen <= self.told {
            return Step::Quiet;
        }
        if let Some(sent) = self.last_sent {
            let since = now.saturating_duration_since(sent);
            if since < RATE_LIMIT {
                if self.waiting {
                    return Step::Quiet;
                }
                self.waiting = true;
                return Step::Later(RATE_LIMIT - since);
            }
        }
        // `seen > told` was checked above, so the difference cannot underflow; `checked_sub` keeps that a fact and not a hope.
        let Some(new) = self.seen.checked_sub(self.told) else { return Step::Quiet };
        self.told = self.seen;
        self.last_sent = Some(now);
        Step::Notify { new }
    }
}

/// Whether the person is looking at tab `tab`: it is the active one and the main window is visible and focused (the reference shell `notify.rs:144`).
pub(crate) fn attended(active: u32, tab: u32, window_in_front: bool) -> bool {
    window_in_front && active == tab
}

/// Whether a page's own notification is shown as a toast: not when the person is looking at that tab. (the reference shell's `silent` also reads a
/// mute and per-profile switches, `notify.rs:151`; Casement has none, see the file's header.)
pub(crate) fn shows_page_notification(attended: bool) -> bool {
    !attended
}

/// Whether a count rise is shown as a toast: not when the person is looking at the tab, and not when the tab's page announces by
/// itself (`page_notifying`), so one message is never announced twice (the reference shell `notify.rs:727`).
pub(crate) fn shows_count_toast(page_notifying: bool) -> bool {
    !page_notifying
}

/// The three lines of a toast: the title, the body and, for a page's own notification, the line that says which account it came from
/// (Windows' attribution line, the reference shell `toast.rs:120`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ToastText {
    pub title: String,
    pub body: String,
    pub attribution: Option<String>,
}

/// The account's line: `<Application>`, then ` · ` and the account's name when the tab is in an added account (the tab's own title,
/// `tabs::site_title`); a locked tab's is `<Application> · <account>` with the default account named (`tabs::locked_title`).
fn who(app_name: &str, account_name: Option<&str>, locked: bool) -> String {
    match (account_name, locked) {
        (Some(name), _) => format!("{app_name} \u{b7} {name}"),
        (None, true) => format!("{app_name} \u{b7} {}", crate::accounts::DEFAULT_NAME),
        (None, false) => app_name.to_owned(),
    }
}

/// The toast for a count that rose: `<Application> · <account>` and `N new` (the reference shell `notify.rs:177-189`); a locked tab says only that
/// there is activity, with no number.
pub(crate) fn count_toast(app_name: &str, account_name: Option<&str>, new: u32, locked: bool) -> ToastText {
    ToastText {
        title: who(app_name, account_name, locked),
        body: if locked { "New activity".to_owned() } else { format!("{new} new") },
        attribution: None,
    }
}

/// The toast for a notification the page showed (`new Notification(title, {body})`, the reference shell `notify.rs:474-548`): the page's title
/// and body, the account in the attribution line. A locked tab's carries none of the page's text. The text is the person's: it is
/// shown and stored nowhere.
pub(crate) fn page_toast(app_name: &str, account_name: Option<&str>, page_title: &str, page_body: &str, locked: bool) -> ToastText {
    if locked {
        return ToastText { title: who(app_name, account_name, true), body: "New activity".to_owned(), attribution: None };
    }
    let account = who(app_name, account_name, false);
    let title = clip(page_title.trim(), MAX_TITLE_CHARS);
    ToastText {
        title: if title.is_empty() { app_name.to_owned() } else { title },
        body: clip(page_body.trim(), MAX_BODY_CHARS),
        attribution: Some(account),
    }
}

/// `text` cut to at most `max` characters (never in the middle of one), with an ellipsis when it was cut.
pub(crate) fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(max.saturating_sub(1)).collect();
    cut.push('\u{2026}');
    cut
}

/// Whether the main window is visible, not minimized and focused: the person can be looking at it.
pub(crate) fn window_in_front(app: &AppHandle) -> bool {
    app.get_window(crate::shell::MAIN)
        .is_some_and(|w| w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false) && w.is_focused().unwrap_or(false))
}

/// The engine reported tab `tab_id`'s page title. The count is read, kept, shown on the tab and in the tray, and a rise is announced.
/// The title goes no further than [`count_from_title`].
pub(crate) fn title_changed(app: &AppHandle, tab_id: u32, title: &str) {
    let count = count_from_title(title);
    let front = window_in_front(app);
    let Some(update) = crate::tabs::unread_seen(app, tab_id, count, front, Instant::now()) else { return };
    crate::tabs::emit(app);
    act(app, tab_id, update);
}

/// What a step asks for, done: a toast now, or a look again when the rate limit is over.
fn act(app: &AppHandle, tab_id: u32, update: crate::tabs::Unrest) {
    match update.step {
        Step::Quiet => {}
        Step::Notify { new } => {
            if shows_count_toast(update.page_notifying) {
                let text = count_toast(update.app_name, update.account_name.as_deref(), new, update.locked);
                crate::toast::show(app, tab_id, &text, "count", None);
            }
        }
        Step::Later(wait) => {
            let again = app.clone();
            let spawned = std::thread::Builder::new().name("unread-wait".to_owned()).spawn(move || {
                std::thread::sleep(wait);
                let front = window_in_front(&again);
                if let Some(update) = crate::tabs::unread_flushed(&again, tab_id, front, Instant::now()) {
                    act(&again, tab_id, update);
                }
            });
            if let Err(e) = spawned {
                eprintln!("unread: a coalesced toast could not be scheduled: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(seconds: u64, base: Instant) -> Instant {
        base + Duration::from_secs(seconds)
    }

    #[test]
    fn the_title_forms_services_use_are_read() {
        assert_eq!(count_from_title("(3) WhatsApp"), 3);
        assert_eq!(count_from_title("(1) Chat | Microsoft Teams"), 1);
        assert_eq!(count_from_title("(99+) Discord | #general"), 99);
        assert_eq!(count_from_title("(99+) x"), 99);
        assert_eq!(count_from_title("Inbox (12) - someone@example.com - Gmail"), 12);
        assert_eq!(count_from_title("Inbox (7,240) - someone@example.com - Gmail"), 7240);
        assert_eq!(count_from_title("Recibidos (7.240) - someone@example.com - Gmail"), 7240);
        assert_eq!(count_from_title("Caixa de entrada (1.234.567) - someone@example.com - Gmail"), 1_234_567);
        assert_eq!(count_from_title("(1\u{202f}234) Chat"), 1234);
        assert_eq!(count_from_title("   (5) leading space"), 5);
    }

    #[test]
    fn a_title_without_a_count_reads_zero() {
        for title in [
            "WhatsApp",
            "",
            " ",
            "(",
            ")",
            "()",
            "(3 WhatsApp",
            "(draft) notes",
            "Q3 plan (2025) | Microsoft Teams",
            "Inbox - Gmail",
            "(7,24) notes",
            "(1,) notes",
            "(,123) notes",
            "WhatsApp (3)",
        ] {
            assert_eq!(count_from_title(title), 0, "{title:?}");
        }
    }

    #[test]
    fn a_number_past_u32_reads_as_the_largest_count_and_never_panics() {
        assert_eq!(count_from_title("(4294967295) x"), u32::MAX);
        assert_eq!(count_from_title("(4294967296) x"), u32::MAX, "one past u32");
        assert_eq!(count_from_title("(99999999999999999999999999) x"), u32::MAX);
        assert_eq!(count_from_title("(\u{661}\u{662}) x"), 0, "non-ASCII digits are not a count");
    }

    #[test]
    fn the_total_adds_and_saturates_instead_of_overflowing() {
        assert_eq!(total([]), 0);
        assert_eq!(total([1, 2, 3]), 6);
        assert_eq!(total([u32::MAX, 0]), u32::MAX);
        assert_eq!(total([u32::MAX, 1]), u32::MAX, "the sum past u32 saturates");
        assert_eq!(total([u32::MAX - 1, 1]), u32::MAX);
        assert_eq!(total([u32::MAX - 1, 2]), u32::MAX);
    }

    #[test]
    fn the_tooltip_says_the_count_only_when_there_is_one() {
        assert_eq!(tooltip(0), "Casement");
        assert_eq!(tooltip(1), "Casement \u{2014} 1 unread");
        assert_eq!(tooltip(42), "Casement \u{2014} 42 unread");
        assert_eq!(tooltip(u32::MAX), "Casement \u{2014} 4294967295 unread");
    }

    #[test]
    fn a_badge_says_nothing_for_zero_the_number_to_99_and_99_plus_above() {
        assert_eq!(badge_label(0), "");
        assert_eq!(badge_label(1), "1");
        assert_eq!(badge_label(99), "99");
        assert_eq!(badge_label(100), "99+");
        assert_eq!(badge_label(u32::MAX), "99+");
    }

    #[test]
    fn the_first_count_is_the_baseline_and_raises_nothing() {
        let (mut c, now) = (SlotCount::default(), Instant::now());
        assert_eq!(c.observe(5, false, now), Step::Quiet);
        assert_eq!(c.seen(), 5);
    }

    #[test]
    fn a_rise_notifies_with_how_many_are_new_and_a_fall_or_no_change_notifies_nothing() {
        let (mut c, now) = (SlotCount::default(), Instant::now());
        c.observe(2, false, now);
        assert_eq!(c.observe(5, false, now), Step::Notify { new: 3 });
        assert_eq!(c.observe(5, false, at(60, now)), Step::Quiet, "the same count");
        assert_eq!(c.observe(1, false, at(61, now)), Step::Quiet, "a fall");
        assert_eq!(c.observe(2, false, at(122, now)), Step::Notify { new: 1 }, "a rise counts from the lower count");
    }

    #[test]
    fn a_page_that_loads_again_and_shows_the_same_count_announces_nothing() {
        let (mut c, now) = (SlotCount::default(), Instant::now());
        c.observe(5, false, now);
        for load in 0..20u64 {
            let t = 60 + load * 20;
            assert_eq!(c.observe(0, false, at(t, now)), Step::Quiet, "the new page has no count yet");
            assert_eq!(c.observe(5, false, at(t + 2, now)), Step::Quiet, "the same count is back: load {load}");
        }
        assert_eq!(c.observe(6, false, at(600, now)), Step::Notify { new: 1 }, "one more than before is still news");
    }

    #[test]
    fn a_fall_becomes_the_baseline_at_the_settle_time_and_not_one_second_before() {
        let (mut c, now) = (SlotCount::default(), Instant::now());
        c.observe(5, false, now);
        c.observe(2, false, at(10, now));
        assert_eq!(c.observe(3, false, at(10 + FALL_SETTLE.as_secs() - 1, now)), Step::Quiet, "one second before: 3 is below the 5 told");
        let (mut c, now) = (SlotCount::default(), Instant::now());
        c.observe(5, false, now);
        c.observe(2, false, at(10, now));
        assert_eq!(c.observe(3, false, at(10 + FALL_SETTLE.as_secs(), now)), Step::Notify { new: 1 }, "at the settle time the 2 stands");
    }

    #[test]
    fn rises_inside_the_rate_limit_wait_and_are_joined_into_one() {
        let (mut c, now) = (SlotCount::default(), Instant::now());
        c.observe(0, false, now);
        assert_eq!(c.observe(1, false, now), Step::Notify { new: 1 });
        assert_eq!(c.observe(2, false, at(3, now)), Step::Later(Duration::from_secs(7)));
        assert_eq!(c.observe(4, false, at(4, now)), Step::Quiet, "a wait is already out");
        assert_eq!(c.flush(false, at(10, now)), Step::Notify { new: 3 }, "what is still unread by then, once");
    }

    #[test]
    fn a_joined_rise_that_was_read_meanwhile_is_not_announced() {
        let (mut c, now) = (SlotCount::default(), Instant::now());
        c.observe(0, false, now);
        c.observe(1, false, now);
        assert!(matches!(c.observe(2, false, at(1, now)), Step::Later(_)));
        c.attend();
        assert_eq!(c.flush(false, at(10, now)), Step::Quiet);
    }

    #[test]
    fn a_silent_update_moves_the_baseline_and_announces_nothing_later() {
        let (mut c, now) = (SlotCount::default(), Instant::now());
        c.observe(0, false, now);
        assert_eq!(c.observe(4, true, now), Step::Quiet);
        assert_eq!(c.observe(4, false, at(60, now)), Step::Quiet, "what was seen while looking is not news");
        assert_eq!(c.observe(5, false, at(61, now)), Step::Notify { new: 1 });
    }

    #[test]
    fn a_rise_right_at_the_rate_limit_is_announced_at_once() {
        let (mut c, now) = (SlotCount::default(), Instant::now());
        c.observe(0, false, now);
        assert_eq!(c.observe(1, false, now), Step::Notify { new: 1 });
        assert_eq!(c.observe(2, false, at(10, now)), Step::Notify { new: 1 }, "10 s is the limit, not inside it");
    }

    #[test]
    fn a_count_of_u32_max_after_a_baseline_of_zero_does_not_overflow() {
        let (mut c, now) = (SlotCount::default(), Instant::now());
        c.observe(0, false, now);
        assert_eq!(c.observe(u32::MAX, false, now), Step::Notify { new: u32::MAX });
    }

    #[test]
    fn the_person_looks_only_at_the_active_tab_with_the_window_in_front() {
        assert!(attended(3, 3, true));
        assert!(!attended(3, 4, true));
        assert!(!attended(3, 3, false));
        assert!(shows_page_notification(false));
        assert!(!shows_page_notification(true));
        assert!(shows_count_toast(false));
        assert!(!shows_count_toast(true), "a page that announces by itself is not announced twice");
    }

    #[test]
    fn a_count_toast_names_the_account_and_the_number_and_nothing_a_page_said() {
        let t = count_toast("WhatsApp", None, 3, false);
        assert_eq!((t.title.as_str(), t.body.as_str(), t.attribution), ("WhatsApp", "3 new", None));
        let t = count_toast("WhatsApp", Some("Work"), 1, false);
        assert_eq!((t.title.as_str(), t.body.as_str()), ("WhatsApp \u{b7} Work", "1 new"));
    }

    #[test]
    fn a_locked_tab_s_toast_has_no_number_and_no_page_text() {
        for t in [
            count_toast("WhatsApp", None, 7, true),
            count_toast("WhatsApp", Some("Work"), 7, true),
            page_toast("WhatsApp", Some("Work"), "Ana", "meet me at 9", true),
            page_toast("WhatsApp", None, "Ana", "meet me at 9", true),
        ] {
            assert_eq!(t.body, "New activity");
            assert!(t.attribution.is_none());
            let all = format!("{} {}", t.title, t.body);
            for leak in ["7", "Ana", "meet", "9"] {
                assert!(!all.contains(leak), "{leak:?} in {all:?}");
            }
        }
        assert_eq!(count_toast("WhatsApp", None, 1, true).title, "WhatsApp \u{b7} Default");
        assert_eq!(count_toast("WhatsApp", Some("Work"), 1, true).title, "WhatsApp \u{b7} Work");
    }

    #[test]
    fn a_page_toast_carries_the_page_text_and_the_account_and_cuts_a_huge_one() {
        let t = page_toast("Slack", Some("Team"), "  Ana  ", " lunch? ", false);
        assert_eq!((t.title.as_str(), t.body.as_str()), ("Ana", "lunch?"));
        assert_eq!(t.attribution.as_deref(), Some("Slack \u{b7} Team"));
        let none = page_toast("Slack", None, "", "", false);
        assert_eq!((none.title.as_str(), none.body.as_str()), ("Slack", ""), "no title: the application's name");
        let huge = page_toast("Slack", None, &"t".repeat(5000), &"b".repeat(5000), false);
        assert_eq!(huge.title.chars().count(), MAX_TITLE_CHARS);
        assert_eq!(huge.body.chars().count(), MAX_BODY_CHARS);
    }

    #[test]
    fn clip_cuts_on_a_character_and_leaves_a_short_text_alone() {
        assert_eq!(clip("abc", 3), "abc");
        assert_eq!(clip("abcd", 3), "ab\u{2026}");
        assert_eq!(clip("\u{1f600}\u{1f600}\u{1f600}", 2), "\u{1f600}\u{2026}", "never in the middle of a character");
        assert_eq!(clip("", 0), "");
        assert_eq!(clip("a", 0), "\u{2026}");
    }
}
