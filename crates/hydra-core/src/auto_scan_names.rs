//! autoscan fork: games found by their folder's name.
//!
//! The scan knows a game by its executable's name, from Hydra's list of
//! executables (`/catalogue/steam/executables`), which is much smaller than
//! the catalogue. A game folder with executables that no game uses is looked
//! up by its name in the catalogue's search instead; only a title equal to
//! the folder's (or the executable's) name counts. These games are always
//! asked about, never added on their own: a folder's name can mislead.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use hydra_db::{Db, keys};
use serde_json::{Map, Value};

use crate::api::{HydraApi, Options};
use crate::auto_scan::Proposal;

/// How deep in a game folder the executables are looked for.
const MAX_DEPTH: usize = 3;
/// A shorter name matches too many titles.
const MIN_NAME: usize = 3;

/// A game folder no known game uses, with its executables.
#[derive(Debug, PartialEq, Eq)]
pub struct Unknown {
    pub folder: PathBuf,
    /// The names to look up, best first (the folder's, then the
    /// executables').
    pub names: Vec<String>,
    pub executables: Vec<PathBuf>,
}

/// The game folders in `folders` (a watched folder stands for the folders
/// right inside it) that have executables, none of them used by a library
/// game or a game waiting for an answer.
pub fn unknown_folders(
    db: &Db,
    folders: &[PathBuf],
    roots: &[PathBuf],
    waiting: &[Proposal],
    cancel: &AtomicBool,
) -> Vec<Unknown> {
    let mut used: Vec<String> = library_executables(db);
    used.extend(waiting.iter().map(|p| comparable_path(&p.executable_path)));
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for folder in game_folders(folders, roots) {
        if cancel.load(Ordering::Relaxed) || !seen.insert(folder.clone()) {
            continue;
        }
        let prefix = format!("{}/", comparable_path(&folder.to_string_lossy()));
        if used.iter().any(|exe| exe.starts_with(&prefix)) {
            continue;
        }
        let mut executables = Vec::new();
        list_executables(&folder, 0, &mut executables);
        if executables.is_empty() {
            continue;
        }
        let mut names: Vec<String> = Vec::new();
        let mut push = |name: String| {
            if key(&name).chars().count() >= MIN_NAME && !names.iter().any(|n| key(n) == key(&name))
            {
                names.push(name);
            }
        };
        if let Some(name) = folder.file_name() {
            push(clean_name(&name.to_string_lossy()));
        }
        for exe in &executables {
            if let Some(stem) = exe.file_stem().filter(|_| !is_tool(exe)) {
                push(clean_name(&stem.to_string_lossy()));
            }
        }
        if !names.is_empty() {
            out.push(Unknown {
                folder,
                names,
                executables,
            });
        }
    }
    out
}

/// Looks each unknown folder up in the catalogue's search: a title equal
/// to one of its names, not removed, declined, waiting or in the library.
pub fn look_up(
    db: &Db,
    api: &HydraApi,
    unknown: &[Unknown],
    skip: &HashSet<String>,
    cancel: &AtomicBool,
) -> Vec<Proposal> {
    let library = library_ids(db);
    let mut out: Vec<Proposal> = Vec::new();
    for folder in unknown {
        // one request per folder: its best name
        let Some(query) = folder.names.first() else {
            continue;
        };
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let response = api.get(
            "/catalogue/search/suggestions",
            &[
                ("query", query.clone()),
                ("limit", "5".into()),
                ("shop", "steam".into()),
            ],
            Options::public(),
        );
        let items = match response {
            Ok(Value::Array(items)) => items,
            Ok(_) => continue,
            Err(e) => {
                log::warn!("[AutoScan] catalogue search for {query:?} failed: {e}");
                continue;
            }
        };
        let wanted: Vec<String> = folder.names.iter().map(|n| key(n)).collect();
        let found = items.iter().find_map(|item| {
            let text = |k: &str| item.get(k).and_then(Value::as_str).map(str::to_string);
            let title = text("title")?;
            let object_id = text("objectId")?;
            let shop_ok = text("shop").is_none_or(|s| s == "steam");
            (shop_ok && wanted.contains(&key(&title))).then_some((
                object_id,
                title,
                text("iconUrl"),
            ))
        });
        let Some((object_id, title, icon_url)) = found else {
            log::info!(
                "[AutoScan] {} isn't a game the catalogue knows by name",
                folder.folder.display()
            );
            continue;
        };
        if skip.contains(&object_id)
            || library.contains(&object_id)
            || out.iter().any(|p| p.object_id == object_id)
        {
            continue;
        }
        let Some(executable) = pick_executable(&folder.executables, &title) else {
            continue;
        };
        log::info!(
            "[AutoScan] {} is {title} ({object_id}) by its name",
            folder.folder.display()
        );
        out.push(Proposal {
            object_id,
            title,
            executable_path: executable.to_string_lossy().into_owned(),
            icon_url: icon_url.filter(|u| !u.is_empty()),
        });
    }
    out
}

/// The folders to look at: a watched folder's subfolders, else the folder.
fn game_folders(folders: &[PathBuf], roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for folder in folders {
        if roots.iter().any(|r| r == folder) {
            if let Ok(entries) = std::fs::read_dir(folder) {
                out.extend(
                    entries
                        .flatten()
                        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
                        .map(|e| e.path()),
                );
            }
        } else if folder.is_dir() {
            out.push(folder.clone());
        }
    }
    out.sort();
    out
}

fn list_executables(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            if depth < MAX_DEPTH && !entry.file_name().to_string_lossy().starts_with('.') {
                list_executables(&path, depth + 1, out);
            }
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
        {
            out.push(path);
        }
    }
}

/// Installers, crash reporters and runtimes: never the game.
fn is_tool(exe: &Path) -> bool {
    let name = exe
        .file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    const TOOLS: &[&str] = &[
        "unins",
        "setup",
        "install",
        "crash",
        "redist",
        "vcredist",
        "dxsetup",
        "dotnet",
        "uninstall",
        "launcherhelper",
        "report",
        "updater",
        "ue4prereq",
        "physx",
        "oalinst",
        "dxwebsetup",
        "notification_helper",
        "createdump",
    ];
    TOOLS.iter().any(|t| name.contains(t))
}

/// The game's executable: one named like the title, else the shallowest
/// that isn't a tool (the biggest of those).
fn pick_executable(executables: &[PathBuf], title: &str) -> Option<PathBuf> {
    let title = key(title);
    if let Some(exe) = executables.iter().find(|e| {
        e.file_stem()
            .is_some_and(|s| key(&clean_name(&s.to_string_lossy())) == title)
    }) {
        return Some(exe.clone());
    }
    executables
        .iter()
        .filter(|e| !is_tool(e))
        .min_by_key(|e| {
            let size = std::fs::metadata(e).map(|m| m.len()).unwrap_or(0);
            (e.components().count(), u64::MAX - size)
        })
        .cloned()
}

/// A release folder's name as a title: `Call.of.Duty-SteamRIP.com` ->
/// `Call of Duty`. Drops bracketed parts, site names and versions.
pub fn clean_name(name: &str) -> String {
    let mut text = String::new();
    let mut depth = 0u32;
    for c in name.chars() {
        match c {
            '[' | '(' | '{' => depth += 1,
            ']' | ')' | '}' => depth = depth.saturating_sub(1),
            _ if depth == 0 => text.push(c),
            _ => {}
        }
    }
    // versions (v1.6.2, 1.0.3b, v12) before the dots become spaces
    static VERSION: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let version = VERSION.get_or_init(|| {
        regex::Regex::new(r"(?i)\bv?\d+(\.\d+)+[a-z]?\b|\bv\d+\b|\bmulti\d+\b").unwrap()
    });
    let text = version.replace_all(&text, " ");
    const JUNK: &[&str] = &[
        "steamrip", "com", "net", "org", "repack", "fitgirl", "dodi", "elamigos", "gog",
        "portable", "x64", "x86", "win64", "codex", "plaza", "skidrow", "tenoke", "rune", "flt",
        "empress",
    ];
    let words: Vec<&str> = text
        .split(|c: char| c == '.' || c == '_' || c == '-' || c.is_whitespace())
        .filter(|w| !w.is_empty())
        .filter(|w| !JUNK.contains(&w.to_lowercase().as_str()))
        .collect();
    words.join(" ")
}

/// For comparing titles: lower case letters and digits only.
pub fn key(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn comparable_path(path: &str) -> String {
    path.replace('\\', "/").trim_end_matches('/').to_lowercase()
}

fn library_games(db: &Db) -> Vec<Map<String, Value>> {
    db.entries::<Map<String, Value>>(keys::GAMES)
        .unwrap_or_default()
        .into_iter()
        .map(|(_, g)| g)
        .filter(|g| g.get("isDeleted").and_then(Value::as_bool) != Some(true))
        .collect()
}

fn library_executables(db: &Db) -> Vec<String> {
    library_games(db)
        .iter()
        .filter_map(|g| g.get("executablePath").and_then(Value::as_str))
        .map(comparable_path)
        .collect()
}

fn library_ids(db: &Db) -> HashSet<String> {
    library_games(db)
        .iter()
        .filter(|g| g.get("shop").and_then(Value::as_str) == Some("steam"))
        .filter_map(|g| {
            g.get("objectId")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn release_names_become_titles() {
        assert_eq!(clean_name("GrimKeep"), "GrimKeep");
        assert_eq!(
            clean_name("Call.of.Duty-Modern.Warfare.4-SteamRIP.com"),
            "Call of Duty Modern Warfare 4"
        );
        assert_eq!(
            clean_name("Hollow Knight [FitGirl Repack]"),
            "Hollow Knight"
        );
        assert_eq!(clean_name("Teardown v1.6.2"), "Teardown");
        assert_eq!(clean_name("Some_Game-1.0.3b-GOG"), "Some Game");
        assert_eq!(
            key("Hollow Knight: Silksong"),
            key("Hollow_Knight Silksong")
        );
    }

    #[test]
    fn the_game_executable_is_picked() {
        let base = std::env::temp_dir().join(format!("hydra-names-pick-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("bin")).unwrap();
        for (name, size) in [
            ("unins000.exe", 10),
            ("bin/Game-Win64-Shipping.exe", 50),
            ("Launcher.exe", 20),
            ("CrashReporter.exe", 30),
        ] {
            std::fs::write(base.join(name), vec![0u8; size]).unwrap();
        }
        let mut exes = Vec::new();
        list_executables(&base, 0, &mut exes);
        assert_eq!(exes.len(), 4);
        // none named like the title: the shallowest game one
        assert_eq!(
            pick_executable(&exes, "Some Game").unwrap(),
            base.join("Launcher.exe")
        );
        std::fs::write(base.join("bin/Some Game.exe"), b"x").unwrap();
        exes.clear();
        list_executables(&base, 0, &mut exes);
        assert_eq!(
            pick_executable(&exes, "Some Game").unwrap(),
            base.join("bin/Some Game.exe")
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn only_folders_no_game_uses_are_looked_up() {
        let base = std::env::temp_dir().join(format!("hydra-names-unknown-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("Games");
        for (folder, exe) in [
            ("GrimKeep", "GrimKeep.exe"),
            ("Silksong", "Hollow Knight Silksong.exe"),
            ("Waiting", "Waiting.exe"),
        ] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
            std::fs::write(root.join(folder).join(exe), b"x").unwrap();
        }
        std::fs::create_dir_all(root.join("Empty")).unwrap();
        let db = Db::open(base.join("db")).unwrap();
        db.put_in(
            keys::GAMES,
            "steam:1030300",
            &json!({ "shop": "steam", "objectId": "1030300", "isDeleted": false,
                     "executablePath": root.join("Silksong").join("Hollow Knight Silksong.exe") }),
        )
        .unwrap();
        let waiting = vec![Proposal {
            object_id: "9".into(),
            title: "Waiting".into(),
            executable_path: root
                .join("Waiting")
                .join("Waiting.exe")
                .to_string_lossy()
                .into(),
            icon_url: None,
        }];
        let found = unknown_folders(
            &db,
            std::slice::from_ref(&root),
            std::slice::from_ref(&root),
            &waiting,
            &AtomicBool::new(false),
        );
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].folder, root.join("GrimKeep"));
        assert_eq!(found[0].names, vec!["GrimKeep".to_string()]);
        drop(db);
        let _ = std::fs::remove_dir_all(&base);
    }
}
