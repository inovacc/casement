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
//! - Their second route, the release page of GitHub as a static endpoint, is not copied: R-6.1 forbids it.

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
        Self { outcome, trigger, code: code.map(str::to_owned), current_version: env!("CARGO_PKG_VERSION").to_owned(), update: None }
    }
}

/// The updater plugin when the build is configured, else an empty plugin in its place (see the module's differences):
/// registered after `single-instance`, which must come first (R-4.5).
pub(crate) fn plugin<R: Runtime>() -> Box<dyn tauri::plugin::Plugin<R>> {
    if Deployment::compiled().configured() {
        Box::new(tauri_plugin_updater::Builder::new().build())
    } else {
        Box::new(tauri::plugin::Builder::<R>::new("casement-updater-off").build())
    }
}

/// One check (R-6.5 to R-6.7): never installs.
#[tauri::command]
pub(crate) async fn update_check(trigger: String, app: AppHandle) -> Outcome {
    let trigger = self::trigger(&trigger);
    let Some(client) = Deployment::compiled().client() else {
        return Outcome::new("not_configured", trigger, Some("update.not_configured"));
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
    let available = Available {
        rid: 0,
        current_version: found.current_version.clone(),
        version: found.version.clone(),
        date: found.date.map(|d| d.to_string()),
        body: found.body.clone(),
        raw_json: found.raw_json.clone(),
    };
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
