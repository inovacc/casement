//! The update of Casement (`tauri/spec/06-update.md` R-6.1 to R-6.8, `04-startup.md` R-4.4), the route other InovaCC applications' own
//! `self_update.rs` take: the InovaCC update control plane through the ecosystem's client `update`
//! (submodule `shared/update`), its link manifest handed to the official `updater` plugin over the client's loopback
//! listener, so the plugin keeps the artifact's signature check and the install.
//!
//! Deployment values are read at build time (R-6.3): `CASEMENT_UPDATE_HOST`, `CASEMENT_UPDATE_LINK_ID` and, optionally,
//! `CASEMENT_UPDATE_SIGNER_PUBKEY`, `CASEMENT_UPDATE_CHANNEL`, `CASEMENT_UPDATE_BASE_URL`, none of them secret.
//! The control plane's HMAC secret is never compiled in (2026-12-04, the platform session's finding, the same defect as
//! another application's update secret: a build made with `CASEMENT_UPDATE_HMAC_SECRET` set carried the secret in its
//! binary). It is read when it is needed from this computer's Credential Manager, the generic entry [`SECRET_TARGET`],
//! which whoever installs Casement writes (the credential-delivery tool, once it exists); it is held for one check and wiped.
//! Without the host, the secret or the link id a check answers `not_configured` and makes no request; the updater plugin
//! is then not registered either (`plugin`), because its configuration needs the release key.
//!
//! Differences from the standard, on purpose until Casement is enrolled (`shared/specs/tauri/docs/guides/new-app-manual.md`
//! §4, steps only the operator takes):
//! - **The link id is a build value, not a constant** (R-6.3 allows a constant): the link does not exist yet.
//! - **`plugins.updater` is not in `tauri.conf.json`** (R-6.2): its `pubkey` is the release key, which does not exist yet; an
//!   enrolled build gets it with the key and registers the plugin.
//! - **Not yet: the schedule (R-6.9) and the settings line (R-6.14)**; the manual check is Lumi's `/update`.
//! - The release page of GitHub as a static endpoint (R-6.1 forbids it) is now **the route in use**: the owner's decision of
//!   2026-12-09 ("copy the auto-update the reference application already has"). `plugins.updater` in `tauri.conf.json` carries
//!   the minisign public key and `https://github.com/inovacc/casement/releases/latest/download/latest.json`, as the reference
//!   application's `crates/app/tauri.conf.json:59-65` does; the plugin verifies the installer's signature and installs it
//!   (`github_check`, `update_run`). The control-plane code above stays and answers only a build configured with a host, a
//!   link id and a secret (`Deployment::configured`), which no build is today.
//! - A **portable** copy (no NSIS uninstaller beside the executable, `installed_beside`) never installs: it says a newer
//!   version exists and where the portable zip is. The reference application has no such detection; this one is Casement's.

use serde::Serialize;
use tauri::{AppHandle, Manager as _, Runtime};

/// The control plane's host for a new build (R-6.12).
const DEFAULT_HOST: &str = "app.inovacc.dev";

/// A check's trigger (R-6.5): any value but the three is `manual`.
pub(crate) fn trigger(raw: &str) -> &'static str {
    match raw {
        "startup" => "startup",
        "scheduled" => "scheduled",
        _ => "manual",
    }
}

/// A build value, absent when unset or blank.
fn value(raw: Option<&'static str>) -> Option<&'static str> {
    raw.map(str::trim).filter(|v| !v.is_empty())
}

/// The Credential Manager entry that holds the update control plane's HMAC secret on this computer.
pub(crate) const SECRET_TARGET: &str = "InovaCC.Casement.Update";

/// The secret from [`SECRET_TARGET`], or `None` when there is none or it is not text. Never logged.
fn stored_secret() -> Option<zeroize::Zeroizing<String>> {
    let blob = crate::credential::os_read(SECRET_TARGET).ok().flatten()?;
    let text = std::str::from_utf8(&blob).ok()?.trim();
    (!text.is_empty()).then(|| zeroize::Zeroizing::new(text.to_owned()))
}

/// The values this build was compiled with (R-6.3), and the secret read from this computer.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Deployment {
    pub host: Option<&'static str>,
    pub secret: Option<zeroize::Zeroizing<String>>,
    pub link: Option<&'static str>,
    pub signer: Option<&'static str>,
    pub channel: Option<&'static str>,
    pub base_url: Option<&'static str>,
}

impl std::fmt::Debug for Deployment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Deployment")
            .field("host", &self.host)
            .field("secret", &self.secret.as_ref().map(|_| "<redacted>"))
            .field("link", &self.link)
            .finish_non_exhaustive()
    }
}

impl Deployment {
    pub(crate) fn compiled() -> Self {
        Self {
            host: value(option_env!("CASEMENT_UPDATE_HOST")),
            secret: stored_secret(),
            link: value(option_env!("CASEMENT_UPDATE_LINK_ID")),
            signer: value(option_env!("CASEMENT_UPDATE_SIGNER_PUBKEY")),
            channel: value(option_env!("CASEMENT_UPDATE_CHANNEL")),
            base_url: value(option_env!("CASEMENT_UPDATE_BASE_URL")),
        }
    }

    /// Host, secret and link are all there: the build may ask the control plane.
    pub(crate) fn configured(&self) -> bool {
        self.host.is_some() && self.secret.is_some() && self.link.is_some()
    }

    /// The client, or `None` for an unconfigured build or one whose values fail the client's validation (logged).
    fn client(&self) -> Option<update::UpdateClient> {
        if !self.configured() {
            return None;
        }
        let mut builder = update::UpdateClient::builder()
            .host(self.host.unwrap_or(DEFAULT_HOST))
            .app_id(self.link.unwrap_or_default())
            .hmac_secret(self.secret.as_deref().map(String::as_str).unwrap_or_default());
        if let Some(signer) = self.signer {
            builder = builder.signer_pubkey(signer);
        }
        if let Some(channel) = self.channel {
            builder = builder.channel(channel);
        }
        if let Some(base_url) = self.base_url {
            builder = builder.base_url(base_url);
        }
        match builder.build() {
            Ok(client) => Some(client),
            Err(error) => {
                eprintln!("update: the build's update values fail validation ({error}); treated as not configured");
                None
            }
        }
    }
}

/// What a check answers (R-6.6): one outcome, the client's stable code for every outcome but `available` and
/// `up_to_date`, and for `available` the plugin's handle the frontend wraps in its `Update` class (R-6.7).
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Outcome {
    pub outcome: &'static str,
    pub trigger: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    pub current_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update: Option<Available>,
    /// A sentence for the person, set when the outcome has nothing to install (a portable copy: where the zip is).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// The metadata `@tauri-apps/plugin-updater`'s `Update` class is built from.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Available {
    pub rid: u32,
    pub current_version: String,
    pub version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    pub raw_json: serde_json::Value,
}

impl Outcome {
    fn new(outcome: &'static str, trigger: &'static str, code: Option<&str>) -> Self {
        Self {
            outcome,
            trigger,
            code: code.map(str::to_owned),
            current_version: env!("CARGO_PKG_VERSION").to_owned(),
            update: None,
            message: None,
        }
    }
}

/// The updater plugin, configured by `plugins.updater` in `tauri.conf.json` (public key and the GitHub endpoint):
/// registered after `single-instance`, which must come first (R-4.5).
pub(crate) fn plugin<R: Runtime>() -> Box<dyn tauri::plugin::Plugin<R>> {
    Box::new(tauri_plugin_updater::Builder::new().build())
}

/// The installer the NSIS bundle writes into the install folder; a folder without it holds a portable copy.
const UNINSTALLER: &str = "uninstall.exe";

/// `true` when `dir` (the executable's folder) holds the NSIS uninstaller, that is, Casement was installed by its installer.
fn installed_beside(dir: &std::path::Path) -> bool {
    dir.join(UNINSTALLER).is_file()
}

/// `true` when this executable is not an installed one. An executable whose folder cannot be read is treated as portable:
/// the safe side, since a portable copy only reports.
fn is_portable() -> bool {
    std::env::current_exe().ok().and_then(|exe| exe.parent().map(installed_beside)).is_none_or(|installed| !installed)
}

/// Where the portable zip of `version` is (`task package:portable` names it `Casement_<version>_windows_x64-portable.zip`),
/// or `None` when `version` holds a character a release tag does not: it comes from the network and goes into a link.
fn portable_zip_url(version: &str) -> Option<String> {
    let clean = !version.is_empty()
        && version.len() <= 64
        && version.starts_with(|c: char| c.is_ascii_digit())
        && version.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'));
    clean.then(|| format!("https://github.com/inovacc/casement/releases/download/v{version}/Casement_{version}_windows_x64-portable.zip"))
}

/// What a portable copy says about a newer version: it does not install itself.
fn portable_sentence(version: &str) -> String {
    match portable_zip_url(version) {
        Some(url) => format!("Version {version} is available. This copy is portable and does not update itself: download {url} and unpack it over this folder."),
        None => format!("Version {version} is available. This copy is portable and does not update itself: download the portable zip from https://github.com/inovacc/casement/releases/latest."),
    }
}

/// The sentence `/update check` answers.
fn check_sentence(current: &str, newest: Option<&str>, portable: bool) -> String {
    match newest {
        None => format!("Casement {current} is the newest version."),
        Some(v) if portable => format!("Casement {current} is running. {}", portable_sentence(v)),
        Some(v) => format!("Casement {current} is running; version {v} is available. Type /update install to install it."),
    }
}

/// The updater plugin's check against the GitHub endpoint of `plugins.updater`: the newer release, or `None`.
async fn github_check(app: &AppHandle) -> Result<Option<tauri_plugin_updater::Update>, String> {
    use tauri_plugin_updater::UpdaterExt as _;
    app.updater().map_err(|e| e.to_string())?.check().await.map_err(|e| e.to_string())
}

fn describe(found: &tauri_plugin_updater::Update, rid: u32) -> Available {
    Available {
        rid,
        current_version: found.current_version.clone(),
        version: found.version.clone(),
        date: found.date.map(|d| d.to_string()),
        body: found.body.clone(),
        raw_json: found.raw_json.clone(),
    }
}

/// `/update [check | install]`, typed in the Lumi panel: what it found, or what it did, in plain sentences.
#[tauri::command]
pub(crate) async fn update_run(args: String, app: AppHandle) -> String {
    let current = env!("CARGO_PKG_VERSION");
    let verb = args.trim().to_ascii_lowercase();
    if !matches!(verb.as_str(), "" | "check" | "install") {
        return format!("/update knows check and install; not `{}`.", args.trim());
    }
    let found = match github_check(&app).await {
        Ok(found) => found,
        Err(error) => {
            eprintln!("update: the check failed: {error}");
            return format!("Casement {current} could not check for a newer version: {error}");
        }
    };
    let portable = is_portable();
    if verb != "install" {
        return check_sentence(current, found.as_ref().map(|f| f.version.as_str()), portable);
    }
    let Some(found) = found else { return check_sentence(current, None, portable) };
    if portable {
        return check_sentence(current, Some(&found.version), true);
    }
    match found.download_and_install(|_, _| {}, || {}).await {
        Ok(()) => {
            // The restart ends this instance before the panel can answer: a program that asked through the agent channel is
            // answered here, first (BUGS B-update-install-no-agent-reply).
            crate::agent_lumi::answer_all(
                &app,
                &format!(
                    "Casement {current} installed version {} and is restarting into it; /update check on the new instance says which version runs.",
                    found.version
                ),
            );
            app.restart();
        }
        Err(error) => {
            eprintln!("update: the install failed: {error}");
            format!("Casement {current} could not install version {}: {error}", found.version)
        }
    }
}

/// One check (R-6.5 to R-6.7): never installs. A build configured for the control plane asks it; every other build asks GitHub.
#[tauri::command]
pub(crate) async fn update_check(trigger: String, app: AppHandle) -> Outcome {
    let trigger = self::trigger(&trigger);
    let Some(client) = Deployment::compiled().client() else {
        return match github_check(&app).await {
            Ok(None) => Outcome::new("up_to_date", trigger, None),
            Ok(Some(found)) if is_portable() => {
                Outcome { message: Some(portable_sentence(&found.version)), ..Outcome::new("portable_available", trigger, None) }
            }
            Ok(Some(found)) => {
                let available = describe(&found, 0);
                let rid = app.resources_table().add(found);
                Outcome { update: Some(Available { rid, ..available }), ..Outcome::new("available", trigger, None) }
            }
            Err(error) => {
                eprintln!("update: the GitHub check failed: {error}");
                Outcome::new("unavailable", trigger, Some("update.unreachable"))
            }
        };
    };
    let manifest = match client.fetch_link_manifest().await {
        Ok(Some(manifest)) => manifest,
        Ok(None) => return Outcome::new("unavailable", trigger, Some("update.no_manifest")),
        Err(error) => {
            eprintln!("update: the link manifest failed: {error}");
            return Outcome::new("unavailable", trigger, Some(error.code()));
        }
    };
    match check_through_plugin(&app, manifest.raw().to_vec()).await {
        Ok(None) => Outcome::new("up_to_date", trigger, None),
        Ok(Some(found)) => Outcome { update: Some(found), ..Outcome::new("available", trigger, None) },
        Err(error) => {
            eprintln!("update: the plugin refused the manifest: {error}");
            Outcome::new("unavailable", trigger, Some("update.manifest_rejected"))
        }
    }
}

/// R-6.2: serve the manifest once on loopback and let the plugin check it; an available update is kept in the
/// resources table for the frontend's `Update` class.
async fn check_through_plugin(app: &AppHandle, raw: Vec<u8>) -> Result<Option<Available>, String> {
    use tauri_plugin_updater::UpdaterExt as _;
    let served = update::ServedManifest::start(raw).map_err(|e| e.to_string())?;
    let endpoint = tauri::Url::parse(served.url()).map_err(|e| e.to_string())?;
    let found = app
        .updater_builder()
        .endpoints(vec![endpoint])
        .map_err(|e| e.to_string())?
        .build()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| e.to_string())?;
    drop(served);
    let Some(found) = found else { return Ok(None) };
    let available = describe(&found, 0);
    let rid = app.resources_table().add(found);
    Ok(Some(Available { rid, ..available }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_trigger_is_one_of_three_and_anything_else_is_manual() {
        assert_eq!(trigger("startup"), "startup");
        assert_eq!(trigger("scheduled"), "scheduled");
        for other in ["manual", "", "Startup", "cron", " startup"] {
            assert_eq!(trigger(other), "manual", "{other:?}");
        }
    }

    #[test]
    fn a_build_without_host_secret_or_link_is_not_configured_and_builds_no_client() {
        let full = Deployment {
            host: Some(DEFAULT_HOST),
            secret: Some(zeroize::Zeroizing::new("x".to_owned())),
            link: Some("6f1c2a7e-4b8d-4c3e-9a51-0d2f7b6e8c14"),
            signer: None,
            channel: None,
            base_url: None,
        };
        assert!(full.configured());
        assert!(!format!("{full:?}").contains("\"x\""), "the secret is never in a Debug line");
        for missing in [
            Deployment { host: None, ..full.clone() },
            Deployment { secret: None, ..full.clone() },
            Deployment { link: None, ..full.clone() },
        ] {
            assert!(!missing.configured());
            assert!(missing.client().is_none());
        }
        assert_eq!(value(Some("  ")), None);
        assert_eq!(value(Some(" x ")), Some("x"));
    }

    #[test]
    fn a_folder_is_an_install_only_when_the_nsis_uninstaller_is_a_file_in_it() {
        let folder = crate::stores::TestFolder::new("updates-portable");
        std::fs::create_dir_all(&folder.0).unwrap();
        assert!(!installed_beside(&folder.0), "an empty folder is portable");
        assert!(!installed_beside(&folder.0.join("missing")), "a folder that is not there is portable");
        std::fs::create_dir(folder.0.join(UNINSTALLER)).unwrap();
        assert!(!installed_beside(&folder.0), "a folder named like the uninstaller is not the uninstaller");
        std::fs::remove_dir(folder.0.join(UNINSTALLER)).unwrap();
        std::fs::write(folder.0.join(UNINSTALLER), b"x").unwrap();
        assert!(installed_beside(&folder.0));
    }

    #[test]
    fn the_portable_zip_link_is_made_only_from_a_version_a_release_tag_can_hold() {
        assert_eq!(
            portable_zip_url("0.2.1").as_deref(),
            Some("https://github.com/inovacc/casement/releases/download/v0.2.1/Casement_0.2.1_windows_x64-portable.zip")
        );
        assert!(portable_zip_url("0.2.1-rc.1+b5").is_some());
        assert!(portable_zip_url(&format!("1{}", "0".repeat(63))).is_some(), "64 characters is the longest");
        assert!(portable_zip_url(&format!("1{}", "0".repeat(64))).is_none(), "65 characters is refused");
        for bad in ["", "v0.2.1", "0.2.1/../x", "0.2.1 ", "0.2.1?x=1", "0.2.1\n", "-1"] {
            assert!(portable_zip_url(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn the_sentences_say_the_current_version_the_newest_and_what_a_portable_copy_does() {
        assert_eq!(check_sentence("0.2.1", None, false), "Casement 0.2.1 is the newest version.");
        assert_eq!(check_sentence("0.2.1", None, true), "Casement 0.2.1 is the newest version.");
        let installed = check_sentence("0.2.1", Some("0.2.2"), false);
        assert!(installed.contains("0.2.1") && installed.contains("0.2.2") && installed.contains("/update install"));
        let portable = check_sentence("0.2.1", Some("0.2.2"), true);
        assert!(portable.contains("portable") && portable.contains("Casement_0.2.2_windows_x64-portable.zip"));
        assert!(!portable.contains("/update install"));
        assert!(portable_sentence("0.2.2/..").contains("releases/latest"), "a version that cannot make a link points at the release page");
    }

    #[test]
    fn the_outcome_carries_the_code_except_when_an_update_is_known() {
        let json = serde_json::to_value(Outcome::new("not_configured", "startup", Some("update.not_configured"))).unwrap_or_default();
        assert_eq!(json["outcome"], "not_configured");
        assert_eq!(json["code"], "update.not_configured");
        assert_eq!(json["current_version"], env!("CARGO_PKG_VERSION"));
        assert!(json.get("update").is_none());
        let json = serde_json::to_value(Outcome::new("up_to_date", "manual", None)).unwrap_or_default();
        assert!(json.get("code").is_none());
    }
}
