//! The tests of the companion's wiring. The machine's only address is the loopback, which the crate counts as private only because the
//! tests turn its `loopback` feature on (a dev-dependency in Cargo.toml); no build that ships has it.

use super::*;
use lumi::companion::{acceptable_peer, ItemState, Kept, KeyStore};
use std::net::Ipv4Addr;
use store::Memory;
use zeroize::Zeroizing;

type Events = Arc<Mutex<Vec<(&'static str, Value)>>>;
type Log = Arc<Mutex<Vec<String>>>;

/// An audit that writes to a log, or refuses.
struct Spy {
    log: Log,
    refuse: bool,
}

impl Audit for Spy {
    fn begin(&self, step: Step) -> Result<Ended, String> {
        if self.refuse {
            return Err("disk full".to_owned());
        }
        self.log.lock().unwrap().push(format!("begin {}", step.key()));
        let log = self.log.clone();
        Ok(Box::new(move |code| log.lock().unwrap().push(format!("end {code:?}"))))
    }
}

struct Rig {
    w: Arc<Wiring>,
    events: Events,
    vault: Arc<Memory>,
    turns: Arc<Mutex<Vec<String>>>,
    log: Log,
}

/// The wiring over an in-memory store, with its events, the texts it started a turn for and the audit's log.
fn rig_on(vault: Arc<Memory>, addresses: Vec<Ipv4Addr>, refuse: bool) -> Rig {
    let events: Events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let bound = log.clone();
    let turns = Arc::new(Mutex::new(Vec::new()));
    let started = turns.clone();
    let w = Wiring::new(
        Arc::new(move |name, event| sink.lock().unwrap().push((name, event))),
        vault.clone(),
        Arc::new(Spy { log: log.clone(), refuse }),
        Arc::new(move || {
            bound.lock().unwrap().push("bind".to_owned());
            addresses.iter().map(|ip| Candidate { name: "test".to_owned(), ip: *ip }).collect()
        }),
        Arc::new(move |text| started.lock().unwrap().push(text)),
    );
    Rig { w, events, vault, turns, log }
}

fn rig() -> Rig {
    rig_on(Arc::new(Memory::default()), vec![Ipv4Addr::LOCALHOST], false)
}

/// Every event with its name, as one text.
fn all(events: &Events) -> String {
    events.lock().unwrap().iter().map(|(name, v)| format!("{name}{v}")).collect()
}

/// A value made at run time, so no literal here looks like a credential.
fn made_up(tag: &str) -> String {
    ["marker", "-", tag, "-", &std::process::id().to_string()].concat()
}

/// A payment card number that passes the Luhn check, made from parts at run time.
fn card() -> String {
    ["4111", "1111", "1111", "1111"].concat()
}

fn kept_device(id: u64, token: &str) -> Kept {
    Kept { id, label: "iPhone · Safari".into(), since_unix: 1, token: Zeroizing::new(token.to_owned()) }
}

fn item(id: u64, kind: Kind, bytes: Vec<u8>) -> Item {
    Item { id, kind, device: 1, bytes, state: ItemState::detached(id), caption: String::new() }
}

#[test]
fn what_the_person_reads_never_holds_the_pairing_code_or_a_token() {
    let r = rig();
    let token = made_up("token").repeat(4);
    r.w.persist.save(&[kept_device(1, &token)]).unwrap();
    let on = r.w.start().unwrap();
    let server = r.w.live().expect("on");
    let url = server.pairing_url().expect("a code is live: a place is free");
    let code = url.rsplit('/').next().unwrap().to_owned();
    assert_eq!(code.len(), 64, "the code is what follows /p/");
    let again = r.w.start().unwrap();
    let status = r.w.status();
    let by_command = [run(&r.w, ""), run(&r.w, "status"), run(&r.w, "what")].concat();
    r.w.keep();
    let words = format!("{on}\n{again}\n{status}\n{by_command}\n{}", all(&r.events));
    assert!(!words.contains(&code) && !words.contains(&token), "no code and no token in an answer or an event's words");
    // the picture is there (so the check above is not about a note that never came)
    let shown = r
        .events
        .lock()
        .unwrap()
        .iter()
        .filter(|(n, v)| *n == QR_EVENT && v["note"]["image"]["src"].as_str().is_some_and(|s| s.starts_with("data:image/png;base64,")))
        .count();
    assert!(shown >= 1, "the QR note carries the picture");
    // and the answer to `off` says no more
    let off = r.w.off();
    assert!(!off.contains(&code) && !off.contains(&token) && !all(&r.events).contains(&code), "{off}");
}

#[test]
fn a_login_from_the_phone_is_refused_and_stores_nothing() {
    let r = rig();
    let (site, user, pass) = ("example.com", made_up("user"), made_up("pass"));
    assert_eq!(r.w.save_login(1, site, &user, &pass), Err(LOGIN_OFF));
    assert!(r.vault.is_empty(), "nothing was written to the store");
    let shown = format!("{}{}{:?}{}", all(&r.events), r.w.chat(0), r.turns.lock().unwrap(), r.w.status());
    assert!(!shown.contains(&user) && !shown.contains(&pass) && !shown.contains(site), "no value and not even the site is shown: {shown}");
    assert_eq!(r.events.lock().unwrap().len(), 1, "one fixed note");
    assert!(r.turns.lock().unwrap().is_empty() && r.w.chat(0).contains("\"entries\":[]"));
}

#[test]
fn off_from_a_stopped_state_is_fine_and_forgets_the_pairing() {
    let r = rig();
    r.w.persist.save(&[kept_device(1, "t1"), kept_device(2, "t2")]).unwrap();
    r.w.keys.write(b"blob").unwrap();
    assert!(r.w.live().is_none(), "the server is stopped");
    let said = r.w.off();
    assert!(said.contains("already off") && said.contains("2 paired device(s) forgotten"), "{said}");
    assert!(r.vault.is_empty(), "the devices, the address and the certificate are gone");
    assert!(r.w.status().contains("No pairing is kept"));
    assert!(r.w.off().contains("No pairing was kept"), "again is fine");
    // and from a state where the history does not answer, it still works
    let refusing = rig_on(Arc::new(Memory::default()), vec![Ipv4Addr::LOCALHOST], true);
    refusing.w.persist.save(&[kept_device(1, "t1")]).unwrap();
    let said = refusing.w.off();
    assert!(said.contains("1 paired device(s) forgotten") && said.contains("history could not record"), "{said}");
    assert!(refusing.vault.is_empty());
}

#[test]
fn off_from_a_running_server_stops_it_and_forgets_the_pairing() {
    let r = rig();
    r.w.persist.save(&[kept_device(1, "t1")]).unwrap();
    r.w.start().unwrap();
    let server = r.w.live().unwrap();
    let said = r.w.off();
    assert!(said.starts_with("The companion page is off.") && said.contains("1 paired device(s) forgotten"), "{said}");
    assert!(!server.is_running() && r.w.running().is_none() && r.vault.is_empty());
}

#[test]
fn on_is_recorded_before_the_server_starts_and_a_step_that_cannot_be_recorded_starts_nothing() {
    let r = rig();
    r.w.start().unwrap();
    assert_eq!(
        *r.log.lock().unwrap(),
        vec!["begin companion.on".to_owned(), "bind".to_owned(), "end None".to_owned()],
        "recorded, then the machine's addresses were asked, then the step ended ok"
    );
    r.w.stop_server();
    let refusing = rig_on(Arc::new(Memory::default()), vec![Ipv4Addr::LOCALHOST], true);
    let said = refusing.w.start().unwrap_err();
    assert!(said.contains("could not record") && said.contains("was not started"), "{said}");
    assert!(refusing.w.running().is_none() && refusing.events.lock().unwrap().is_empty());
    assert!(!refusing.log.lock().unwrap().contains(&"bind".to_owned()), "nothing was bound");
}

#[test]
fn a_failed_start_ends_its_step_failed() {
    let r = rig_on(Arc::new(Memory::default()), vec![Ipv4Addr::new(8, 8, 8, 8)], false);
    let said = r.w.start().unwrap_err();
    assert!(said.contains("needs a private network address"), "{said}");
    assert_eq!(
        *r.log.lock().unwrap(),
        vec!["begin companion.on".to_owned(), "bind".to_owned(), "end Some(\"companion.start_failed\")".to_owned()]
    );
    assert!(r.w.running().is_none());
}

#[test]
fn the_recorded_step_is_an_episode_of_its_own_with_one_step_and_no_text_of_the_page() {
    let dir = std::env::temp_dir().join(format!("casement-companion-{}", std::process::id()));
    let history = Arc::new(History::open(&dir.join("history.sqlite")).unwrap());
    let ended = record(&history, Step::On).unwrap();
    ended(None);
    let failed = record(&history, Step::Off).unwrap();
    failed(Some("companion.forget_failed"));
    let day = chrono::Local::now().format("%Y-%m-%d").to_string();
    let listed = history.list(&day).unwrap().to_string();
    assert!(listed.contains("companion.on") && listed.contains("companion.off") && listed.contains("companion.forget_failed"), "{listed}");
    drop(history);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_pairing_kept_is_served_again_by_the_next_on_and_nothing_starts_by_itself() {
    let vault = Arc::new(Memory::default());
    let first = rig_on(vault.clone(), vec![Ipv4Addr::LOCALHOST], false);
    first.w.persist.save(&[kept_device(1, "t1")]).unwrap();
    first.w.start().unwrap();
    assert!(first.w.status().contains("Paired devices: 1 of 2"), "{}", first.w.status());
    // the application ends: the server stops and the pairing is kept
    first.w.stop_server();
    assert!(!vault.is_empty() && first.w.persist.listing().len() == 1);
    // a new run: it is off until `/companion on`
    let second = rig_on(vault.clone(), vec![Ipv4Addr::LOCALHOST], false);
    assert!(second.w.live().is_none() && second.w.status().contains("1 paired device(s) kept"), "{}", second.w.status());
    assert!(second.events.lock().unwrap().is_empty() && second.log.lock().unwrap().is_empty(), "nothing started, nothing recorded");
    second.w.start().unwrap();
    assert!(second.w.status().contains("Paired devices: 1 of 2"));
    second.w.stop_server();
}

#[test]
fn the_server_listens_on_a_private_address_only() {
    assert!(
        !acceptable_peer(std::net::IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)))
            && acceptable_peer(std::net::IpAddr::V4(Ipv4Addr::new(192, 168, 1, 7)))
    );
    // a public address is skipped even when it comes first
    let r = rig_on(Arc::new(Memory::default()), vec![Ipv4Addr::new(8, 8, 8, 8), Ipv4Addr::LOCALHOST], false);
    r.w.start().unwrap();
    let server = r.w.live().unwrap();
    assert_eq!(*server.addr().ip(), Ipv4Addr::LOCALHOST);
    assert!(server.base_url().starts_with("https://"), "TLS only");
    r.w.stop_server();
}

#[test]
fn a_clean_message_from_the_phone_starts_a_turn_and_a_busy_one_is_refused_and_the_answer_returns() {
    let r = rig();
    r.w.say(1, "hello there".to_owned()).unwrap();
    assert_eq!(*r.turns.lock().unwrap(), vec!["hello there".to_owned()]);
    let mirror = r.w.chat(0);
    assert!(
        mirror.contains("\"role\":\"person\",\"text\":\"hello there\",\"from_phone\":true") && mirror.starts_with("{\"busy\":true"),
        "{mirror}"
    );
    assert_eq!(r.w.say(1, "again".to_owned()), Err(SAY_BUSY));
    assert_eq!(r.turns.lock().unwrap().len(), 1);
    r.w.finished(Ok("hi, I am here"), true);
    assert!(r.w.chat(0).contains("\"role\":\"lumi\",\"text\":\"hi, I am here\"") && r.w.chat(0).starts_with("{\"busy\":false"));
    assert_eq!(r.events.lock().unwrap().last().unwrap().1["note"]["text"], "hi, I am here");
    r.w.say(1, "and then".to_owned()).unwrap();
    r.w.finished(Err("transport.timeout"), true);
    assert!(r.w.chat(0).contains("\"role\":\"notice\",\"text\":\"transport.timeout\""));
}

#[test]
fn a_message_with_a_secret_is_held_starts_no_turn_and_is_shown_nowhere() {
    let r = rig();
    assert_eq!(r.w.say(1, format!("pay with {}", card())), Err(SAY_HELD));
    assert!(r.turns.lock().unwrap().is_empty());
    assert!(r.w.chat(0).contains("\"entries\":[]") && !r.w.chat(0).contains("busy\":true"));
    let notes = all(&r.events);
    assert!(notes.contains("payment_card") && !notes.contains(&card()), "{notes}");
}

#[test]
fn the_panels_own_messages_reach_the_phones_mirror_only_while_the_server_runs() {
    let r = rig();
    r.w.feed_person("before the server");
    r.w.finished(Ok("answer before"), false);
    assert!(r.w.chat(0).contains("\"entries\":[]"), "the server is off: nothing is mirrored");
    r.w.start().unwrap();
    r.w.feed_person("hello");
    r.w.finished(Ok("hi"), false);
    let mirror = r.w.chat(0);
    assert!(mirror.contains("\"text\":\"hello\",\"from_phone\":false") && mirror.contains("\"text\":\"hi\""), "{mirror}");
    r.w.stop_server();
    assert!(r.w.chat(0).contains("\"entries\":[]"), "stopping empties it");
}

#[test]
fn a_voice_note_is_refused_with_no_transcription_and_a_photo_is_drawn_with_its_text_screened() {
    let r = rig();
    let voice = item(4, Kind::Voice, vec![1_u8; 64_000]);
    let state = voice.state.clone();
    r.w.receive(voice).unwrap();
    let text = r.events.lock().unwrap()[0].1["note"]["text"].as_str().unwrap().to_owned();
    assert!(
        text.contains("no transcription available") && text.contains("nothing was sent to Lumi") && text.contains("not kept"),
        "{text}"
    );
    assert!(r.events.lock().unwrap()[0].1["note"].get("image").is_none());
    assert_eq!(state.get(), Some("refused"));
    assert!(r.turns.lock().unwrap().is_empty(), "a voice note starts no turn");

    let mut clean = item(5, Kind::Photo, b"\x89PNG\r\n\x1a\n....".to_vec());
    clean.caption = "what is this?".to_owned();
    let photo_state = clean.state.clone();
    r.w.receive(clean).unwrap();
    let mut secret = item(6, Kind::Photo, b"\x89PNG\r\n\x1a\n....".to_vec());
    secret.caption = format!("my card {}", card());
    r.w.receive(secret).unwrap();
    let events = r.events.lock().unwrap();
    assert!(events[1].1["note"]["text"].as_str().unwrap().ends_with("Text with it: what is this?"));
    assert!(events[1].1["note"]["image"]["src"].as_str().unwrap().starts_with("data:image/png;base64,"));
    assert_eq!(photo_state.get(), Some("sent"));
    let held = events[2].1["note"]["text"].as_str().unwrap();
    assert!(held.contains("held on this computer") && !held.contains(&card()), "{held}");
}

#[test]
fn the_pairing_picture_is_a_png_data_url() {
    let url = qr_png("https://192.168.1.2:8443/p/ab").unwrap();
    assert!(url.starts_with("data:image/png;base64,iVBORw0KGgo"), "{url}");
}

#[test]
fn a_login_from_the_phone_goes_to_the_entry_the_vault_fill_matches() {
    assert_eq!(login_entry("https://www.reclameaqui.com.br/area-do-consumidor").as_deref(), Some("site:reclameaqui.com.br"));
    assert_eq!(login_entry("ReclameAqui.com.br").as_deref(), Some("site:reclameaqui.com.br"));
    assert_eq!(login_entry("reclame-aqui").as_deref(), Some("site:reclame-aqui"));
    assert_eq!(crate::vault::fill::target_of(&login_entry("reclameaqui.com.br").unwrap()), Some("reclameaqui.com.br"));
    assert_eq!(login_entry(""), None);
    assert_eq!(login_entry("evil site.com"), None);
    assert_eq!(login_entry("javascript:alert(1)"), None);
}

#[test]
fn a_login_from_the_phone_reaches_the_vault_and_no_event_carries_it() {
    let r = rig();
    let (user, pass) = (made_up("u"), made_up("p"));
    assert_eq!(r.w.save_login(1, "reclameaqui.com.br", &user, &pass), Err(LOGIN_OFF), "no vault set: refused");
    let kept: Arc<Mutex<Vec<(String, String, String)>>> = Arc::default();
    let into = kept.clone();
    *r.w.login.lock().unwrap() = Some(Arc::new(move |e: &str, u: &str, p: &str| {
        into.lock().unwrap().push((e.to_owned(), u.to_owned(), p.to_owned()));
        Ok(e.to_owned())
    }));
    assert_eq!(r.w.save_login(1, "https://www.reclameaqui.com.br/", &user, &pass), Ok(()));
    assert_eq!(kept.lock().unwrap().as_slice(), &[("site:reclameaqui.com.br".to_owned(), user.clone(), pass.clone())]);
    let seen = all(&r.events);
    assert!(seen.contains("site:reclameaqui.com.br") && !seen.contains(&user) && !seen.contains(&pass), "{seen}");
}

/// Stands in for the page that waits: what it was asked to put, and whether a request is open.
#[derive(Default)]
struct Waits {
    open: Mutex<Option<Value>>,
    put: Mutex<Vec<(u64, u64, String)>>,
}

impl Values for Waits {
    fn want(&self) -> Option<Value> {
        self.open.lock().unwrap().clone()
    }

    fn put(&self, device: u64, id: u64, value: &str) -> Result<(), &'static str> {
        self.open.lock().unwrap().take().ok_or(VALUE_NOT_WAITED)?;
        self.put.lock().unwrap().push((device, id, value.to_owned()));
        Ok(())
    }
}

#[test]
fn the_phone_is_told_what_a_page_waits_for_only_while_it_waits_and_its_value_is_shown_nowhere() {
    let r = rig();
    let typed = made_up("code");
    assert!(!r.w.chat(0).contains("want_value"), "nothing waits");
    assert_eq!(r.w.put_value(3, 7, &typed), Err(VALUE_NOT_WAITED));

    let page = Arc::new(Waits::default());
    *r.w.values.lock().unwrap() = Some(page.clone());
    assert!(!r.w.chat(0).contains("want_value"), "a page that waits for nothing");
    *page.open.lock().unwrap() = Some(json!({ "id": "7", "kind": "one_time_code", "site": "example.com" }));
    let told: Value = serde_json::from_str(&r.w.chat(0)).unwrap();
    assert_eq!(told["want_value"], json!({ "id": "7", "kind": "one_time_code", "site": "example.com" }));

    assert_eq!(r.w.put_value(3, 7, &typed), Ok(()));
    assert_eq!(*page.put.lock().unwrap(), vec![(3, 7, typed.clone())]);
    assert_eq!(r.w.put_value(3, 7, &typed), Err(VALUE_NOT_WAITED), "a second value for the same request");
    let shown = format!("{}{}{:?}{}{:?}", all(&r.events), r.w.chat(0), r.turns.lock().unwrap(), r.w.status(), r.log.lock().unwrap());
    assert!(!shown.contains(&typed) && !shown.contains("want_value"), "{shown}");
}

#[test]
fn a_value_put_in_a_page_is_a_step_that_names_where_it_was_typed() {
    let dir = std::env::temp_dir().join(format!("casement-page-value-{}", std::process::id()));
    let history = Arc::new(History::open(&dir.join("history.sqlite")).unwrap());
    for (step, code) in [
        (Step::AskValue, None),
        (Step::PutValue(None), Some(lumi::companion::VALUE_PAGE_CHANGED)),
        (Step::PutValue(Some(4)), None),
        (Step::Values(true), None),
    ] {
        record(&history, step).unwrap()(code);
    }
    let day = chrono::Local::now().format("%Y-%m-%d").to_string();
    let listed = history.list(&day).unwrap().to_string();
    for told in ["page_value.ask", "page_value.put", "companion.values_on", lumi::companion::VALUE_PAGE_CHANGED] {
        assert!(listed.contains(told), "{told}: {listed}");
    }
    assert_eq!(Step::PutValue(Some(4)).text(), "Put in the page the value the person typed on paired device 4");
    assert_eq!(Step::PutValue(None).text(), "Put in the page the value the person typed on this computer");
    drop(history);
    let _ = std::fs::remove_dir_all(&dir);
}
