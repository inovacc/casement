//! Where Casement keeps what it writes on this computer: one data root, chosen once, instead of folders fixed to a drive.
//!
//! Operator, 2026-12-09: a first installer must start and work on another Windows machine, where there is no `D:\casement`. The root is,
//! in this order: the environment variable `CASEMENT_DATA` when it holds an absolute path; `B:\casement` when that folder exists (the
//! operator's machine; it was `D:\casement`, a slow disk, until he had it moved on 2026-12-26); else `<LOCALAPPDATA>\Casement\data`. When even `LOCALAPPDATA` is unknown the
//! root is `<temp>\Casement\data` and one line on stderr says so: a relative path would land wherever the process was started.
//!
//! The posts the operator downloads from Instagram are media ([`media_root`]): they are under the same root since that day. A module asks
//! [`data`] (or [`media_root`]) for its folder at the moment it needs it; none holds a drive letter.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The environment variable that names the data root.
pub(crate) const ENV: &str = "CASEMENT_DATA";
/// The folder the operator's machine already keeps its data in.
const LEGACY: &str = r"B:\casement";

/// Which rule gave the data root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    Env,
    Legacy,
    LocalAppData,
    Temp,
}

/// The data root and the rule that gave it. Pure but for `std::env::temp_dir()`, read only when `LOCALAPPDATA` is unknown.
fn pick(env: Option<&str>, legacy_exists: bool, local_app_data: Option<&Path>) -> (PathBuf, Source) {
    if let Some(value) = env.map(str::trim).filter(|v| !v.is_empty()) {
        let path = Path::new(value);
        if path.is_absolute() {
            return (path.to_path_buf(), Source::Env);
        }
    }
    if legacy_exists {
        return (PathBuf::from(LEGACY), Source::Legacy);
    }
    match local_app_data.filter(|p| p.is_absolute()) {
        Some(base) => (base.join("Casement").join("data"), Source::LocalAppData),
        None => (std::env::temp_dir().join("Casement").join("data"), Source::Temp),
    }
}

/// The data root: `env` (an absolute path) wins; else [`LEGACY`] when it exists; else `<local_app_data>\Casement\data`; with no
/// `local_app_data`, `<temp>\Casement\data` (never a relative path). [`data_root`] calls [`pick`], which also says which rule won.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn choose(env: Option<&str>, legacy_exists: bool, local_app_data: Option<&Path>) -> PathBuf {
    pick(env, legacy_exists, local_app_data).0
}

/// `root` with each of `parts` joined, in order.
pub(crate) fn under(root: &Path, parts: &[&str]) -> PathBuf {
    parts.iter().fold(root.to_path_buf(), |path, part| path.join(part))
}

/// The data root of this run, evaluated once. The line on stderr says where it is and why.
pub(crate) fn data_root() -> &'static Path {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        let env = std::env::var(ENV).ok();
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        let (root, source) = pick(env.as_deref(), Path::new(LEGACY).is_dir(), local.as_deref());
        match source {
            Source::Temp => {
                eprintln!("paths: LOCALAPPDATA is unknown; the data root is {} (set {ENV} to keep it elsewhere)", root.display())
            }
            _ => eprintln!("paths: the data root is {} ({source:?})", root.display()),
        }
        root
    })
}

/// `<data root>\<parts…>`.
pub(crate) fn data(parts: &[&str]) -> PathBuf {
    under(data_root(), parts)
}

/// The root of the downloaded media of this run: the data root.
pub(crate) fn media_root() -> PathBuf {
    data_root().to_path_buf()
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn the_environment_variable_wins_when_it_is_absolute() {
        let local = PathBuf::from(r"C:\Users\x\AppData\Local");
        assert_eq!(choose(Some(r"E:\keep"), true, Some(&local)), PathBuf::from(r"E:\keep"));
        assert_eq!(choose(Some(r"  E:\keep  "), false, Some(&local)), PathBuf::from(r"E:\keep"));
        assert_eq!(pick(Some(r"E:\keep"), true, None).1, Source::Env);
    }

    #[test]
    fn a_relative_or_empty_variable_is_ignored() {
        let local = PathBuf::from(r"C:\Users\x\AppData\Local");
        for bad in ["", "   ", "keep", r"..\keep", r"data\x"] {
            assert_eq!(choose(Some(bad), true, Some(&local)), PathBuf::from(LEGACY), "{bad:?}");
            assert_eq!(choose(Some(bad), false, Some(&local)), local.join("Casement").join("data"), "{bad:?}");
        }
    }

    #[test]
    fn the_operators_folder_is_kept_when_it_exists() {
        let local = PathBuf::from(r"C:\Users\x\AppData\Local");
        assert_eq!(choose(None, true, Some(&local)), PathBuf::from(r"B:\casement"));
        assert_eq!(pick(None, true, Some(&local)).1, Source::Legacy);
    }

    #[test]
    fn another_machine_falls_back_to_the_local_app_data() {
        let local = PathBuf::from(r"C:\Users\x\AppData\Local");
        assert_eq!(choose(None, false, Some(&local)), PathBuf::from(r"C:\Users\x\AppData\Local\Casement\data"));
        assert_eq!(pick(None, false, Some(&local)).1, Source::LocalAppData);
    }

    #[test]
    fn with_no_local_app_data_the_root_is_in_the_temp_folder_never_relative() {
        let (root, source) = pick(None, false, None);
        assert_eq!(source, Source::Temp);
        assert!(root.is_absolute());
        assert!(root.starts_with(std::env::temp_dir()));
        assert!(root.ends_with(Path::new("Casement").join("data")));
        // A relative LOCALAPPDATA is no better than none.
        assert_eq!(pick(None, false, Some(Path::new("relative"))).1, Source::Temp);
    }

    #[test]
    fn parts_are_joined_in_order_and_none_is_the_root() {
        let root = Path::new(r"B:\casement");
        assert_eq!(under(root, &[]), PathBuf::from(r"B:\casement"));
        assert_eq!(under(root, &["kb", "video"]), PathBuf::from(r"B:\casement\kb\video"));
        assert_eq!(under(root, &["database.sqlite"]), PathBuf::from(r"B:\casement\database.sqlite"));
    }
}
