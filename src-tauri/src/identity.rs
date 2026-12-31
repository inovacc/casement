//! The application's two identifiers and the kind of a build (`docs/designs/stored-identity.md`, R-1 to R-4, R-6, R-7;
//! slice P3b-1).
//!
//! The identifier a build runs under decides its data folders. This module is the one place that names either
//! identifier and the one function that says which kind of build is running; the compile profile is no part of it.
//! No other source file holds either identifier as a literal (R-7; the test below reads the source tree).

/// The identifier of the released application (R-1, PROPOSED: Q1's default).
pub(crate) const PERMANENT: &str = "casement";

/// The identifier of every other build: the value of today (R-2, PROPOSED). Outside the tests its first reader is the
/// seeding of P3b-2, which is not built yet.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const DEVELOPMENT: &str = "dev.inovacc.casement";

/// Message M-1: what Home says in every Development build.
pub(crate) const DEVELOPMENT_DATA: &str = "Development data: this build keeps its data under dev.inovacc.casement.";

/// Which data a build owns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// The released application, on the owner's permanent folders.
    Permanent,
    /// Every other build, whatever its compile profile.
    Development,
}

impl Kind {
    /// The word `/measure` prints.
    pub(crate) fn word(self) -> &'static str {
        match self {
            Kind::Permanent => "permanent",
            Kind::Development => "development",
        }
    }
}

/// The kind of the build running under `identifier`: Permanent only for the permanent constant, Development for
/// every other value (R-3), so a mistake in the configuration lands on the safe side.
pub(crate) fn kind(identifier: &str) -> Kind {
    if identifier == PERMANENT {
        Kind::Permanent
    } else {
        Kind::Development
    }
}

/// What Home shows about the data: M-1 in a Development build compiled for debugging, nothing in any other (R-4). A release build
/// under the development identifier is an installed Casement, and its person has no use for the name of a folder (BUGS
/// `B-home-shows-an-internal-folder-name`); `/measure` says it.
pub(crate) fn home_line(identifier: &str, debug: bool) -> Option<&'static str> {
    match kind(identifier) {
        Kind::Development if debug => Some(DEVELOPMENT_DATA),
        _ => None,
    }
}

/// What `/measure` and Home are told about this build: its identifier, its kind, its two data folders and Home's line.
/// Folder paths only, never a file's content.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct Status {
    pub identifier: String,
    pub kind: &'static str,
    /// The roaming data folder, or none when the system did not name one.
    pub data: Option<String>,
    /// The local data folder, or none when the system did not name one.
    pub local: Option<String>,
    /// M-1 in a Development build compiled for debugging; none in any other.
    pub home: Option<&'static str>,
}

/// The status of a build under `identifier` with these two folders.
pub(crate) fn status(identifier: &str, data: Option<String>, local: Option<String>) -> Status {
    Status {
        identifier: identifier.to_owned(),
        kind: kind(identifier).word(),
        data,
        local,
        home: home_line(identifier, cfg!(debug_assertions)),
    }
}

/// This build's identity, for `/measure` and Home. It runs no turn.
#[tauri::command]
pub(crate) fn identity_status(app: tauri::AppHandle) -> Status {
    use tauri::Manager as _;
    let folder = |path: tauri::Result<std::path::PathBuf>| path.ok().map(|p| p.to_string_lossy().into_owned());
    status(&app.config().identifier, folder(app.path().app_data_dir()), folder(app.path().app_local_data_dir()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    #[test]
    fn the_kind_is_permanent_only_for_the_permanent_identifier() {
        assert_eq!(kind(PERMANENT), Kind::Permanent);
        assert_eq!(kind(DEVELOPMENT), Kind::Development);
        for other in ["", "Casement", "casement ", "inovacc.casement", "dev.casement", "anything else"] {
            assert_eq!(kind(other), Kind::Development, "{other:?}");
        }
    }

    #[test]
    fn home_says_development_data_in_a_debug_build_of_development_only() {
        assert_eq!(home_line(DEVELOPMENT, true), Some(DEVELOPMENT_DATA));
        assert_eq!(home_line("some.other.identifier", true), Some(DEVELOPMENT_DATA));
        assert_eq!(home_line(PERMANENT, true), None);
        assert_eq!(home_line(DEVELOPMENT, false), None, "an installed release says nothing of it");
        assert!(DEVELOPMENT_DATA.contains(DEVELOPMENT), "M-1 names the folder the data is under");
    }

    #[test]
    fn the_status_names_the_identifier_the_kind_and_the_two_folders() {
        let s = status(DEVELOPMENT, Some("R".into()), Some("L".into()));
        assert_eq!(
            (s.identifier.as_str(), s.kind, s.data.as_deref(), s.local.as_deref(), s.home),
            (DEVELOPMENT, "development", Some("R"), Some("L"), cfg!(debug_assertions).then_some(DEVELOPMENT_DATA))
        );
        let p = status(PERMANENT, None, None);
        assert_eq!((p.kind, p.home, p.data), ("permanent", None, None));
    }

    fn sources(folder: &Path, into: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(folder).expect("the source folder is read").flatten() {
            let path = entry.path();
            if path.is_dir() {
                sources(&path, into);
            } else if path.extension().is_some_and(|e| e == "rs") {
                into.push(path);
            }
        }
    }

    /// R-7. The development identifier is searched as text. The permanent one is the bare word `casement`, which is
    /// also the application's name in many strings, so it is searched as what would make it an identifier in use: a
    /// quoted `"casement"` handed to a path join, or a quoted reverse-domain form ending in it.
    #[test]
    fn no_source_file_but_this_one_holds_an_identifier_as_a_literal() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        sources(&root, &mut files);
        assert!(files.len() > 10, "the source tree was read: {} files", files.len());
        let me = root.join("identity.rs");
        let mut found = Vec::new();
        for file in files.iter().filter(|f| **f != me) {
            let text = std::fs::read_to_string(file).expect("a source file is read");
            for (n, line) in text.lines().enumerate() {
                let holds = line.contains(DEVELOPMENT)
                    || line.contains(&format!("join(\"{PERMANENT}\")"))
                    || line.contains(&format!("inovacc.{PERMANENT}\""));
                if holds {
                    found.push(format!("{}:{}", file.strip_prefix(&root).unwrap_or(file).display(), n + 1));
                }
            }
        }
        assert!(found.is_empty(), "an identifier is written outside identity.rs: {found:?}");
    }
}
