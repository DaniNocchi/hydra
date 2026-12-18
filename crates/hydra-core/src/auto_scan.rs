//! autoscan fork: the automatic scan's settings and its cheap parts.
//!
//! The automatic scan links library games to their executables and adds
//! the games it finds that Hydra's catalogue knows (the scan's
//! `add_to_library: true`); anything the catalogue doesn't know is left
//! alone, and so are games the player removed. What keeps it cheap:
//! - an index of the watched folders and the folders right inside them, with
//!   their modification times, saved in the database: the periodic scan
//!   lists those folders (a few dozen entries) and walks only the ones that
//!   are new or changed since the last look;
//! - a folder notification walks only the game folder that changed.
//!
//! The settings live in the user preferences under `autoScan`:
//! `{ enabled, ask, folders, intervalMinutes, uninstallMinutes }`. Missing values
//! take the defaults, so a later tool outside the app can write the same
//! object.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::UNIX_EPOCH;

use hydra_db::Db;
use serde_json::{Map, Value};

use crate::api::HydraApi;
use crate::scan::{self, AutoOptions, FoundGame, ScanError};

/// The preferences key holding the settings object.
pub const PREF: &str = "autoScan";
/// The database key of the folder index.
pub const INDEX_KEY: &str = "autoScanIndex";
/// The database key of the found games waiting for a Yes or No.
pub const PENDING_KEY: &str = "autoScanPending";
/// The database key of the Steam ids the player said No to: never asked
/// about again.
pub const DECLINED_KEY: &str = "autoScanDeclined";

pub const DEFAULT_INTERVAL_MINUTES: u64 = 60;
pub const DEFAULT_UNINSTALL_MINUTES: u64 = 30;
/// Below this, a scan would run so often it costs more than it finds.
pub const MIN_MINUTES: u64 = 5;
/// A day.
pub const MAX_MINUTES: u64 = 1440;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub enabled: bool,
    /// Ask before adding a found game (a notification, then a Yes/No in
    /// Hydra); off adds it and says so.
    pub ask: bool,
    /// Absolute folders, no duplicates.
    pub folders: Vec<PathBuf>,
    pub interval_minutes: u64,
    pub uninstall_minutes: u64,
}

impl Settings {
    /// The settings in the preferences; `downloads` (the downloads folder)
    /// is the folder list until the user edits it.
    pub fn from_prefs(prefs: &Map<String, Value>, downloads: Option<&str>) -> Settings {
        let object = prefs.get(PREF).and_then(Value::as_object);
        let field = |key: &str| object.and_then(|o| o.get(key));
        let folders = match field("folders").and_then(Value::as_array) {
            Some(list) => clean_folders(list.iter().filter_map(Value::as_str)),
            None => clean_folders(downloads.into_iter()),
        };
        Settings {
            enabled: field("enabled").and_then(Value::as_bool).unwrap_or(false),
            ask: field("ask").and_then(Value::as_bool).unwrap_or(true),
            folders,
            interval_minutes: minutes(field("intervalMinutes"), DEFAULT_INTERVAL_MINUTES),
            uninstall_minutes: minutes(field("uninstallMinutes"), DEFAULT_UNINSTALL_MINUTES),
        }
    }

    /// The settings object the preferences store.
    pub fn to_value(&self) -> Value {
        serde_json::json!({
            "enabled": self.enabled,
            "ask": self.ask,
            "folders": self
                .folders
                .iter()
                .map(|f| f.to_string_lossy().into_owned())
                .collect::<Vec<_>>(),
            "intervalMinutes": self.interval_minutes,
            "uninstallMinutes": self.uninstall_minutes,
        })
    }
}

/// A minutes value: a whole number (or its text) kept within
/// [`MIN_MINUTES`]..=[`MAX_MINUTES`], else the default.
pub fn minutes(value: Option<&Value>, default: u64) -> u64 {
    let parsed = match value {
        Some(Value::Number(n)) => n.as_u64(),
        Some(Value::String(s)) => s.trim().parse::<u64>().ok(),
        _ => None,
    };
    parsed.map_or(default, |m| m.clamp(MIN_MINUTES, MAX_MINUTES))
}

/// Parses what the user typed: a whole number of minutes in range, else
/// `None` (the field goes back to the last valid value).
pub fn parse_minutes(text: &str) -> Option<u64> {
    text.trim()
        .parse::<u64>()
        .ok()
        .filter(|m| (MIN_MINUTES..=MAX_MINUTES).contains(m))
}

/// Absolute paths only, trimmed, each once (case-insensitively on Windows).
pub fn clean_folders<'a>(folders: impl Iterator<Item = &'a str>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for folder in folders {
        let folder = folder.trim();
        if folder.is_empty() {
            continue;
        }
        let path = PathBuf::from(folder);
        if !path.is_absolute() {
            continue;
        }
        if !out.iter().any(|o| same(o, &path)) {
            out.push(path);
        }
    }
    out
}

/// Whether `folder` can join `folders`: absolute, not already there and
/// not inside (or around) one that is.
pub fn can_add(folders: &[PathBuf], folder: &Path) -> bool {
    folder.is_absolute()
        && !folders
            .iter()
            .any(|f| same(f, folder) || within(folder, f) || within(f, folder))
}

fn key(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let text = text.trim_end_matches('/');
    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text.to_string()
    }
}

fn same(a: &Path, b: &Path) -> bool {
    key(a) == key(b)
}

/// `child` is inside `parent` (not equal to it).
fn within(child: &Path, parent: &Path) -> bool {
    let (child, parent) = (key(child), key(parent));
    child.len() > parent.len() && child.starts_with(&format!("{parent}/"))
}

/// Watched folders and the folders right inside them, by [`key`], with
/// their modification times (seconds).
pub type Index = BTreeMap<String, u64>;

fn modified(path: &Path) -> Option<u64> {
    let time = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(time.duration_since(UNIX_EPOCH).ok()?.as_secs())
}

/// The folders' index now: each root and the folders right inside it (no
/// deeper: a new game is a new folder there, which changes the root).
pub fn snapshot(roots: &[PathBuf]) -> Index {
    let mut index = Index::new();
    for root in roots {
        let Some(time) = modified(root) else {
            // an unplugged drive: left out, so it counts as new when back
            continue;
        };
        index.insert(key(root), time);
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            // folders only, never through a link
            if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let path = entry.path();
            if let Some(time) = modified(&path) {
                index.insert(key(&path), time);
            }
        }
    }
    index
}

/// The folders to walk: a root the old index doesn't know (walked whole,
/// once), else the folders right inside it that are new or changed.
pub fn changed(old: &Index, new: &Index, roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in roots {
        let root_key = key(root);
        if !new.contains_key(&root_key) {
            continue;
        }
        if !old.contains_key(&root_key) {
            out.push(root.clone());
            continue;
        }
        let prefix = format!("{root_key}/");
        for (path, time) in new.range(prefix.clone()..) {
            let Some(name) = path.strip_prefix(&prefix) else {
                break;
            };
            // only the folders right inside the root
            if name.contains('/') {
                continue;
            }
            if old.get(path) != Some(time) {
                out.push(root.join(name_on_disk(root, name)));
            }
        }
    }
    out
}

/// The child folder's name as the disk spells it (the index lowercases on
/// Windows).
fn name_on_disk(root: &Path, lowered: &str) -> String {
    std::fs::read_dir(root)
        .ok()
        .and_then(|entries| {
            entries.flatten().find_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                (key(&root.join(&name)).ends_with(&format!("/{lowered}"))).then_some(name)
            })
        })
        .unwrap_or_else(|| lowered.to_string())
}

/// The database key of the library games without an executable at the
/// last periodic scan. A game missing from it joined the library (or lost
/// its executable) since: every root is walked once, as its game may have
/// been installed long before.
pub const UNLINKED_KEY: &str = "autoScanUnlinked";

/// What the periodic scan walks, and the index to save once it did: every
/// root when a library game without an executable is new (it may have been
/// installed long ago); else only the new or changed folders.
pub fn plan(db: &Db, roots: &[PathBuf]) -> (Vec<PathBuf>, Index) {
    let unlinked = scan::unlinked_keys(db);
    let old = load_index(db);
    let new = snapshot(roots);
    let known: Vec<String> = db.get(UNLINKED_KEY).unwrap_or_default();
    let walk = if unlinked.iter().any(|k| known.binary_search(k).is_err()) {
        roots.iter().filter(|r| r.is_dir()).cloned().collect()
    } else {
        changed(&old, &new, roots)
    };
    (walk, new)
}

/// After a periodic scan: the index it planned with, and the games still
/// without an executable.
pub fn save_state(db: &Db, index: &Index) {
    save_index(db, index);
    if let Err(e) = db.put(UNLINKED_KEY, &scan::unlinked_keys(db)) {
        log::warn!("[AutoScan] couldn't save the unlinked games: {e}");
    }
}

/// The saved index.
pub fn load_index(db: &Db) -> Index {
    db.get::<Index>(INDEX_KEY).unwrap_or_default()
}

pub fn save_index(db: &Db, index: &Index) {
    if let Err(e) = db.put(INDEX_KEY, index) {
        log::warn!("[AutoScan] couldn't save the folder index: {e}");
    }
}

/// Links library games found in `folders` to their executables and adds
/// the catalogue games found there, or (`ask`) keeps them waiting for the
/// player's answer ([`pending`]). Game folders no known executable explains
/// are looked up by name and always asked about
/// ([`crate::auto_scan_names`]); `roots` are the watched folders.
pub fn link(
    db: &Arc<Db>,
    api: &Arc<HydraApi>,
    folders: &[PathBuf],
    roots: &[PathBuf],
    ask: bool,
    cancel: &AtomicBool,
) -> Result<Found, ScanError> {
    let mut found = scan_folders(db, api, folders, true, ask, cancel)?;
    let waiting = pending(db);
    let unknown = crate::auto_scan_names::unknown_folders(db, folders, roots, &waiting, cancel);
    if !unknown.is_empty() {
        let mut skip: std::collections::HashSet<String> =
            scan::removed_ids(db).into_iter().collect();
        skip.extend(declined(db));
        skip.extend(waiting.iter().map(|p| p.object_id.clone()));
        let by_name = crate::auto_scan_names::look_up(db, api, &unknown, &skip, cancel);
        if !by_name.is_empty() {
            let mut all = waiting;
            all.extend(by_name.iter().cloned());
            save_pending(db, &all);
            found.proposed.extend(by_name);
        }
    }
    Ok(found)
}

/// The scan behind [`link`]; `add` off only links (the tests, which have
/// no catalogue).
fn scan_folders(
    db: &Arc<Db>,
    api: &Arc<HydraApi>,
    folders: &[PathBuf],
    add: bool,
    ask: bool,
    cancel: &AtomicBool,
) -> Result<Found, ScanError> {
    if folders.is_empty() {
        return Ok(Found::default());
    }
    let started = std::time::Instant::now();
    let mut skip: std::collections::HashSet<String> = scan::removed_ids(db).into_iter().collect();
    skip.extend(declined(db));
    skip.extend(pending(db).into_iter().map(|p| p.object_id));
    let options = AutoOptions { skip, propose: ask };
    let result = scan::run_with(db, api, folders, false, add, &options, None, cancel)?;
    log::info!(
        "[AutoScan] walked {} folder(s) in {} ms, linked {}, added {}, asking about {}",
        folders.len(),
        started.elapsed().as_millis(),
        result.linked.len(),
        result.added.len(),
        result.proposed.len()
    );
    let proposed: Vec<Proposal> = result.proposed.iter().map(Proposal::from).collect();
    if !proposed.is_empty() {
        let mut all = pending(db);
        all.extend(proposed.iter().cloned());
        save_pending(db, &all);
    }
    Ok(Found {
        linked: result.linked,
        added: result.added,
        proposed,
    })
}

/// A found game waiting for the player's Yes or No.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Proposal {
    pub object_id: String,
    pub title: String,
    pub executable_path: String,
    pub icon_url: Option<String>,
}

impl From<&FoundGame> for Proposal {
    fn from(game: &FoundGame) -> Self {
        Proposal {
            object_id: game.object_id.clone(),
            title: game.title.clone(),
            executable_path: game.executable_path.clone(),
            icon_url: game.icon_url.clone(),
        }
    }
}

/// The found games waiting for an answer, oldest first.
pub fn pending(db: &Db) -> Vec<Proposal> {
    db.get(PENDING_KEY).unwrap_or_default()
}

fn save_pending(db: &Db, list: &[Proposal]) {
    if let Err(e) = db.put(PENDING_KEY, &list) {
        log::warn!("[AutoScan] couldn't save the found games: {e}");
    }
}

/// Takes a found game off the waiting list (the answer is in).
pub fn take_pending(db: &Db, object_id: &str) -> Option<Proposal> {
    let mut all = pending(db);
    let at = all.iter().position(|p| p.object_id == object_id)?;
    let proposal = all.remove(at);
    save_pending(db, &all);
    Some(proposal)
}

/// The Steam ids the player said No to.
pub fn declined(db: &Db) -> Vec<String> {
    db.get(DECLINED_KEY).unwrap_or_default()
}

/// Yes: the game taken off the waiting list joins the library (when its
/// executable is still there). Fetches its assets: off the UI thread.
pub fn accept(db: &Db, api: &HydraApi, proposal: &Proposal) -> Option<FoundGame> {
    if !Path::new(&proposal.executable_path).is_file() {
        log::info!("[AutoScan] {} is gone: not added", proposal.executable_path);
        return None;
    }
    scan::add_outside_library(db, api, &proposal.object_id, &proposal.executable_path)
}

/// No: the game is never asked about again.
pub fn decline(db: &Db, object_id: &str) {
    take_pending(db, object_id);
    let mut list = declined(db);
    if !list.iter().any(|id| id == object_id) {
        list.push(object_id.to_string());
        if let Err(e) = db.put(DECLINED_KEY, &list) {
            log::warn!("[AutoScan] couldn't save the declined games: {e}");
        }
    }
}

/// What a scan linked, added, and found to ask about.
#[derive(Default)]
pub struct Found {
    pub linked: Vec<FoundGame>,
    pub added: Vec<FoundGame>,
    pub proposed: Vec<Proposal>,
}

/// The uninstall check: clears executables that are gone.
pub fn clear_missing(db: &Db) -> usize {
    let started = std::time::Instant::now();
    let cleared = scan::clear_missing_executables(db);
    log::info!(
        "[AutoScan] uninstall check in {} ms, cleared {cleared}",
        started.elapsed().as_millis()
    );
    cleared
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// An absolute path on this system (Windows needs a drive).
    fn abs(path: &str) -> String {
        if cfg!(windows) {
            format!("C:{path}")
        } else {
            path.to_string()
        }
    }

    fn abs_path(path: &str) -> PathBuf {
        PathBuf::from(abs(path))
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hydra-auto-scan-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn defaults_without_settings() {
        let prefs = Map::new();
        let games = abs("/games");
        let s = Settings::from_prefs(&prefs, Some(&games));
        // off until the player turns it on; asks first once it is
        assert!(!s.enabled);
        assert!(s.ask);
        assert_eq!(s.folders, vec![abs_path("/games")]);
        assert_eq!(s.interval_minutes, 60);
        assert_eq!(s.uninstall_minutes, 30);
    }

    #[test]
    fn settings_are_cleaned() {
        let prefs = json!({ "autoScan": {
            "enabled": false,
            "ask": false,
            "folders": [abs("/a"), "relative", "", abs("/a"), abs("/b")],
            "intervalMinutes": 0,
            "uninstallMinutes": "45",
        }});
        let games = abs("/games");
        let s = Settings::from_prefs(prefs.as_object().unwrap(), Some(&games));
        assert!(!s.enabled);
        assert!(!s.ask);
        assert_eq!(s.folders, vec![abs_path("/a"), abs_path("/b")]);
        assert_eq!(s.interval_minutes, MIN_MINUTES);
        assert_eq!(s.uninstall_minutes, 45);
        // an emptied list stays empty
        let prefs = json!({ "autoScan": { "folders": [] } });
        let s = Settings::from_prefs(prefs.as_object().unwrap(), Some(&games));
        assert!(s.folders.is_empty());
    }

    #[test]
    fn typed_minutes() {
        assert_eq!(parse_minutes(" 60 "), Some(60));
        assert_eq!(parse_minutes("0"), None);
        assert_eq!(parse_minutes("4"), None);
        assert_eq!(parse_minutes("5"), Some(5));
        assert_eq!(parse_minutes("1441"), None);
        assert_eq!(parse_minutes("abc"), None);
        assert_eq!(parse_minutes("-5"), None);
    }

    #[test]
    fn folders_that_overlap_are_refused() {
        let folders = vec![abs_path("/games")];
        assert!(!can_add(&folders, &abs_path("/games")));
        assert!(!can_add(&folders, &abs_path("/games/sub")));
        assert!(!can_add(&folders, &abs_path("/")));
        assert!(!can_add(&folders, Path::new("relative")));
        assert!(can_add(&folders, &abs_path("/games2")));
        // Windows paths compare without case
        if cfg!(windows) {
            assert!(!can_add(&folders, Path::new(r"c:\GAMES")));
        }
    }

    #[test]
    fn only_new_or_changed_folders_are_walked() {
        let root = temp("index");
        std::fs::create_dir(root.join("Old Game")).unwrap();
        let roots = vec![root.clone()];
        // first look: the whole root
        let first = snapshot(&roots);
        assert_eq!(changed(&Index::new(), &first, &roots), vec![root.clone()]);
        // nothing new: nothing to walk
        assert!(changed(&first, &snapshot(&roots), &roots).is_empty());
        // a new game folder: only it
        std::fs::create_dir(root.join("New Game")).unwrap();
        let second = snapshot(&roots);
        assert_eq!(
            changed(&first, &second, &roots),
            vec![root.join("New Game")]
        );
        // a missing root is skipped, not walked
        let gone = vec![root.join("missing")];
        assert!(changed(&first, &snapshot(&gone), &gone).is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn plan_walks_new_and_changed_folders() {
        let base = temp("plan");
        let root = base.join("Games");
        std::fs::create_dir_all(root.join("Installed")).unwrap();
        let db = Db::open(base.join("db")).unwrap();
        let roots = vec![root.clone()];
        let game = |exe: Option<&str>| {
            json!({ "title": "Game", "shop": "steam", "objectId": "1",
                    "isDeleted": false, "executablePath": exe })
        };
        db.put_in(hydra_db::keys::GAMES, "steam:1", &game(Some("/x.exe")))
            .unwrap();
        // the first look: the whole root
        let (walk, index) = plan(&db, &roots);
        assert_eq!(walk, roots);
        save_state(&db, &index);
        // nothing changed: nothing
        let (walk, index) = plan(&db, &roots);
        assert!(walk.is_empty());
        save_state(&db, &index);
        // a game without an executable joins: every root, once
        db.put_in(hydra_db::keys::GAMES, "steam:1", &game(None))
            .unwrap();
        let (walk, index) = plan(&db, &roots);
        assert_eq!(walk, roots);
        save_state(&db, &index);
        let (walk, index) = plan(&db, &roots);
        assert!(walk.is_empty());
        save_state(&db, &index);
        // a new folder: only it
        std::fs::create_dir(root.join("Fresh")).unwrap();
        let (walk, _) = plan(&db, &roots);
        assert_eq!(walk, vec![root.join("Fresh")]);
        drop(db);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// No: the game leaves the waiting list and is never asked about again.
    #[test]
    fn declined_games_are_not_asked_again() {
        let base = temp("declined");
        let db = Db::open(base.join("db")).unwrap();
        let proposal = |id: &str| Proposal {
            object_id: id.into(),
            title: format!("Game {id}"),
            executable_path: abs(&format!("/g/{id}.exe")),
            icon_url: None,
        };
        save_pending(&db, &[proposal("1"), proposal("2")]);
        decline(&db, "1");
        decline(&db, "1");
        assert_eq!(pending(&db), vec![proposal("2")]);
        assert_eq!(declined(&db), vec!["1".to_string()]);
        drop(db);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Games the player removed are kept out of what a scan may add.
    #[test]
    fn removed_games_are_not_added_back() {
        let base = temp("removed");
        let db = Db::open(base.join("db")).unwrap();
        let put = |key: &str, id: &str, shop: &str, deleted: bool| {
            db.put_in(
                hydra_db::keys::GAMES,
                key,
                &json!({ "title": "G", "shop": shop, "objectId": id, "isDeleted": deleted }),
            )
            .unwrap();
        };
        put("steam:1", "1", "steam", true);
        put("steam:2", "2", "steam", false);
        put("custom:3", "3", "custom", true);
        assert_eq!(scan::removed_ids(&db), vec!["1".to_string()]);
        drop(db);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The whole path: a library game without an executable gets the one
    /// installed in a watched folder; the uninstall check clears it once
    /// it's gone.
    #[test]
    fn links_library_games_and_clears_uninstalled_ones() {
        let base = temp("link");
        let root = base.join("Games");
        let exe = root.join("Silksong").join("Hollow Knight Silksong.exe");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, b"x").unwrap();
        // another game's executable, not in the library
        std::fs::create_dir_all(root.join("Other")).unwrap();
        std::fs::write(root.join("Other").join("Other.exe"), b"x").unwrap();
        let db = Arc::new(Db::open(base.join("db")).unwrap());
        db.put_in(
            hydra_db::keys::GAMES,
            "steam:1030300",
            &json!({ "title": "Hollow Knight: Silksong", "shop": "steam",
                     "objectId": "1030300", "isDeleted": false }),
        )
        .unwrap();
        // the names the API gives for the library's games
        crate::executables::remember_library(&[json!({
            "shop": "steam", "objectId": "1030300",
            "executables": {
                "windows": [{ "exe": "Hollow Knight Silksong.exe" }],
                "linux": [{ "exe": "Hollow Knight Silksong.exe" }],
            }
        })]);
        // as the app does at start (reqwest is built without a provider)
        let _ = rustls::crypto::ring::default_provider().install_default();
        let api = Arc::new(HydraApi::new(db.clone(), reqwest::blocking::Client::new()));
        let roots = vec![root.clone()];
        let (walk, index) = plan(&db, &roots);
        assert_eq!(walk, roots);
        // linking only: adding needs the API's catalogue
        let found = scan_folders(&db, &api, &walk, false, false, &AtomicBool::new(false)).unwrap();
        assert_eq!(found.linked.len(), 1);
        save_state(&db, &index);
        let game: Value = db.get_in(hydra_db::keys::GAMES, "steam:1030300").unwrap();
        let path = game["executablePath"].as_str().unwrap();
        assert!(path.ends_with("Hollow Knight Silksong.exe"), "{path}");
        assert_eq!(
            db.entries::<Value>(hydra_db::keys::GAMES).unwrap().len(),
            1,
            "nothing added"
        );
        // nothing changed on disk: the next scan walks nothing
        let (walk, _) = plan(&db, &roots);
        assert!(walk.is_empty());
        // uninstalled: the check clears it
        std::fs::remove_dir_all(root.join("Silksong")).unwrap();
        assert_eq!(clear_missing(&db), 1);
        let game: Value = db.get_in(hydra_db::keys::GAMES, "steam:1030300").unwrap();
        assert!(game["executablePath"].is_null());
        drop(api);
        drop(db);
        let _ = std::fs::remove_dir_all(&base);
    }
}
