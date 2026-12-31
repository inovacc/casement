//! Light and dark, the person's choice (`spec/13` section 4.4, R-13.45 to R-13.50, PROPOSED).
//!
//! The choice is `system` (the default), `light` or `dark`. The host keeps it in `settings.json` under the app's data
//! directory, beside `start-page.json` (`dial.rs`), and it goes nowhere else. It is read here at start, before any window
//! exists, so the first frame of each window is already in the resolved mode: the window and its webview are given the
//! `surface/panel` colour of that mode, and the page gets `data-lumi-theme` from an initialization script that runs before
//! its first paint (R-13.47). A change reaches the bar, the start page, the panel and the splash with one event,
//! `theme-changed` (R-13.48).
//!
//! What this file does not do, on purpose (R-13.49): it never calls `Window::set_theme`. On Windows the runtime hands a
//! window's theme to every webview of that window as the webview's colour-scheme preference
//! (`tauri-runtime-wry` 2.11.4, `src/lib.rs` lines 4292-4301 on a theme change and 5063 at creation), so asking for a dark
//! window frame would also change what the remote page webview reports as `prefers-color-scheme`, and a page the host did
//! not write keeps the operating system's preference. The window frame (title bar) therefore stays the operating
//! system's. The host injects no style into the page webview and does not paint its background.
//!
//! The command `/theme` is a distance from R-13.46: it applies the change directly, with no presentation-preference card,
//! because the panel's host interface has no way to draw one (README, "Light and dark").

use serde::Serialize;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::webview::Color;
use tauri::{AppHandle, Emitter, Manager, State};

/// The settings file's name, in the app's data directory.
const FILE: &str = "settings.json";
/// The usage line the panel shows for a wrong argument.
const USAGE: &str = "Use /theme system, /theme light or /theme dark. /theme alone shows the current choice.";

/// The person's choice (R-13.45).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

impl Theme {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    /// The three names, exactly. Anything else is not a theme.
    fn parse(word: &str) -> Option<Self> {
        match word {
            "system" => Some(Self::System),
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            _ => None,
        }
    }
}

/// What a choice resolves to on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Light,
    Dark,
}

impl Mode {
    fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    /// `surface/panel` of the mode (`core/web/tokens/src/tokens.scss`, compiled by the package to `dist/tokens.css`; a test reads that file and compares).
    fn panel(self) -> Color {
        match self {
            Self::Light => Color(0xff, 0xff, 0xff, 0xff),
            Self::Dark => Color(0x18, 0x17, 0x1d, 0xff),
        }
    }
}

/// The first-frame colour of a mode (R-13.47).
pub fn panel_of(mode: Mode) -> Color {
    mode.panel()
}

/// R-13.45: an explicit choice is its own mode; `system` is what the operating system reports, light where it reports none.
pub fn resolve(choice: Theme, os: Option<Mode>) -> Mode {
    match choice {
        Theme::Light => Mode::Light,
        Theme::Dark => Mode::Dark,
        Theme::System => os.unwrap_or(Mode::Light),
    }
}

/// What the text after `/theme` asks for (R-13.46).
#[derive(Debug, PartialEq, Eq)]
pub enum Request {
    /// `/theme` alone: answer with the current choice, change nothing.
    Query,
    Set(Theme),
    /// Any other argument: answer with the usage, change nothing.
    Usage,
}

pub fn parse_args(args: &str) -> Request {
    let word = args.trim().to_lowercase();
    if word.is_empty() {
        return Request::Query;
    }
    Theme::parse(&word).map_or(Request::Usage, Request::Set)
}

/// The languages Lumi's panel has (`shared/specs/lumi/core/web/panel/src/i18n.ts`, type `Locale`).
pub(crate) const LUMI_LOCALES: [&str; 3] = ["en", "es", "pt-BR"];

/// The panel's language for a system language tag (`pt-PT`, `es-419`), by its first part.
fn locale_for(tag: &str) -> Option<&'static str> {
    let language = tag.split('-').next()?.to_ascii_lowercase();
    LUMI_LOCALES.into_iter().find(|l| l.split('-').next() == Some(language.as_str()))
}

/// The first of the person's Windows languages the panel has, `en` when it has none. Read once: Windows asks for a new sign-in to change it.
fn system_locale() -> &'static str {
    static LOCALE: std::sync::LazyLock<&str> = std::sync::LazyLock::new(|| {
        let languages = windows::System::UserProfile::GlobalizationPreferences::Languages();
        languages.ok().and_then(|tags| tags.into_iter().find_map(|tag| locale_for(&tag.to_string()))).unwrap_or("en")
    });
    *LOCALE
}

/// The settings file: every key it holds is kept as it is, so a key another version wrote survives a change of the theme.
#[derive(Debug)]
pub struct Settings {
    path: PathBuf,
    raw: Map<String, Value>,
}

impl Settings {
    /// Reads `settings.json` from `dir`. A missing or unreadable file is an empty one; it is not rewritten here.
    pub fn load(dir: &Path) -> Self {
        let path = dir.join(FILE);
        let raw = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|v| if let Value::Object(map) = v { Some(map) } else { None })
            .unwrap_or_default();
        Self { path, raw }
    }

    /// The stored choice; a value this host does not know reads as `system` and stays in the file until the next choice (R-13.45).
    pub fn theme(&self) -> Theme {
        self.raw.get("theme").and_then(Value::as_str).and_then(Theme::parse).unwrap_or_default()
    }

    /// Writes the whole file to a temporary one beside it and renames it over the real one (as `dial.rs` does); a failed
    /// write leaves the file and the value as they were.
    pub fn set_theme(&mut self, theme: Theme) -> Result<(), String> {
        self.set_key("theme", Value::String(theme.as_str().into()))
    }

    /// Global feature switches are off unless an explicit boolean was saved.
    pub fn single_instance(&self) -> bool {
        self.get_key("single_instance").and_then(Value::as_bool).unwrap_or(false)
    }

    pub fn content_protection(&self) -> bool {
        self.get_key("content_protection").and_then(Value::as_bool).unwrap_or(false)
    }

    /// The Lumi 3.0 look of the panel (specification `32`, flag `q-32-21`): on, until the person turns it off (operator, 2026-12-24:
    /// "lumi 3.0 implementado y funcionando"; `/preference lumi-3 off` brings the earlier look back).
    pub fn lumi_3(&self) -> bool {
        self.get_key("lumi_3").and_then(Value::as_bool).unwrap_or(true)
    }

    pub fn set_lumi_3(&mut self, enabled: bool) -> Result<(), String> {
        self.set_key("lumi_3", Value::Bool(enabled))
    }

    /// The language Lumi's panel is drawn in: one of the panel's own (`en`, `es`, `pt-BR`); the system's until the person chooses.
    pub fn lumi_locale(&self) -> String {
        self.get_key("lumi_locale")
            .and_then(Value::as_str)
            .filter(|l| LUMI_LOCALES.contains(l))
            .map_or_else(|| system_locale().to_owned(), str::to_owned)
    }

    pub fn set_lumi_locale(&mut self, locale: &str) -> Result<(), String> {
        if !LUMI_LOCALES.contains(&locale) {
            return Err(format!("Lumi's panel has no language {locale:?}; it has {}.", LUMI_LOCALES.join(", ")));
        }
        self.set_key("lumi_locale", Value::String(locale.to_owned()))
    }

    /// When unused tabs rest, in minutes until one sleeps and until its page is closed (`rest.rs`); none while the person turned it off.
    pub fn tabs_rest(&self) -> Option<(u64, u64)> {
        let kept = self.get_key("tabs_rest");
        let minutes = |key: &str, usual: u64| kept.and_then(|k| k.get(key)).and_then(Value::as_u64).filter(|m| *m > 0).unwrap_or(usual);
        let on = kept.and_then(|k| k.get("on")).and_then(Value::as_bool).unwrap_or(true);
        on.then(|| (minutes("sleep", crate::rest::USUAL.0), minutes("away", crate::rest::USUAL.1)))
    }

    /// Turns the rest on or off; `limits` changes the minutes, none keeps them.
    pub fn set_tabs_rest(&mut self, on: bool, limits: Option<(u64, u64)>) -> Result<(), String> {
        let mut kept = self.get_key("tabs_rest").and_then(Value::as_object).cloned().unwrap_or_default();
        kept.insert("on".into(), Value::Bool(on));
        if let Some((sleep, away)) = limits {
            kept.insert("sleep".into(), sleep.into());
            kept.insert("away".into(), away.into());
        }
        self.set_key("tabs_rest", Value::Object(kept))
    }

    /// Whether a paired phone may answer what a page waits for (`companion/`); off until the person turns it on.
    pub fn phone_values(&self) -> bool {
        self.get_key("phone_values").and_then(Value::as_bool).unwrap_or(false)
    }

    pub fn set_phone_values(&mut self, on: bool) -> Result<(), String> {
        self.set_key("phone_values", Value::Bool(on))
    }

    pub fn set_single_instance(&mut self, enabled: bool) -> Result<(), String> {
        self.set_key("single_instance", Value::Bool(enabled))
    }

    pub fn set_content_protection(&mut self, enabled: bool) -> Result<(), String> {
        self.set_key("content_protection", Value::Bool(enabled))
    }

    /// Per-site permissions are nested under one key so unrelated settings remain untouched.
    pub fn site_capability(&self, app_id: &str, capability: &str) -> bool {
        self.get_key("site_permissions")
            .and_then(|all| all.get(app_id))
            .and_then(|app| app.get(capability))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    pub fn set_site_capability(&mut self, app_id: &str, capability: &str, enabled: bool) -> Result<(), String> {
        let mut all = self.get_key("site_permissions").and_then(Value::as_object).cloned().unwrap_or_default();
        let mut app = all.get(app_id).and_then(Value::as_object).cloned().unwrap_or_default();
        app.insert(capability.to_owned(), Value::Bool(enabled));
        all.insert(app_id.to_owned(), Value::Object(app));
        self.set_key("site_permissions", Value::Object(all))
    }

    /// One key of the file, whatever wrote it (`map_command.rs` keeps its debug setting here).
    pub fn get_key(&self, key: &str) -> Option<&Value> {
        self.raw.get(key)
    }

    /// Writes one key and keeps every other, the same way as `set_theme`; a failed write leaves the file and the value as they were.
    pub fn set_key(&mut self, key: &str, value: Value) -> Result<(), String> {
        let mut next = self.raw.clone();
        next.insert(key.into(), value);
        let text = serde_json::to_string_pretty(&next).map_err(|e| format!("The setting could not be saved ({e}); nothing changed."))?;
        let save = || -> std::io::Result<()> {
            if let Some(parent) = self.path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let tmp = self.path.with_extension("json.tmp");
            std::fs::write(&tmp, text)?;
            std::fs::rename(&tmp, &self.path)
        };
        save().map_err(|e| format!("The setting could not be saved ({e}); nothing changed."))?;
        self.raw = next;
        Ok(())
    }
}

/// The managed state.
pub struct Store(pub Mutex<Settings>);

/// What every window is told, and what the bar's control and the command answer from.
#[derive(Debug, Clone, Serialize)]
pub struct ThemeState {
    pub choice: &'static str,
    pub mode: &'static str,
}

fn state_of(choice: Theme, mode: Mode) -> ThemeState {
    ThemeState { choice: choice.as_str(), mode: mode.as_str() }
}

/// The note the panel shows after `/theme`, or after a press of the bar's control.
fn describe(choice: Theme, mode: Mode) -> String {
    match choice {
        Theme::System => format!("Theme: system, following the operating system (now {}).", mode.as_str()),
        other => format!("Theme: {}.", other.as_str()),
    }
}

/// The operating system's mode, read from the main window (never set by this host, so it is the system's).
fn os_mode(app: &AppHandle) -> Option<Mode> {
    let window = app.get_window("main").or_else(|| app.get_window("splashscreen"))?;
    window.theme().ok().map(|t| if t == tauri::Theme::Dark { Mode::Dark } else { Mode::Light })
}

fn current(app: &AppHandle, store: &Store) -> Result<(Theme, Mode), String> {
    let choice = store.0.lock().map_err(|_| "The theme is unavailable.".to_owned())?.theme();
    Ok((choice, resolve(choice, os_mode(app))))
}

/// The script every window runs before its page's first paint: for an explicit choice it sets the root attribute (R-13.47);
/// for `system` it sets nothing, and the tokens follow `prefers-color-scheme`. It waits for the root element when the
/// document has none yet.
pub fn init_script(choice: Theme) -> Option<String> {
    let value = match choice {
        Theme::System => return None,
        other => other.as_str(),
    };
    Some(format!(
        "(function(){{var v=\"{value}\";function a(){{var r=document.documentElement;if(r){{r.setAttribute(\"data-lumi-theme\",v);return true}}return false}}\
         if(!a()){{var o=new MutationObserver(function(){{if(a())o.disconnect()}});o.observe(document,{{childList:true}})}}}})();"
    ))
}

/// Gives the window and the bar's or splash's own webview the resolved `surface/panel` colour. The page webview is not touched.
pub fn paint(app: &AppHandle) {
    let Some(store) = app.try_state::<Store>() else { return };
    let Ok((_, mode)) = current(app, &store) else { return };
    for label in ["main", "splashscreen"] {
        if let Some(window) = app.get_window(label) {
            let _ = window.set_background_color(Some(mode.panel()));
        }
        if let Some(webview) = app.get_webview(label) {
            let _ = webview.set_background_color(Some(mode.panel()));
        }
    }
}

/// One event to the host's own windows (R-13.48): the bar, the panel and the splash if it is open. The page webview gets none.
fn announce(app: &AppHandle, state: &ThemeState) {
    for label in ["main", "lumi", "splashscreen"] {
        let _ = app.emit_to(label, "theme-changed", state.clone());
    }
}

/// The person's choice handed to every window, and through the window to every webview in it as its colour-scheme
/// preference, so each application's page is told the theme Casement is in (operator, 2026-12-24: "ajusta el tema para
/// reflejar en todas las apps"). `System` gives the windows back to the operating system. Proven in the live page that
/// day: with Casement in `light` on a dark system, a page still answered `prefers-color-scheme: dark`. A distance from
/// R-13.49, on the operator's word, told to the specification's session.
pub(crate) fn frame(app: &AppHandle, theme: Theme) {
    let asked = match theme {
        Theme::System => None,
        Theme::Light => Some(tauri::Theme::Light),
        Theme::Dark => Some(tauri::Theme::Dark),
    };
    for window in app.windows().values() {
        let _ = window.set_theme(asked);
    }
}

fn apply(app: &AppHandle, store: &Store, theme: Theme) -> Result<ThemeState, String> {
    store.0.lock().map_err(|_| "The theme is unavailable.".to_owned())?.set_theme(theme)?;
    frame(app, theme);
    paint(app);
    let (choice, mode) = current(app, store)?;
    let state = state_of(choice, mode);
    announce(app, &state);
    Ok(state)
}

/// What each window asks for at start, before the first `theme-changed`.
#[tauri::command]
pub async fn theme_get(app: AppHandle, store: State<'_, Store>) -> Result<ThemeState, String> {
    let (choice, mode) = current(&app, &store)?;
    Ok(state_of(choice, mode))
}

/// The bar's control: sets one of the three values.
#[tauri::command]
pub async fn theme_set(value: String, app: AppHandle, store: State<'_, Store>) -> Result<ThemeState, String> {
    let theme = Theme::parse(&value).ok_or_else(|| USAGE.to_owned())?;
    apply(&app, &store, theme)
}

/// The panel's command `/theme`; the answer is the note the panel shows.
#[tauri::command]
pub async fn theme_run(args: String, app: AppHandle, store: State<'_, Store>) -> Result<String, String> {
    match parse_args(&args) {
        Request::Usage => Ok(USAGE.to_owned()),
        Request::Query => {
            let (choice, mode) = current(&app, &store)?;
            Ok(describe(choice, mode))
        }
        Request::Set(theme) => {
            let state = apply(&app, &store, theme)?;
            let mode = if state.mode == "dark" { Mode::Dark } else { Mode::Light };
            Ok(describe(theme, mode))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_paired_phone_answers_no_page_until_the_person_turns_it_on() {
        let dir = std::env::temp_dir().join(format!("casement-phone-values-{}", std::process::id()));
        let mut settings = Settings::load(&dir);
        assert!(!settings.phone_values());
        settings.set_phone_values(true).expect("saved");
        assert!(Settings::load(&dir).phone_values());
        settings.set_phone_values(false).expect("saved");
        assert!(!Settings::load(&dir).phone_values());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_rest_of_tabs_is_on_until_turned_off_and_keeps_its_minutes() {
        let dir = std::env::temp_dir().join(format!("casement-tabs-rest-{}", std::process::id()));
        let mut settings = Settings::load(&dir);
        assert_eq!(settings.tabs_rest(), Some(crate::rest::USUAL));
        settings.set_tabs_rest(true, Some((5, 60))).expect("saved");
        settings.set_tabs_rest(false, None).expect("saved");
        assert_eq!(Settings::load(&dir).tabs_rest(), None);
        settings.set_tabs_rest(true, None).expect("saved");
        assert_eq!(Settings::load(&dir).tabs_rest(), Some((5, 60)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_system_language_takes_the_panels_own_and_any_other_none() {
        for (tag, locale) in [("pt-BR", "pt-BR"), ("pt-PT", "pt-BR"), ("es-419", "es"), ("ES", "es"), ("en-US", "en")] {
            assert_eq!(locale_for(tag), Some(locale), "{tag}");
        }
        for tag in ["", "-", "fr-FR", "est", "e"] {
            assert_eq!(locale_for(tag), None, "{tag:?}");
        }
    }

    /// A fresh folder under the system temporary directory, removed by the test that made it.
    struct Dir(PathBuf);
    impl Dir {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("browser-host-theme-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn no_file_reads_as_system() {
        let dir = Dir::new("none");
        assert_eq!(Settings::load(&dir.0).theme(), Theme::System);
    }

    #[test]
    fn a_choice_round_trips_through_the_file() {
        let dir = Dir::new("round");
        for theme in [Theme::Dark, Theme::Light, Theme::System] {
            let mut s = Settings::load(&dir.0);
            s.set_theme(theme).unwrap();
            assert_eq!(Settings::load(&dir.0).theme(), theme);
        }
    }

    #[test]
    fn an_unknown_value_reads_as_system_and_is_not_rewritten_until_a_choice() {
        let dir = Dir::new("unknown");
        let file = dir.0.join(FILE);
        std::fs::write(&file, r#"{"theme":"sepia","other":1}"#).unwrap();
        let mut s = Settings::load(&dir.0);
        assert_eq!(s.theme(), Theme::System);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), r#"{"theme":"sepia","other":1}"#, "reading must not rewrite the file");
        s.set_theme(Theme::Dark).unwrap();
        let after: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(after["theme"], "dark");
        assert_eq!(after["other"], 1, "another key survives a change of the theme");
    }

    #[test]
    fn a_file_that_is_not_an_object_reads_as_system() {
        let dir = Dir::new("junk");
        std::fs::write(dir.0.join(FILE), "[1,2").unwrap();
        assert_eq!(Settings::load(&dir.0).theme(), Theme::System);
    }

    #[test]
    fn a_failed_write_keeps_the_value() {
        let dir = Dir::new("fail");
        let mut s = Settings::load(&dir.0);
        s.set_theme(Theme::Dark).unwrap();
        // The temporary file's name is taken by a folder, so the write cannot happen.
        std::fs::create_dir(dir.0.join("settings.json.tmp")).unwrap();
        assert!(s.set_theme(Theme::Light).is_err());
        assert_eq!(s.theme(), Theme::Dark);
    }

    #[test]
    fn the_arguments_are_parsed_as_the_command_says() {
        assert_eq!(parse_args(""), Request::Query);
        assert_eq!(parse_args("   "), Request::Query);
        assert_eq!(parse_args("system"), Request::Set(Theme::System));
        assert_eq!(parse_args("light"), Request::Set(Theme::Light));
        assert_eq!(parse_args(" Dark "), Request::Set(Theme::Dark));
        assert_eq!(parse_args("sepia"), Request::Usage);
        assert_eq!(parse_args("dark now"), Request::Usage);
    }

    #[test]
    fn system_follows_the_os_and_is_light_when_none_is_reported() {
        assert_eq!(resolve(Theme::System, Some(Mode::Dark)), Mode::Dark);
        assert_eq!(resolve(Theme::System, Some(Mode::Light)), Mode::Light);
        assert_eq!(resolve(Theme::System, None), Mode::Light);
        assert_eq!(resolve(Theme::Dark, Some(Mode::Light)), Mode::Dark);
        assert_eq!(resolve(Theme::Light, Some(Mode::Dark)), Mode::Light);
    }

    #[test]
    fn the_first_paint_script_sets_the_attribute_only_for_an_explicit_choice() {
        assert!(init_script(Theme::System).is_none());
        assert!(init_script(Theme::Dark).unwrap().contains("var v=\"dark\""));
        assert!(init_script(Theme::Light).unwrap().contains("var v=\"light\""));
    }

    #[test]
    fn the_answers_name_the_choice() {
        assert_eq!(describe(Theme::Dark, Mode::Dark), "Theme: dark.");
        assert!(describe(Theme::System, Mode::Dark).contains("system"));
        assert!(describe(Theme::System, Mode::Dark).contains("dark"));
    }

    // ---- contrast (R-13.50) ------------------------------------------------------------------------------------------

    const TOKENS: &str = include_str!("../../shared/specs/lumi/core/web/tokens/dist/tokens.css");

    /// The `--lumi-*` colours of the block that starts at `header`, as (name, r, g, b).
    fn block(header: &str) -> Vec<(String, [u8; 3])> {
        let start = TOKENS.find(header).unwrap_or_else(|| panic!("{header} not found in tokens.css"));
        let body = &TOKENS[start..];
        let body = &body[body.find('{').unwrap() + 1..];
        let body = &body[..body.find('}').unwrap()];
        body.lines()
            .filter_map(|line| {
                let line = line.trim();
                let (name, value) = line.strip_prefix("--lumi-")?.split_once(':')?;
                let hex = value.trim().strip_suffix(';')?.trim().strip_prefix('#')?;
                if hex.len() != 6 {
                    return None;
                }
                let n = u32::from_str_radix(hex, 16).ok()?;
                Some((name.to_owned(), [(n >> 16) as u8, (n >> 8) as u8, n as u8]))
            })
            .collect()
    }

    /// The tokens of a mode: the light block, with the dark block over it for dark.
    fn tokens(mode: Mode) -> std::collections::HashMap<String, [u8; 3]> {
        let mut map: std::collections::HashMap<_, _> = block(":root {").into_iter().collect();
        if mode == Mode::Dark {
            map.extend(block(":root[data-lumi-theme=dark]")); // sass writes the attribute value without quotes
        }
        map
    }

    fn luminance(c: [u8; 3]) -> f64 {
        let lin = |v: u8| {
            let s = f64::from(v) / 255.0;
            if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
    }

    fn ratio(a: [u8; 3], b: [u8; 3]) -> f64 {
        let (la, lb) = (luminance(a), luminance(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    /// Every text/background pair this example's own styles draw (`src/styles.css`, `src/dial.css`, `src/splash.scss`), as
    /// (text token, background token, where). All are text of under 24 px, so 4.5:1 applies.
    const PAIRS: &[(&str, &str, &str)] = &[
        ("text", "surface-panel", "bar, dial inputs and buttons, splash"),
        ("text", "surface-card", "start page, bar buttons and field, theme control"),
        ("text", "surface-card-hi", "dial button hover"),
        ("muted", "surface-card", "dial hint, splash line"),
        ("muted", "surface-panel", "dial form labels"),
        ("muted", "info-bg", "dial note"),
        ("muted", "neutral-bg", "dial tile letter"),
        ("err", "err-bg", "bar error line"),
        ("on-accent", "accent", "dial accent button"),
        ("accent-text", "surface-panel", "dial pager dot on"),
        ("surface-card", "err", "dial remove button"),
        ("token-fg", "token-bg", "dial tile badge"),
    ];

    #[test]
    fn the_first_frame_colours_are_the_tokens_surface_panel() {
        for (mode, painted) in [(Mode::Light, Mode::Light.panel()), (Mode::Dark, Mode::Dark.panel())] {
            let panel = tokens(mode)["surface-panel"];
            assert_eq!([painted.0, painted.1, painted.2], panel, "{mode:?}");
        }
    }

    #[test]
    fn every_text_and_background_pair_the_host_draws_is_4_5_to_1_in_both_modes() {
        let mut low = Vec::new();
        for mode in [Mode::Light, Mode::Dark] {
            let t = tokens(mode);
            for (fg, bg, where_) in PAIRS {
                let (f, b) = (t.get(*fg).unwrap_or_else(|| panic!("no token {fg}")), t.get(*bg).unwrap_or_else(|| panic!("no token {bg}")));
                let r = ratio(*f, *b);
                if r < 4.5 {
                    low.push(format!("{mode:?}: {fg} on {bg} = {r:.2}:1 ({where_})"));
                }
            }
        }
        assert!(low.is_empty(), "below 4.5:1:\n{}", low.join("\n"));
    }
}
