//! The image that goes with one message (Lumi `spec/11` R-11.7, `spec/32` CON-014): one PNG or JPEG, up to [`MAX_BYTES`].
//!
//! The panel hands over the bytes of the file the person chose ([`image_read`]); they are checked by what they are, not by the name,
//! and wait in memory until the message is sent or the person takes the image out. They are never written to disk: the log of what
//! leaves keeps the request's size and digest. The model sees the image with that question only.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};

use lumi::turn::Attachment;
use tauri::ipc::{InvokeBody, Request};
use tauri::{State, Webview};

/// The largest file taken. `src/images.ts` holds the same number, for the panel to say it before it reads the file.
pub(crate) const MAX_BYTES: usize = 5 * 1024 * 1024;
/// How many images wait at most: the panel holds one, and a second may be read while the first is being forgotten.
const WAITING: usize = 2;
const PANEL: &str = "lumi";

/// The images read and not sent yet.
#[derive(Default)]
pub(crate) struct Images(Mutex<Waiting>);

#[derive(Default)]
struct Waiting {
    last: u64,
    images: VecDeque<(String, Attachment)>,
}

impl Images {
    fn lock(&self) -> MutexGuard<'_, Waiting> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn keep(&self, bytes: &[u8]) -> Result<String, String> {
        let mime = kind(bytes)?;
        let mut waiting = self.lock();
        waiting.last += 1;
        let id = waiting.last.to_string();
        if waiting.images.len() == WAITING {
            waiting.images.pop_front();
        }
        waiting.images.push_back((id.clone(), Attachment { mime: mime.to_owned(), bytes: bytes.to_vec() }));
        Ok(id)
    }

    /// Hands the image over for the message that goes now; it is no longer kept. An id that is not there is an error: a message
    /// never goes without the image the person saw beside it.
    pub(crate) fn take(&self, id: &str) -> Result<Attachment, String> {
        let mut waiting = self.lock();
        let at = waiting.images.iter().position(|(kept, _)| kept == id);
        at.and_then(|at| waiting.images.remove(at))
            .map(|(_, image)| image)
            .ok_or_else(|| "The image is no longer here, so nothing was sent. Attach it again.".to_owned())
    }

    fn forget(&self, id: &str) {
        self.lock().images.retain(|(kept, _)| kept != id);
    }
}

/// The media type the bytes themselves show, within the size.
fn kind(bytes: &[u8]) -> Result<&'static str, String> {
    if bytes.len() > MAX_BYTES {
        return Err(format!("The image is larger than {} MB.", MAX_BYTES / 1024 / 1024));
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Ok("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Ok("image/jpeg")
    } else {
        Err("The file is not a PNG or a JPEG.".to_owned())
    }
}

/// Reads and checks the image the person attached; it sends nothing. Answers its id.
#[tauri::command]
pub(crate) fn image_read(webview: Webview, images: State<'_, Images>, request: Request<'_>) -> Result<String, String> {
    if webview.label() != PANEL {
        return Err("An image is attached only in Lumi's panel.".to_owned());
    }
    match request.body() {
        InvokeBody::Raw(bytes) => images.keep(bytes),
        InvokeBody::Json(_) => Err("The image did not arrive as a file.".to_owned()),
    }
}

/// The person took the image out before it was sent.
#[tauri::command]
pub(crate) fn image_forget(webview: Webview, images: State<'_, Images>, id: String) {
    if webview.label() == PANEL {
        images.forget(&id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";
    const JPEG: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, 1, 2];

    #[test]
    fn an_image_is_known_by_its_bytes_and_anything_else_is_refused() {
        assert_eq!((kind(PNG), kind(JPEG)), (Ok("image/png"), Ok("image/jpeg")));
        for other in [&b""[..], b"\x89PNG", b"GIF89a", b"<svg/>", b"MZ\x90", b"\xFF\xD8"] {
            assert!(kind(other).is_err(), "{other:?}");
        }
    }

    #[test]
    fn the_size_limit_is_taken_and_one_byte_more_is_not() {
        let mut bytes = PNG.to_vec();
        bytes.resize(MAX_BYTES, 0);
        assert!(kind(&bytes).is_ok());
        bytes.push(0);
        assert!(kind(&bytes).unwrap_err().contains("5 MB"));
    }

    #[test]
    fn an_image_goes_with_one_message_only_and_a_forgotten_one_with_none() {
        let images = Images::default();
        let first = images.keep(PNG).unwrap();
        assert_eq!(images.take(&first).unwrap().bytes, PNG);
        assert!(images.take(&first).is_err(), "sent once");
        let second = images.keep(JPEG).unwrap();
        images.forget(&second);
        assert!(images.take(&second).is_err());
    }

    #[test]
    fn no_more_than_two_wait_and_the_oldest_goes() {
        let images = Images::default();
        let ids: Vec<String> = (0..3).map(|_| images.keep(PNG).unwrap()).collect();
        assert!(images.take(&ids[0]).is_err());
        assert!(images.take(&ids[1]).is_ok() && images.take(&ids[2]).is_ok());
    }
}
