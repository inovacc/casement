//! The start page's store: the tiles (a title and an http or https address each), the search engine and the side of the grid,
//! in one JSON file under the app's data directory. It is loaded at start and written after each change; a change that cannot
//! be written is refused and leaves the list as it was, and the bar is told why. A host application's speed dial is the model;
//! thumbnails, icons, Lumi's stars and the dashboard are not part of this example.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{State, Url};

/// The most tiles the list holds, the most characters of a title, and the sides of the grid (N by N cells).
const MAX_TILES: usize = 120;
const TITLE_CHARS: usize = 80;
const GRID: std::ops::RangeInclusive<u8> = 3..=6;
const DEFAULT_GRID: u8 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    #[default]
    Google,
    Bing,
    DuckDuckGo,
    Brave,
}

impl Engine {
    /// The address of the engine's results page for `query`.
    pub fn search_url(self, query: &str) -> Url {
        let base = match self {
            Self::Google => "https://www.google.com/search",
            Self::Bing => "https://www.bing.com/search",
            Self::DuckDuckGo => "https://duckduckgo.com/",
            Self::Brave => "https://search.brave.com/search",
        };
        let mut url = Url::parse(base).expect("a constant address");
        url.query_pairs_mut().append_pair("q", query.trim());
        url
    }

    pub fn parse(name: &str) -> Result<Self, String> {
        match name {
            "google" => Ok(Self::Google),
            "bing" => Ok(Self::Bing),
            "duckduckgo" => Ok(Self::DuckDuckGo),
            "brave" => Ok(Self::Brave),
            other => Err(format!("There is no search engine called {other}.")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tile {
    pub id: String,
    pub title: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    /// The number the next tile's id is made from (an id is `t` and digits).
    next: u64,
    engine: Engine,
    grid: u8,
    tiles: Vec<Tile>,
}

impl Default for Saved {
    fn default() -> Self {
        Self { next: 1, engine: Engine::default(), grid: DEFAULT_GRID, tiles: Vec::new() }
    }
}

/// The host of an address without a leading `www.`: what a tile with no title is called.
fn site_of(url: &str) -> String {
    Url::parse(url).ok().and_then(|u| u.host_str().map(|h| h.strip_prefix("www.").unwrap_or(h).to_owned())).unwrap_or_default()
}

/// A title as it is kept: no control characters, spaces collapsed, at most [`TITLE_CHARS`] characters.
fn clean_title(raw: &str) -> String {
    let flat: String = raw.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    flat.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(TITLE_CHARS).collect()
}

/// The address a tile may hold: what the bar admits (`crate::normalize`), but web addresses only and no credentials.
pub fn admit(typed: &str) -> Result<Url, String> {
    let url = crate::normalize(typed)?;
    if !matches!(url.scheme(), "http" | "https") || !url.username().is_empty() || url.password().is_some() {
        return Err("Only http and https addresses without a password go on the start page.".into());
    }
    Ok(url)
}

/// What the page webview of the bar draws: a tile with the word it falls back to when it has no title.
#[derive(Serialize)]
pub struct TileView {
    id: String,
    title: String,
    url: String,
    site: String,
}

#[derive(Serialize)]
pub struct View {
    tiles: Vec<TileView>,
    engine: Engine,
    grid: u8,
    /// One line when the saved file could not be read, else nothing.
    notice: Option<String>,
}

pub struct Dial {
    path: PathBuf,
    state: Saved,
    notice: Option<String>,
}

impl Dial {
    /// Loads the file. A missing file is an empty list; a file that cannot be read is an empty list too, and the file is
    /// copied aside first so the next save does not destroy it (the notice says so).
    pub fn load(dir: PathBuf) -> Self {
        let path = dir.join("start-page.json");
        let mut notice = None;
        let state = match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<Saved>(&text) {
                Ok(s) if GRID.contains(&s.grid) => s,
                _ => {
                    let aside = path.with_extension("json.unreadable");
                    notice = Some(match std::fs::copy(&path, &aside) {
                        Ok(_) => "The saved start page could not be read, so the list started empty. The old file was kept as start-page.json.unreadable.".to_owned(),
                        Err(e) => format!("The saved start page could not be read and could not be kept aside ({e}); the list started empty."),
                    });
                    Saved::default()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Saved::default(),
            Err(e) => {
                notice = Some(format!("The saved start page could not be opened ({e}); the list started empty."));
                Saved::default()
            }
        };
        Self { path, state, notice }
    }

    pub fn tile_url(&self, id: &str) -> Result<String, String> {
        self.state.tiles.iter().find(|t| t.id == id).map(|t| t.url.clone()).ok_or_else(|| "That tile no longer exists.".to_owned())
    }

    pub fn engine(&self) -> Engine {
        self.state.engine
    }

    /// Applies `f` to a copy, writes the copy whole to a temporary file beside the real one and renames it over it, and only
    /// then keeps the copy: a failed write leaves both the list and the file as they were, and says so.
    fn change<R>(&mut self, f: impl FnOnce(&mut Saved) -> Result<R, String>) -> Result<R, String> {
        let mut next = self.state.clone();
        let out = f(&mut next)?;
        let text = serde_json::to_string_pretty(&next).map_err(|e| format!("The start page could not be saved ({e}); nothing changed."))?;
        let save = || -> std::io::Result<()> {
            if let Some(parent) = self.path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let tmp = self.path.with_extension("json.tmp");
            std::fs::write(&tmp, text)?;
            std::fs::rename(&tmp, &self.path)
        };
        save().map_err(|e| format!("The start page could not be saved ({e}); nothing changed."))?;
        self.state = next;
        self.notice = None;
        Ok(out)
    }

    fn view(&self) -> View {
        View {
            tiles: self
                .state
                .tiles
                .iter()
                .map(|t| TileView { id: t.id.clone(), title: t.title.clone(), url: t.url.clone(), site: site_of(&t.url) })
                .collect(),
            engine: self.state.engine,
            grid: self.state.grid,
            notice: self.notice.clone(),
        }
    }
}

pub struct Store(pub Mutex<Dial>);

fn locked<'a>(store: &'a Store) -> Result<std::sync::MutexGuard<'a, Dial>, String> {
    store.0.lock().map_err(|_| "The start page is unavailable.".to_owned())
}

#[tauri::command]
pub async fn dial_list(store: State<'_, Store>) -> Result<View, String> {
    Ok(locked(&store)?.view())
}

#[tauri::command]
pub async fn dial_add(title: String, url: String, store: State<'_, Store>) -> Result<View, String> {
    let url = admit(&url)?;
    let mut dial = locked(&store)?;
    dial.change(|s| {
        if s.tiles.len() >= MAX_TILES {
            return Err("The start page is full.".into());
        }
        let id = format!("t{}", s.next);
        s.next += 1;
        s.tiles.push(Tile { id, title: clean_title(&title), url: url.to_string() });
        Ok(())
    })?;
    Ok(dial.view())
}

#[tauri::command]
pub async fn dial_edit(id: String, title: String, url: String, store: State<'_, Store>) -> Result<View, String> {
    let url = admit(&url)?;
    let mut dial = locked(&store)?;
    dial.change(|s| {
        let tile = s.tiles.iter_mut().find(|t| t.id == id).ok_or("That tile no longer exists.")?;
        tile.title = clean_title(&title);
        tile.url = url.to_string();
        Ok(())
    })?;
    Ok(dial.view())
}

#[tauri::command]
pub async fn dial_remove(id: String, store: State<'_, Store>) -> Result<View, String> {
    let mut dial = locked(&store)?;
    dial.change(|s| {
        let at = s.tiles.iter().position(|t| t.id == id).ok_or("That tile no longer exists.")?;
        s.tiles.remove(at);
        Ok(())
    })?;
    Ok(dial.view())
}

/// The tile goes to place `index` (counted over the whole list, not the page), the others make room.
#[tauri::command]
pub async fn dial_move(id: String, index: usize, store: State<'_, Store>) -> Result<View, String> {
    let mut dial = locked(&store)?;
    dial.change(|s| {
        let at = s.tiles.iter().position(|t| t.id == id).ok_or("That tile no longer exists.")?;
        let tile = s.tiles.remove(at);
        s.tiles.insert(index.min(s.tiles.len()), tile);
        Ok(())
    })?;
    Ok(dial.view())
}

/// The engine of the search box and the side of the grid; each is changed only when given.
#[tauri::command]
pub async fn dial_settings(engine: Option<String>, grid: Option<u8>, store: State<'_, Store>) -> Result<View, String> {
    let engine = engine.as_deref().map(Engine::parse).transpose()?;
    if let Some(g) = grid {
        if !GRID.contains(&g) {
            return Err("The grid is from 3 by 3 to 6 by 6.".into());
        }
    }
    let mut dial = locked(&store)?;
    dial.change(|s| {
        if let Some(e) = engine {
            s.engine = e;
        }
        if let Some(g) = grid {
            s.grid = g;
        }
        Ok(())
    })?;
    Ok(dial.view())
}
