//! The observer of the site map (PROPOSED, `spec/26` section 29.6 item 12): reads the page webview through the engine's developer
//! protocol, with no script run in the page. Windows only, WebView2; on another system nothing is captured.
//!
//! Mechanism, as item 12 proposes it: `Network.enable`, a receiver for `Network.requestWillBeSent` (address, method, request content
//! type, post data) and one for `Network.responseReceived` (status, content type), and at the end of the look a snapshot, `DOM.getDocument`
//! (depth -1) for the forms and `Accessibility.getFullAXTree` for the controls. No response body is asked for and no header value other
//! than the content type is read (`protocol.rs`). Events go to a queue of [`QUEUE`]; when it is full the event is dropped and counted, and
//! an event that cannot be read or goes past a bound is counted apart as ignored. Attached only to the webview the caller passes (the
//! page, never the panel), one attachment at a time: a second [`attach`] is refused here, whatever the caller does, until [`stop`] or
//! [`detach_now`] has ended the first, on every path. Detached when the look ends, on the failure path too: when `attach` fails or times
//! out, the receivers already added are removed and `Network.disable` is sent before it answers; [`stop`] says whether the removal of the
//! receivers was confirmed; [`detach_now`] is the exit path, which waits for no answer and may be called on the interface thread.
//!
//! `unsafe`: every crate of the library forbids it, so this code cannot live there; where it will live is Q-26.69. It is confined to
//! this module, each block with its `SAFETY` line. The protocol calls here were compiled and never run by their author, and cannot be
//! unit-tested without a webview.

use crate::sitemap_host::Collected;

/// Events waiting to be taken; past it an event is dropped and counted.
pub const QUEUE: usize = 512;

#[cfg(windows)]
pub use imp::{attach, detach_now, stop, Attached};
#[cfg(not(windows))]
pub use other::{attach, detach_now, stop, Attached};

#[cfg(not(windows))]
mod other {
    use super::Collected;
    use tauri::Webview;

    /// Nothing is held on another system.
    pub struct Attached;

    pub fn attach(_page: &Webview) -> Result<Attached, String> {
        Err("Nothing is captured on this engine: the observer is built for WebView2 on Windows only (Q-26.69).".to_owned())
    }

    pub fn stop(_a: Attached, page_url: Option<String>) -> Collected {
        Collected { page_url: page_url.unwrap_or_default(), receivers_removed: true, ..Collected::default() }
    }

    pub fn detach_now(_a: Attached) {}
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod imp {
    use super::{Collected, QUEUE};
    use crate::protocol::{self, NetEvent, Parse};
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
    use std::time::Duration;
    use tauri::Webview;
    use webview2_com::Microsoft::Web::WebView2::Win32::{ICoreWebView2, ICoreWebView2DevToolsProtocolEventReceivedEventArgs};
    use webview2_com::{take_pwstr, CallDevToolsProtocolMethodCompletedHandler, DevToolsProtocolEventReceivedEventHandler};
    use windows::core::{HSTRING, PWSTR};

    /// The events the observer listens to, in the order their tokens are kept.
    const EVENTS: [&str; 2] = ["Network.requestWillBeSent", "Network.responseReceived"];
    const WAIT: Duration = Duration::from_secs(10);
    const DETACH_WAIT: Duration = Duration::from_secs(3);

    /// Whether an attachment is live in this process.
    static LIVE: AtomicBool = AtomicBool::new(false);

    /// The right to be the one live attachment: taken by [`attach`], given back when it is dropped, whichever way the attachment ends.
    struct Live;

    impl Live {
        fn take() -> Option<Live> {
            LIVE.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).ok().map(|_| Live)
        }
    }

    impl Drop for Live {
        fn drop(&mut self) {
            LIVE.store(false, Ordering::SeqCst);
        }
    }

    fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
        m.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A look's hold on the page webview: the receivers' tokens (shared with the interface thread, which fills them), the queue and
    /// the counts of dropped and ignored events.
    pub struct Attached {
        page: Webview,
        tokens: Arc<Mutex<Vec<i64>>>,
        queue: Receiver<NetEvent>,
        dropped: Arc<AtomicU64>,
        ignored: Arc<AtomicU64>,
        _live: Live,
    }

    /// One protocol method called on the page's engine; the answer is the method's result as JSON. Never call it from the interface
    /// thread: it waits for the engine's answer, which is delivered on that thread.
    fn call(page: &Webview, method: &'static str, params: &str, wait: Duration) -> Result<String, String> {
        let (tx, rx) = mpsc::channel::<Result<String, String>>();
        let failed = tx.clone();
        let params = params.to_owned();
        page.with_webview(move |platform| {
            // SAFETY: runs on the interface thread that owns the controller, which `with_webview` hands out live. The engine takes its own
            // reference to the handler, which it calls once. The two strings are `HSTRING`s that outlive the call.
            let started = unsafe {
                platform.controller().CoreWebView2().and_then(|core| {
                    let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, json| {
                        let _ = tx.send(result.map(|()| json).map_err(|e| e.to_string()));
                        Ok(())
                    }));
                    core.CallDevToolsProtocolMethod(&HSTRING::from(method), &HSTRING::from(params.as_str()), &handler)
                })
            };
            if let Err(e) = started {
                let _ = failed.send(Err(e.to_string()));
            }
        })
        .map_err(|e| e.to_string())?;
        rx.recv_timeout(wait).map_err(|_| format!("{method} was not answered in time"))?
    }

    /// Removes the receivers whose tokens are given; whether every removal was accepted.
    ///
    /// # Safety
    /// On the interface thread, with a live `core`; each token is one `add_DevToolsProtocolEventReceived` returned for the event of the same index in [`EVENTS`].
    unsafe fn remove(core: &ICoreWebView2, tokens: &[i64]) -> bool {
        let mut all = true;
        for (name, token) in EVENTS.iter().zip(tokens) {
            // SAFETY: as the function's contract says.
            let done = unsafe {
                core.GetDevToolsProtocolEventReceiver(&HSTRING::from(*name))
                    .and_then(|receiver| receiver.remove_DevToolsProtocolEventReceived(*token))
            };
            all &= done.is_ok();
        }
        all
    }

    /// The teardown: the receivers removed, then `Network.disable` sent without waiting for its answer. Whether every receiver's
    /// removal was accepted.
    ///
    /// # Safety
    /// As [`remove`].
    unsafe fn teardown(core: &ICoreWebView2, tokens: &[i64]) -> bool {
        // SAFETY: as the function's contract says.
        let removed = unsafe { remove(core, tokens) };
        // SAFETY: as above; the handler is the engine's to keep until it calls it once, and it does nothing.
        unsafe {
            let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_result, _json| Ok(())));
            let _ = core.CallDevToolsProtocolMethod(&HSTRING::from("Network.disable"), &HSTRING::from("{}"), &handler);
        }
        removed
    }

    /// One event: parsed at once, the header values and the rest of the JSON dropped; queued, or counted as dropped when the queue is
    /// full, or counted as ignored when it could not be read or went past a bound.
    fn on_event(
        name: &'static str,
        args: &ICoreWebView2DevToolsProtocolEventReceivedEventArgs,
        queue: &SyncSender<NetEvent>,
        dropped: &AtomicU64,
        ignored: &AtomicU64,
    ) {
        let mut out = PWSTR::null();
        // SAFETY: `args` is the live event argument, borrowed for this call on the interface thread; `&mut out` is a valid out-parameter
        // and the string it receives is the engine's allocation, taken and freed by `take_pwstr`.
        let json = unsafe {
            if args.ParameterObjectAsJson(&mut out).is_err() {
                ignored.fetch_add(1, Ordering::Relaxed);
                return;
            }
            take_pwstr(out)
        };
        match protocol::parse_event(name, &json) {
            Parse::Event(event) => {
                if let Err(TrySendError::Full(_)) = queue.try_send(event) {
                    dropped.fetch_add(1, Ordering::Relaxed);
                }
            }
            Parse::Ignored => {
                ignored.fetch_add(1, Ordering::Relaxed);
            }
            Parse::Skipped => {}
        }
    }

    /// Attaches to `page`: the two receivers, then `Network.enable`. One attachment at a time. On a failure, and on no answer within
    /// the wait, whatever was added is removed and `Network.disable` is sent before the error is returned.
    pub fn attach(page: &Webview) -> Result<Attached, String> {
        let live = Live::take().ok_or_else(|| "An observer is already attached to the page; /map stop ends it.".to_owned())?;
        let (events, queue) = mpsc::sync_channel::<NetEvent>(QUEUE);
        let (dropped, ignored) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
        let tokens: Arc<Mutex<Vec<i64>>> = Arc::new(Mutex::new(Vec::new()));
        let (done, answer) = mpsc::channel::<Result<(), String>>();
        let (counted, skipped, shared) = (dropped.clone(), ignored.clone(), tokens.clone());
        page.with_webview(move |platform| {
            // SAFETY: runs on the interface thread that owns the controller (see `call`).
            let Ok(core) = (unsafe { platform.controller().CoreWebView2() }) else {
                let _ = done.send(Err("the page has no engine object yet".to_owned()));
                return;
            };
            for name in EVENTS {
                let (events, counted, skipped) = (events.clone(), counted.clone(), skipped.clone());
                // SAFETY: as above; the handler is the engine's to keep until the receiver is removed, and `&mut token` is a valid out-parameter.
                let step = unsafe {
                    core.GetDevToolsProtocolEventReceiver(&HSTRING::from(name)).and_then(|receiver| {
                        let handler = DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_sender, args| {
                            if let Some(args) = args.as_ref() {
                                on_event(name, args, &events, &counted, &skipped);
                            }
                            Ok(())
                        }));
                        let mut token = 0_i64;
                        receiver.add_DevToolsProtocolEventReceived(&handler, &mut token).map(|()| token)
                    })
                };
                match step {
                    Ok(token) => locked(&shared).push(token),
                    Err(e) => {
                        // SAFETY: as above; the tokens are the ones returned so far.
                        unsafe { teardown(&core, &locked(&shared)) };
                        let _ = done.send(Err(e.to_string()));
                        return;
                    }
                }
            }
            let (owner, told, tokens) = (core.clone(), done.clone(), shared.clone());
            // SAFETY: as above; the callback runs once on this thread, and takes the receivers down itself when the engine refuses
            // `Network.enable` (inside this `unsafe` block, with `owner` live and the tokens the ones returned above).
            let started = unsafe {
                let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, _json| {
                    match result {
                        Ok(()) => {
                            let _ = told.send(Ok(()));
                        }
                        Err(e) => {
                            teardown(&owner, &locked(&tokens));
                            let _ = told.send(Err(e.to_string()));
                        }
                    }
                    Ok(())
                }));
                core.CallDevToolsProtocolMethod(&HSTRING::from("Network.enable"), &HSTRING::from("{}"), &handler)
            };
            if let Err(e) = started {
                // SAFETY: as above.
                unsafe { teardown(&core, &locked(&shared)) };
                let _ = done.send(Err(e.to_string()));
            }
        })
        .map_err(|e| e.to_string())?;
        match answer.recv_timeout(WAIT) {
            Ok(Ok(())) => Ok(Attached { page: page.clone(), tokens, queue, dropped, ignored, _live: live }),
            // The interface thread has already taken the receivers down and sent `Network.disable` on this path (the closure above).
            Ok(Err(e)) => Err(format!("The observer could not attach: {e}; whatever it had added was taken down.")),
            Err(_) => {
                // No answer: the receivers added so far are removed and `Network.disable` sent, here, before the error returns.
                let confirmed = detach(page, &tokens);
                Err(format!(
                    "The engine did not answer Network.enable in time; the observer was taken down (receivers removed: {confirmed})."
                ))
            }
        }
    }

    /// Takes the receivers down and sends `Network.disable`, on the interface thread, and waits for the thread's word that the removals
    /// were accepted. Never call it from the interface thread. Whether they were confirmed.
    fn detach(page: &Webview, tokens: &Arc<Mutex<Vec<i64>>>) -> bool {
        let tokens = tokens.clone();
        let (told, removed) = mpsc::channel::<bool>();
        let sent = page.with_webview(move |platform| {
            // SAFETY: on the interface thread that owns the controller; the tokens are the ones registered, read here, on that thread,
            // after every registration that was queued before this closure has run.
            let ok = unsafe { platform.controller().CoreWebView2().map(|core| teardown(&core, &locked(&tokens))).unwrap_or(false) };
            let _ = told.send(ok);
        });
        sent.is_ok() && matches!(removed.recv_timeout(DETACH_WAIT), Ok(true))
    }

    /// Ends the look: the snapshot when `page_url` is given (the page shown at the end), then the receivers removed and `Network.disable`
    /// sent, then what was queued. The detach happens whether or not the snapshot answered, and the attachment is released on every path.
    pub fn stop(a: Attached, page_url: Option<String>) -> Collected {
        let (mut document, mut ax) = (None, None);
        if page_url.is_some() {
            document = call(&a.page, "DOM.getDocument", r#"{"depth":-1,"pierce":true}"#, WAIT).ok();
            let _ = call(&a.page, "Accessibility.enable", "{}", WAIT);
            ax = call(&a.page, "Accessibility.getFullAXTree", "{}", WAIT).ok();
            let _ = call(&a.page, "Accessibility.disable", "{}", DETACH_WAIT);
        }
        let receivers_removed = detach(&a.page, &a.tokens);
        Collected {
            page_url: page_url.unwrap_or_default(),
            events: a.queue.try_iter().collect(),
            dropped: a.dropped.load(Ordering::Relaxed),
            ignored: a.ignored.load(Ordering::Relaxed),
            receivers_removed,
            document,
            ax,
        }
    }

    /// The exit path: the receivers removed and `Network.disable` sent, with no answer waited for, so it is safe on the interface thread
    /// (where a wait for an answer, delivered on that thread, would only time out). Nothing is collected and nothing reported.
    pub fn detach_now(a: Attached) {
        let tokens = a.tokens.clone();
        let _ = a.page.with_webview(move |platform| {
            // SAFETY: as in `detach`; this closure is not waited for.
            unsafe {
                if let Ok(core) = platform.controller().CoreWebView2() {
                    teardown(&core, &locked(&tokens));
                }
            }
        });
    }
}
