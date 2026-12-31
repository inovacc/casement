//! The mirror of the panel's conversation that a paired phone reads (`GET /chat`): what the person said, what Lumi answered and the quiet
//! notice of a turn that ended with no answer. Memory only: a bounded list that starts empty with each start of the server and is emptied when
//! it stops. It is never written to a file, a log, an event or a step of the history; its text leaves this process only as the answer to a
//! paired phone's poll.
//!
//! `busy` is true while a turn runs and for a short time after a message from the phone was taken (`claim`), so two messages cannot both pass
//! before the first turn has begun.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::Serialize;

/// The entries kept: the last of the conversation.
const KEEP: usize = 200;
/// The most text one entry keeps, in bytes: a longer one is cut at a character and ends with [`CUT`].
const ENTRY_BYTES: usize = 64 * 1024;
/// The most text the whole list keeps, in bytes: beyond it the oldest entries go.
const KEEP_BYTES: usize = 1024 * 1024;
const CUT: &str = " […]";
/// How long a message taken from the phone counts as a turn about to begin.
const CLAIM_FOR: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
struct Entry {
    seq: u64,
    /// `person`, `lumi` or `notice`.
    role: &'static str,
    text: String,
    from_phone: bool,
}

struct Inner {
    entries: VecDeque<Entry>,
    seq: u64,
    epoch: u64,
    bytes: usize,
    running: bool,
    /// The conversation (`epoch`) the running turn began in: its answer is kept only while that conversation is still the open one.
    turn: Option<u64>,
    claimed: Option<Instant>,
}

#[derive(Serialize)]
struct Page<'a> {
    busy: bool,
    epoch: u64,
    last: u64,
    entries: Vec<&'a Entry>,
    /// The value a page waits for (`page_value.rs`), only while one is open.
    #[serde(skip_serializing_if = "Option::is_none")]
    want_value: Option<serde_json::Value>,
}

/// The conversation as the phone sees it.
pub struct Chat(Mutex<Inner>);

impl Default for Chat {
    fn default() -> Self {
        Self(Mutex::new(Inner { entries: VecDeque::new(), seq: 0, epoch: 0, bytes: 0, running: false, turn: None, claimed: None }))
    }
}

/// `text` as an entry keeps it: whole, or cut at a character within [`ENTRY_BYTES`] and marked.
fn kept(text: &str) -> String {
    if text.len() <= ENTRY_BYTES {
        return text.to_owned();
    }
    let mut end = ENTRY_BYTES - CUT.len();
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{CUT}", &text[..end])
}

impl Inner {
    fn push(&mut self, role: &'static str, text: &str, from_phone: bool) {
        self.seq += 1;
        let text = kept(text);
        self.bytes += text.len();
        self.entries.push_back(Entry { seq: self.seq, role, text, from_phone });
        while self.entries.len() > KEEP || (self.bytes > KEEP_BYTES && self.entries.len() > 1) {
            if let Some(gone) = self.entries.pop_front() {
                self.bytes -= gone.text.len();
            }
        }
    }

    /// The running turn ended: `role` and `text` are kept only when the conversation it began in is still the open one.
    fn end(&mut self, role: &'static str, text: &str) {
        if self.turn.take() == Some(self.epoch) {
            self.push(role, text, false);
        }
        self.running = false;
    }

    fn busy(&self) -> bool {
        self.running || self.claimed.is_some_and(|t| t.elapsed() < CLAIM_FOR)
    }
}

impl Chat {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A turn began with the person's `text` (the secret filter let it pass).
    pub fn person(&self, text: &str, from_phone: bool) {
        let mut s = self.lock();
        s.push("person", text, from_phone);
        s.running = true;
        s.turn = Some(s.epoch);
        s.claimed = None;
    }

    /// The turn ended with Lumi's answer.
    pub fn answer(&self, text: &str) {
        self.lock().end("lumi", text);
    }

    /// The turn ended with no answer: the code, as a quiet line.
    pub fn notice(&self, code: &str) {
        self.lock().end("notice", code);
    }

    /// A new conversation: nothing of the earlier one is kept, and the phone is told to forget it too (`epoch`). A turn of the earlier conversation
    /// that still runs keeps the mirror busy until it ends, and its answer is not kept.
    pub fn clear(&self) {
        let mut s = self.lock();
        s.entries.clear();
        s.bytes = 0;
        s.epoch += 1;
        s.claimed = None;
    }

    /// Takes the turn for a message about to be run: false when a turn runs or another message holds it.
    pub fn claim(&self) -> bool {
        let mut s = self.lock();
        if s.busy() {
            return false;
        }
        s.claimed = Some(Instant::now());
        true
    }

    /// The JSON the phone polls: the entries above `after`.
    pub fn json(&self, after: u64, want_value: Option<serde_json::Value>) -> String {
        let s = self.lock();
        let entries: Vec<&Entry> = s.entries.iter().filter(|e| e.seq > after).collect();
        serde_json::to_string(&Page { busy: s.busy(), epoch: s.epoch, last: s.seq, entries, want_value })
            .unwrap_or_else(|_| "{\"busy\":false,\"epoch\":0,\"last\":0,\"entries\":[]}".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(chat: &Chat, after: u64) -> serde_json::Value {
        serde_json::from_str(&chat.json(after, None)).unwrap()
    }

    #[test]
    fn a_turn_feeds_the_person_then_busy_then_the_answer() {
        let chat = Chat::default();
        assert_eq!(parsed(&chat, 0)["entries"].as_array().unwrap().len(), 0);
        chat.person("oi", true);
        let mid = parsed(&chat, 0);
        assert_eq!(mid["busy"], true);
        assert_eq!(
            (mid["entries"][0]["role"].as_str(), mid["entries"][0]["text"].as_str(), mid["entries"][0]["from_phone"].as_bool()),
            (Some("person"), Some("oi"), Some(true))
        );
        chat.answer("olá");
        let done = parsed(&chat, 0);
        assert_eq!(
            (done["busy"].as_bool(), done["entries"][1]["role"].as_str(), done["last"].as_u64()),
            (Some(false), Some("lumi"), Some(2))
        );
        chat.person("de novo", false);
        chat.notice("transport.timeout");
        assert_eq!(
            parsed(&chat, 2)["entries"].as_array().unwrap().iter().map(|e| e["role"].as_str().unwrap()).collect::<Vec<_>>(),
            ["person", "notice"]
        );
    }

    #[test]
    fn it_keeps_the_last_two_hundred_and_a_new_conversation_empties_it_and_changes_the_epoch() {
        let chat = Chat::default();
        for i in 0..(KEEP + 30) {
            chat.person(&format!("m{i}"), false);
            chat.answer("a");
        }
        assert_eq!(parsed(&chat, 0)["entries"].as_array().unwrap().len(), KEEP);
        let before = parsed(&chat, 0);
        chat.clear();
        let after = parsed(&chat, 0);
        assert_eq!(after["entries"].as_array().unwrap().len(), 0);
        assert_ne!(after["epoch"], before["epoch"]);
    }

    #[test]
    fn a_claim_is_taken_once_and_a_running_turn_refuses_it() {
        let chat = Chat::default();
        assert!(chat.claim());
        assert!(!chat.claim(), "the message on its way holds the turn");
        chat.person("x", true);
        assert!(!chat.claim(), "the turn runs");
        chat.answer("y");
        assert!(chat.claim());
    }

    #[test]
    fn a_long_entry_is_cut_at_a_character_and_a_new_conversation_during_a_turn_keeps_none_of_its_answer() {
        let chat = Chat::default();
        chat.person("p", false);
        chat.answer(&"é".repeat(ENTRY_BYTES));
        let v = parsed(&chat, 1);
        let text = v["entries"][0]["text"].as_str().unwrap();
        assert!(text.len() <= ENTRY_BYTES && text.ends_with(CUT) && text.starts_with("éé"));
        chat.person("da conversa antiga", false);
        chat.clear();
        assert_eq!(parsed(&chat, 0)["busy"], true, "the earlier turn still runs");
        chat.answer("resposta da conversa antiga");
        assert_eq!(parsed(&chat, 0)["entries"].as_array().unwrap().len(), 0);
    }
}
