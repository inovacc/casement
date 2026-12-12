//! What Lumi sees of a page the moment it is shown (operator, 2026-11-25: "it only loaded the page; everything you or
//! Lumi can see at that precise instant"). No command and no turn: when a tab of an application that names packs
//! shows a page one of its packs reads, the shell runs that pack's first script itself (`pack_host::absorb`, the same
//! reservation, ledger and checks as a runtime's ask) and keeps the checked value as the tab's page context.
//!
//! When it reads, from one thread of its own ticking every [`TICK`]:
//! - a page address seen for the first time in a tab, [`SETTLE`] after it was first seen (a load or a navigation inside
//!   the page, which no load event reports);
//! - again, up to [`TRIES`] times [`RETRY`] apart, while the last read found no row (the page draws its list late);
//! - again every [`REFRESH`] for the active tab (the list grows as the person scrolls).
//!
//! What is kept is shown by `/seen`, given to the model with `page_read` as the page's own text (untrusted), and said
//! to the panel with the event `page-context`. A read whose value differs from the last one recorded for the tab is a
//! step of the history (episode `request`, origin `host`, actor Casement), with its counts and no content.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use chrono::{SecondsFormat, Utc};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::history::{Actor, NewStep};
use crate::pack_host::{Absorbed, PackHost};
use crate::page_host::{OfTabs, Pages};

pub(crate) const TICK: Duration = Duration::from_millis(1_000);
pub(crate) const SETTLE: Duration = Duration::from_millis(1_500);
pub(crate) const RETRY: Duration = Duration::from_millis(2_500);
pub(crate) const TRIES: u32 = 4;
pub(crate) const REFRESH: Duration = Duration::from_secs(20);

const LABEL_KEY: &str = "page_context";
const LABEL_TEXT: &str = "Reading the page that loaded";

/// What one tab's page gave, as kept.
#[derive(Debug, Clone)]
pub(crate) struct Kept {
    pub address: String,
    first_seen: Instant,
    last_try: Option<Instant>,
    tries: u32,
    /// The last checked read of this address, with when it was made (UTC).
    pub read: Option<(Absorbed, String)>,
    /// The last refusal's detail, while no read of this address succeeded.
    pub missed: Option<String>,
    recorded: Option<u64>,
}

impl Kept {
    fn new(address: String, now: Instant) -> Self {
        Self { address, first_seen: now, last_try: None, tries: 0, read: None, missed: None, recorded: None }
    }

    fn rows(&self) -> u64 {
        self.read.as_ref().map_or(0, |(a, _)| a.checked.rows)
    }

    /// Whether a read is due at `now`; `active` is whether the tab is the one shown.
    fn due(&self, now: Instant, active: bool) -> bool {
        match self.last_try {
            None => now.duration_since(self.first_seen) >= SETTLE,
            // While the page shows no row, a few quick retries; after them, the active tab's refresh like any other.
            Some(last) if self.rows() == 0 && self.tries < TRIES => now.duration_since(last) >= RETRY,
            Some(last) => active && now.duration_since(last) >= REFRESH,
        }
    }
}

/// The page contexts of the tabs.
#[derive(Default)]
pub(crate) struct Seen {
    tabs: Mutex<HashMap<u32, Kept>>,
}

impl Seen {
    /// What is kept for `tab`, when its address is still `address`.
    pub(crate) fn of(&self, tab: u32, address: &str) -> Option<Kept> {
        self.tabs.lock().unwrap_or_else(PoisonError::into_inner).get(&tab).filter(|k| k.address == address).cloned()
    }
}

fn digest(value: &Value) -> u64 {
    let mut h = DefaultHasher::new();
    value.to_string().hash(&mut h);
    h.finish()
}

/// Starts the thread that keeps the page contexts.
pub(crate) fn start(app: AppHandle) {
    let _ = std::thread::Builder::new().name("page-context".into()).spawn(move || loop {
        std::thread::sleep(TICK);
        tick(&app);
    });
}

/// The applications with packs, as `apps.rs` declares them.
fn readers() -> Vec<&'static str> {
    crate::apps::APPS.iter().filter(|a| a.domain.is_some() && !a.packs.is_empty()).map(|a| a.id).collect()
}

fn tick(app: &AppHandle) {
    // Nothing to read before the tabs exist (a tick during the start must not ask for a state not yet managed).
    if app.try_state::<crate::tabs::Tabs>().is_none() {
        return;
    }
    let (Some(seen), Some(host)) = (app.try_state::<Seen>(), app.try_state::<Arc<PackHost>>()) else { return };
    let applications = readers();
    let pages = OfTabs(app.clone());
    let shown = pages.shown(&applications);
    let active = crate::tabs::active_id(app);
    let now = Instant::now();
    let mut due = Vec::new();
    {
        let mut tabs = seen.tabs.lock().unwrap_or_else(PoisonError::into_inner);
        tabs.retain(|tab, _| shown.iter().any(|(t, _, _)| t == tab));
        for (tab, application, address) in &shown {
            let address = address.as_str().to_owned();
            let kept = tabs.entry(*tab).or_insert_with(|| Kept::new(address.clone(), now));
            if kept.address != address {
                *kept = Kept::new(address, now);
            }
            if kept.due(now, active == Some(*tab)) {
                kept.last_try = Some(now);
                kept.tries += 1;
                due.push((*tab, *application));
            }
        }
    }
    for (tab, application) in due {
        let outcome = crate::pack_host::absorb(&host, &pages, tab, application);
        let mut tabs = seen.tabs.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(kept) = tabs.get_mut(&tab) else { continue };
        match outcome {
            Ok(Some(read)) if read.address == kept.address => {
                let changed = kept.recorded != Some(digest(&read.checked.value));
                kept.missed = None;
                kept.read = Some((read.clone(), Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)));
                if changed {
                    kept.recorded = Some(digest(&read.checked.value));
                    drop(tabs);
                    record(app, &read);
                    let _ = app.emit_to("lumi", "page-context", summary(&read));
                }
            }
            // The page moved on under the read, or no pack reads it: the next tick sees the new address.
            Ok(_) => {}
            Err(refused) => kept.missed = Some(refused.detail),
        }
    }
}

/// The panel's word of a new read: counts and names, nothing of the page's rows.
fn summary(read: &Absorbed) -> Value {
    json!({ "tab": read.tab, "application": read.application, "pack": read.pack, "output": read.output, "rows": read.checked.rows, "seen": read.checked.seen, "hidden": read.checked.hidden })
}

/// The read as a step of the history, with its counts only. A history that cannot be written loses the step and
/// nothing else: the read was the shell's own and is already kept.
fn record(app: &AppHandle, read: &Absorbed) {
    let Some(shared) = app.try_state::<crate::history::Shared>() else { return };
    let Ok(history) = shared.0.as_ref() else { return };
    let now = Utc::now();
    let Ok(episode) = history.open_episode("request", "host", LABEL_KEY, now) else { return };
    let actor = Actor { kind: "host".into(), id: "casement".into(), name: "Casement".into() };
    let step =
        NewStep { episode: &episode, label_key: LABEL_KEY, label_text: LABEL_TEXT, actor: &actor, object_kind: Some(read.output.as_str()) };
    let counts = json!({ "pack": read.pack, "version": read.version, "rows": read.checked.rows, "seen": read.checked.seen, "hidden": read.checked.hidden, "bytes": read.checked.bytes });
    if let Ok(id) = history.begin_step(&step, now) {
        let _ = history.end_step(&id, "ok", None, Some(&counts), Utc::now());
    }
    let _ = history.close_episode(&episode, "done", None, None, Utc::now());
}

/// The kept context of `tab` while its page shows `address`, for `page_read`: the pack's value as the page's own text,
/// or why none is kept. The caller reads the tab and its address once, so the context is of that page and no other.
pub(crate) fn for_tab(app: &AppHandle, tab: u32, address: &str) -> Option<Value> {
    let seen = app.try_state::<Seen>()?;
    let kept = seen.of(tab, address)?;
    Some(match &kept.read {
        Some((read, at)) => json!({ "pack": read.pack, "output": read.output, "read_at": at, "value": read.checked.value }),
        None => json!({ "pack": Value::Null, "missed": kept.missed }),
    })
}

/// `/seen`: what Lumi sees of the page in the active tab.
#[tauri::command]
pub(crate) fn seen_run(app: AppHandle) -> String {
    let Some(tab) = crate::tabs::active_id(&app) else { return "No tab is active.".to_owned() };
    let Some(address) = crate::tabs::page_in(&app, tab).and_then(|p| p.url().ok()) else {
        return "The active tab shows no page.".to_owned();
    };
    let Some(seen) = app.try_state::<Seen>() else { return "The page context is not ready yet.".to_owned() };
    let Some(kept) = seen.of(tab, address.as_str()) else {
        return format!("No pack reads this page, so Lumi sees its address and title only: {address}");
    };
    match &kept.read {
        None => match &kept.missed {
            Some(detail) => format!("This page was not read yet ({detail}); trying again."),
            None => "This page is about to be read.".to_owned(),
        },
        Some((read, at)) => {
            let mut out = format!(
                "Lumi sees {} of {} on this page ({} {} {}, read at {}).",
                read.checked.rows,
                read.checked.seen,
                read.pack,
                read.version,
                read.script,
                at.get(11..19).unwrap_or(at)
            );
            if read.checked.hidden > 0 {
                out.push_str(&format!(" Hidden text left out: {}.", read.checked.hidden));
            }
            if let Some(rows) = read.checked.value.get("rows").and_then(Value::as_array) {
                for (n, row) in rows.iter().enumerate() {
                    let field = |k: &str| row.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
                    let place = field("place");
                    let place = if place.is_empty() { String::new() } else { format!(" · {place}") };
                    out.push_str(&format!("\n{}) {} · {}{place}", n + 1, field("title"), field("company")));
                }
            }
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_address_waits_for_the_settle_then_retries_while_empty_then_refreshes_only_when_active() {
        let t0 = Instant::now();
        let mut k = Kept::new("https://www.linkedin.com/jobs/".into(), t0);
        assert!(!k.due(t0 + SETTLE / 2, true));
        assert!(k.due(t0 + SETTLE, false));
        k.last_try = Some(t0 + SETTLE);
        k.tries = 1;
        assert!(!k.due(t0 + SETTLE + RETRY / 2, true));
        assert!(k.due(t0 + SETTLE + RETRY, false));
        k.tries = TRIES;
        assert!(!k.due(t0 + SETTLE + RETRY * 3, true), "no more quick tries while the page shows no row");
        assert!(k.due(t0 + SETTLE + REFRESH, true), "an empty active page is still refreshed");
        assert!(!k.due(t0 + SETTLE + REFRESH, false), "an empty page in another tab is not");
    }
}
