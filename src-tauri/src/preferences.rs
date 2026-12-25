use crate::{apps, theme};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};

#[derive(Debug, Clone, Serialize)]
pub(crate) struct SitePermissions {
    id: &'static str,
    name: &'static str,
    page_read: bool,
    page_actions: bool,
    request_control: bool,
    microphone: bool,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct FeatureSettings {
    single_instance: bool,
    content_protection: bool,
    lumi_3: bool,
    lumi_locale: String,
    sites: Vec<SitePermissions>,
}

fn snapshot(settings: &theme::Settings) -> FeatureSettings {
    let sites = apps::APPS
        .iter()
        .filter(|site| site.kind == apps::Kind::Site)
        .map(|site| SitePermissions {
            id: site.id,
            name: site.name,
            page_read: settings.site_capability(site.id, "page_read"),
            page_actions: settings.site_capability(site.id, "page_actions"),
            request_control: settings.site_capability(site.id, "request_control"),
            microphone: settings.site_capability(site.id, "microphone"),
        })
        .collect();
    FeatureSettings {
        single_instance: settings.single_instance(),
        content_protection: settings.content_protection(),
        lumi_3: settings.lumi_3(),
        lumi_locale: settings.lumi_locale(),
        sites,
    }
}

fn read(store: &theme::Store) -> Result<FeatureSettings, String> {
    let settings = store.0.lock().map_err(|_| "Preferences are unavailable right now.".to_owned())?;
    Ok(snapshot(&settings))
}

#[tauri::command]
pub(crate) fn preferences_get(store: State<'_, theme::Store>) -> Result<FeatureSettings, String> {
    read(&store)
}

#[tauri::command]
pub(crate) fn preferences_set_single_instance(enabled: bool, store: State<'_, theme::Store>) -> Result<FeatureSettings, String> {
    let mut settings = store.0.lock().map_err(|_| "Preferences are unavailable right now.".to_owned())?;
    settings.set_single_instance(enabled)?;
    Ok(snapshot(&settings))
}

/// The Lumi 3.0 look of the panel, on or off; the panel reads it when it mounts.
#[tauri::command]
pub(crate) fn preferences_set_lumi_3(enabled: bool, store: State<'_, theme::Store>) -> Result<FeatureSettings, String> {
    let mut settings = store.0.lock().map_err(|_| "Preferences are unavailable right now.".to_owned())?;
    settings.set_lumi_3(enabled)?;
    Ok(snapshot(&settings))
}

/// The language of Lumi's panel; the panel reads it when it mounts.
#[tauri::command]
pub(crate) fn preferences_set_lumi_locale(locale: String, store: State<'_, theme::Store>) -> Result<FeatureSettings, String> {
    let mut settings = store.0.lock().map_err(|_| "Preferences are unavailable right now.".to_owned())?;
    settings.set_lumi_locale(&locale)?;
    Ok(snapshot(&settings))
}

#[tauri::command]
pub(crate) fn preferences_set_content_protection(
    enabled: bool,
    app: AppHandle,
    store: State<'_, theme::Store>,
) -> Result<FeatureSettings, String> {
    // A `Window` with several webviews, not a `WebviewWindow` (the same defect `vault/mod.rs` `owned` had, 2026-11-27).
    let window = app.get_window("main").ok_or_else(|| "The Casement window is not available yet.".to_owned())?;
    let mut settings = store.0.lock().map_err(|_| "Preferences are unavailable right now.".to_owned())?;
    let previous = settings.content_protection();
    window.set_content_protected(enabled).map_err(|e| format!("Casement could not change capture protection ({e})."))?;
    if let Err(error) = settings.set_content_protection(enabled) {
        let _ = window.set_content_protected(previous);
        return Err(error);
    }
    Ok(snapshot(&settings))
}

#[tauri::command]
pub(crate) fn preferences_set_site_capability(
    app_id: String,
    capability: String,
    enabled: bool,
    store: State<'_, theme::Store>,
) -> Result<FeatureSettings, String> {
    let site =
        apps::find(&app_id).filter(|site| site.kind == apps::Kind::Site).ok_or_else(|| "Choose a registered site app.".to_owned())?;
    if !matches!(capability.as_str(), "page_read" | "page_actions" | "request_control" | "microphone") {
        return Err("That site permission is not available.".to_owned());
    }
    let mut settings = store.0.lock().map_err(|_| "Preferences are unavailable right now.".to_owned())?;
    settings.set_site_capability(site.id, &capability, enabled)?;
    Ok(snapshot(&settings))
}
