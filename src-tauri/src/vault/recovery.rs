//! The recovery words in the person's Documents folder, and the check that the file still opens this vault.
//!
//! Operator's decision of 2026-11-21: this application is in development and the person does not want to write 24 words by hand, so the
//! words are SAVED in `<Documents>\Casement\casement-recovery-words.txt` and the application does the verification itself by reading that
//! file. Deviation from the earlier application (`Setup::save_document`, K-7: the person saves the document where they choose) and from this crate's
//! earlier rule that the words are never written anywhere (`mod.rs`): the file is written by the application at the vault's creation.
//! The words still never reach a log, a `Debug`, an error text or an event; the file is the one place they rest.
//!
//! # The format
//!
//! Lines starting with `#` are notes. The first other non-empty line holds the 24 words in order, lowercase, separated by single spaces.
//! The reader also accepts any spacing or case (`Phrase::parse`, K-2) and a byte-order mark at the start.
//!
//! # The check
//!
//! No typing and no prompt: the document is read, the master is derived from its phrase as a restore would derive it (`Phrase::parse`,
//! then `Phrase::master`, `masterkey/src/chain.rs:68` and `:90`) and compared in constant time with the master opened from this
//! application's envelope (`Vault::phrase_matches`). A Windows Hello envelope would need a prompt, so the answer is then "not checked".
//! Every folder entry named `casement-recovery-words*.txt` is a candidate (the creation writes a dated sibling instead of overwriting an
//! existing document), and the vault matches when any of them does.

use super::vault::{Setup, Vault};
use masterkey::chain::Phrase;
use serde::Serialize;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

/// The folder under Documents.
pub(crate) const FOLDER: &str = "Casement";
/// The document's name.
pub(crate) const FILE: &str = "casement-recovery-words.txt";
/// What every document of the folder starts with (the dated siblings are `casement-recovery-words-<UTC timestamp>.txt`).
const PREFIX: &str = "casement-recovery-words";
/// A document larger than this is not one: 24 words and a few notes are well under it.
const MAX_DOCUMENT: u64 = 64 * 1024;

/// What the check found, for Home: no word of the phrase.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct RecoveryCheck {
    /// `found`, `missing` or `unreadable` (a file exists but holds no phrase, or could not be read).
    pub document: &'static str,
    /// Whether the document's phrase is this vault's: `None` when it could not be decided without a prompt (Windows Hello) or there is no
    /// phrase to compare.
    pub matches: Option<bool>,
}

impl RecoveryCheck {
    pub(crate) fn missing() -> Self {
        Self { document: "missing", matches: None }
    }
}

// ---- time -------------------------------------------------------------------------------------------------------------------------------

/// Year, month, day, hour, minute, second (UTC) of a Unix time. The civil-from-days algorithm; no date crate is a dependency here.
fn civil(secs: i64) -> (i64, i64, i64, i64, i64, i64) {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day, rem / 3_600, rem % 3_600 / 60, rem % 60)
}

/// `2026-11-21T14:03:09Z`.
fn rfc3339(secs: i64) -> String {
    let (y, mo, d, h, mi, s) = civil(secs);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

/// `20261121T140309Z`, for a file name.
fn stamp(secs: i64) -> String {
    let (y, mo, d, h, mi, s) = civil(secs);
    format!("{y:04}{mo:02}{d:02}T{h:02}{mi:02}{s:02}Z")
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok().and_then(|d| i64::try_from(d.as_secs()).ok()).unwrap_or(0)
}

// ---- writing ------------------------------------------------------------------------------------------------------------------------------

/// The text of the document: notes, then the words on one line, in a wipe-on-drop string.
fn document_text(setup: &Setup, vault_file: &Path, secs: i64) -> Zeroizing<String> {
    let mut text = Zeroizing::new(String::new());
    let label = super::transfer::own_key().label();
    // `write!` into a `String` cannot fail.
    let _ = writeln!(text, "# Casement vault: the 24 recovery words");
    let _ = writeln!(text, "# Vault file: {}", vault_file.display());
    let _ = writeln!(text, "# Key label: {label}");
    let _ = writeln!(text, "# Written: {}", rfc3339(secs));
    let _ = writeln!(text, "# Format: lines starting with # are notes; the first other line holds the 24 words in order, lowercase, separated by single spaces.");
    for (i, word) in setup.words().into_iter().enumerate() {
        if i > 0 {
            text.push(' ');
        }
        text.push_str(word);
    }
    text.push('\n');
    text
}

/// Creates `path` (it must not exist) with `text`; a half-written file is removed.
fn create_new(path: &Path, text: &str) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    let written = file.write_all(text.as_bytes()).and_then(|()| file.sync_all());
    if written.is_err() {
        drop(file);
        let _ = std::fs::remove_file(path);
    }
    written
}

/// Writes the setup's words to `<documents>\Casement\casement-recovery-words.txt`. When that file already exists it is NOT overwritten:
/// `casement-recovery-words-<UTC timestamp>.txt` is written beside it and its path answered. `documents` is a parameter so that a test
/// needs no `AppHandle` and never touches the real Documents folder.
///
/// # Errors
/// The folder or the file could not be made.
pub(crate) fn save(documents: &Path, vault_file: &Path, setup: &Setup) -> std::io::Result<PathBuf> {
    let folder = documents.join(FOLDER);
    std::fs::create_dir_all(&folder)?;
    let secs = now_secs();
    let text = document_text(setup, vault_file, secs);
    let main = folder.join(FILE);
    match create_new(&main, &text) {
        Ok(()) => Ok(main),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let dated = folder.join(format!("{PREFIX}-{}.txt", stamp(secs)));
            create_new(&dated, &text)?;
            Ok(dated)
        }
        Err(e) => Err(e),
    }
}

// ---- checking -----------------------------------------------------------------------------------------------------------------------------

/// Every candidate document of the folder: the main one first, then the dated siblings in name order.
fn candidates(folder: &Path) -> Vec<PathBuf> {
    let main = folder.join(FILE);
    let mut found = Vec::new();
    if main.is_file() {
        found.push(main);
    }
    let mut siblings: Vec<PathBuf> = std::fs::read_dir(folder)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| {
                    let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
                    name != FILE && name.starts_with(PREFIX) && name.ends_with(".txt") && p.is_file()
                })
                .collect()
        })
        .unwrap_or_default();
    siblings.sort();
    found.extend(siblings);
    found
}

/// The phrase line of a document: the first non-empty line that is not a note. `Ok(None)` when there is none.
fn read_phrase(path: &Path) -> std::io::Result<Option<Zeroizing<String>>> {
    if std::fs::metadata(path)?.len() > MAX_DOCUMENT {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let text = Zeroizing::new(std::fs::read_to_string(path)?);
    let body = text.strip_prefix('\u{feff}').unwrap_or(text.as_str());
    Ok(body.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')).map(|l| Zeroizing::new(l.to_owned())))
}

/// Reads the document(s) under `documents` and says whether one of them opens `vault`. Never prompts, never types, never logs a word.
/// A document whose words are not a valid phrase (a word changed, the wrong count) is found and does not match.
pub(crate) fn check(documents: Option<&Path>, vault: &Vault) -> RecoveryCheck {
    let Some(documents) = documents else { return RecoveryCheck::missing() };
    let files = candidates(&documents.join(FOLDER));
    if files.is_empty() {
        return RecoveryCheck::missing();
    }
    let mut had_phrase = false;
    for file in files {
        let Ok(Some(line)) = read_phrase(&file) else { continue };
        had_phrase = true;
        let Ok(phrase) = Phrase::parse(&line) else { continue };
        match vault.phrase_matches(&phrase) {
            Ok(Some(true)) => return RecoveryCheck { document: "found", matches: Some(true) },
            Ok(Some(false)) => {}
            // A Hello envelope, or none readable: there is no answer to give without a prompt.
            Ok(None) | Err(_) => return RecoveryCheck { document: "found", matches: None },
        }
    }
    if had_phrase {
        RecoveryCheck { document: "found", matches: Some(false) }
    } else {
        RecoveryCheck { document: "unreadable", matches: None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::store::MemoryStore;
    use crate::vault::testdir::{tempdir, TempDir};
    use safe::storage::vault::KdfChoice;
    use std::sync::Arc;

    /// A vault of a test, over an in-memory envelope, in `dir`.
    fn vault_in(dir: &TempDir) -> Vault {
        Vault::with_kdf(Arc::new(MemoryStore::default()), &dir.path().join("vault").join("casement.kdbx"), KdfChoice::AesKdf { rounds: 1 })
    }

    /// The "Documents" root of a test.
    fn documents(dir: &TempDir) -> PathBuf {
        dir.path().join("Documents")
    }

    /// A document in the format, written by hand: notes, then `words`.
    fn write_document(path: &Path, words: &[String]) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
        std::fs::write(path, format!("# a note\n\n{}\n", words.join(" "))).expect("write");
    }

    #[test]
    fn dates_are_rfc_3339_in_utc() {
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339(1_000_000_000), "2001-09-09T01:46:40Z");
        assert_eq!(rfc3339(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(stamp(1_000_000_000), "20010909T014640Z");
    }

    #[test]
    fn a_vault_made_with_a_documents_root_writes_the_file_and_the_check_finds_it_matching() {
        let dir = tempdir().expect("temp dir");
        let vault = vault_in(&dir);
        let docs = documents(&dir);
        let setup = super::super::ensure(&vault, Some(&docs)).expect("ensure").expect("a vault made now");
        let file = docs.join(FOLDER).join(FILE);
        let text = std::fs::read_to_string(&file).expect("the document");
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("# Casement vault: the 24 recovery words"));
        assert!(text.contains("# Key label: inovacc.casement.vault.v1"));
        assert!(text.contains(&format!("# Vault file: {}", vault.file().display())));
        assert!(text.lines().any(|l| l.starts_with("# Written: ") && l.ends_with('Z')));
        let phrase_line = text.lines().find(|l| !l.is_empty() && !l.starts_with('#')).expect("the words line");
        assert_eq!(phrase_line, setup.words().join(" "));
        assert_eq!(check(Some(&docs), &vault), RecoveryCheck { document: "found", matches: Some(true) });
    }

    #[test]
    fn a_document_with_one_word_changed_is_found_and_does_not_match() {
        let dir = tempdir().expect("temp dir");
        let vault = vault_in(&dir);
        let docs = documents(&dir);
        let setup = super::super::ensure(&vault, Some(&docs)).expect("ensure").expect("a vault made now");
        let mut words: Vec<String> = setup.words().into_iter().map(str::to_owned).collect();
        let other = words.iter().find(|w| **w != words[0]).expect("a different word").clone();
        words[0] = other;
        write_document(&docs.join(FOLDER).join(FILE), &words);
        assert_eq!(check(Some(&docs), &vault), RecoveryCheck { document: "found", matches: Some(false) });
    }

    #[test]
    fn no_document_is_missing_and_a_document_without_a_phrase_is_unreadable() {
        let dir = tempdir().expect("temp dir");
        let vault = vault_in(&dir);
        let docs = documents(&dir);
        assert_eq!(super::super::ensure(&vault, Some(&docs)).map(|s| s.is_some()), Ok(true));
        let file = docs.join(FOLDER).join(FILE);
        std::fs::remove_file(&file).expect("remove");
        assert_eq!(check(Some(&docs), &vault), RecoveryCheck::missing());
        assert_eq!(check(None, &vault), RecoveryCheck::missing());
        std::fs::write(&file, "# only notes\n").expect("write");
        assert_eq!(check(Some(&docs), &vault), RecoveryCheck { document: "unreadable", matches: None });
    }

    #[test]
    fn an_existing_document_is_not_overwritten_and_the_dated_one_beside_it_is_used() {
        let dir = tempdir().expect("temp dir");
        let vault = vault_in(&dir);
        let docs = documents(&dir);
        let main = docs.join(FOLDER).join(FILE);
        // another vault's document is already there
        let stranger = Phrase::generate().expect("phrase");
        let stranger_words: Vec<String> = stranger.as_str().split(' ').map(str::to_owned).collect();
        write_document(&main, &stranger_words);
        let before = std::fs::read(&main).expect("read");
        let setup = super::super::ensure(&vault, Some(&docs)).expect("ensure").expect("a vault made now");
        assert_eq!(std::fs::read(&main).expect("read again"), before, "the existing document was overwritten");
        let siblings: Vec<PathBuf> = candidates(&docs.join(FOLDER)).into_iter().filter(|p| *p != main).collect();
        assert_eq!(siblings.len(), 1);
        let name = siblings[0].file_name().expect("name").to_string_lossy().into_owned();
        assert!(name.starts_with("casement-recovery-words-") && name.ends_with("Z.txt"), "{name}");
        assert_eq!(
            std::fs::read_to_string(&siblings[0]).expect("dated").lines().find(|l| !l.starts_with('#')).map(str::trim),
            Some(setup.words().join(" ").as_str())
        );
        assert_eq!(check(Some(&docs), &vault), RecoveryCheck { document: "found", matches: Some(true) });
    }

    #[test]
    fn a_documents_folder_that_cannot_be_written_does_not_stop_the_vault_from_being_made() {
        let dir = tempdir().expect("temp dir");
        let vault = vault_in(&dir);
        // a FILE where the folder should be: `create_dir_all` fails
        let docs = documents(&dir);
        std::fs::write(&docs, "not a folder").expect("write");
        let setup = super::super::ensure(&vault, Some(&docs)).expect("ensure");
        assert!(setup.is_some(), "the vault was made and its words stay in memory");
        assert_eq!(check(Some(&docs), &vault), RecoveryCheck::missing());
    }
}
