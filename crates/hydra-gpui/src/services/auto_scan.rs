//! autoscan fork: the automatic scan. It finds the games Hydra's catalogue
//! knows and either asks first (a notification, then a Yes/No in Hydra) or
//! adds them and says so; it also links library games to their
//! executables, and stays cheap:
//!
//! - **Folder notifications** (`notify`: ReadDirectoryChangesW on Windows,
//!   inotify on Linux): the system tells us when a file appears in a watched
//!   folder, at no cost while nothing changes. Only `.exe` files count; their
//!   game folder (the folder right inside the watched one) is linked once it
//!   has been quiet for [`QUIET`] (an extraction is done). Not paused while a
//!   game runs: it walks one game folder at most.
//! - **Periodic scan** (`intervalMinutes`, 60 by default, and once shortly
//!   after start): lists the watched folders and walks only the new or
//!   changed ones (`hydra_core::auto_scan::plan`).
//! - **Uninstall check** (`uninstallMinutes`, 30 by default): clears the
//!   executables that are gone. Also right after something leaves a watched
//!   folder (a few seconds of quiet), which only checks that the library's
//!   executables still exist: no folder is walked.
//! - **Emergency scan**: when the system's notification buffer overflowed,
//!   the whole watched folder is walked once.
//!
//! While a game runs, the periodic scan, the uninstall check and the
//! emergency scan wait until it closes. The process watcher (hydra-launch)
//! is separate and always on: it links a game when it runs.
//! The only notifications are about found or added games.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use hydra_core::auto_scan::{self, Settings};
use notify::{EventKind, RecursiveMode, Watcher};

use crate::{app, ui_thread};

/// How often the scheduler wakes up (it only compares times then).
const TICK: Duration = Duration::from_secs(5);
/// How long a game folder has to be quiet before it is linked.
const QUIET: Duration = Duration::from_secs(10);
/// How long a watched folder has to be quiet after something left it
/// before the executables are checked.
const REMOVED_QUIET: Duration = Duration::from_secs(5);
/// The first periodic scan after start (the app has settled by then).
const STARTUP_DELAY: Duration = Duration::from_secs(90);

#[derive(Default)]
struct State {
    /// Game folders with a new `.exe`, and when they last changed.
    pending: HashMap<PathBuf, Instant>,
    /// Watched folders whose notifications overflowed: walked whole.
    dirty: HashSet<PathBuf>,
    /// The folders being watched, as the settings listed them.
    watched: Vec<PathBuf>,
    /// Something left a watched folder, and when: the executables are
    /// checked once it's quiet.
    removed: Option<Instant>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static WATCHER: Mutex<Option<notify::RecommendedWatcher>> = Mutex::new(None);
static STARTED: OnceLock<()> = OnceLock::new();

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

/// The settings now, from the preferences (the downloads folder is the
/// default folder list).
pub fn settings() -> Settings {
    let prefs = super::prefs::get();
    let downloads = prefs
        .get("downloadsPath")
        .and_then(serde_json::Value::as_str)
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .unwrap_or_else(super::prefs::default_downloads_path);
    Settings::from_prefs(&prefs, Some(&downloads))
}

/// Starts the scheduler thread, once.
pub fn init() {
    if hydra_core::test_mode::block("auto scan") {
        return;
    }
    if STARTED.set(()).is_err() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("auto-scan".into())
        .spawn(run);
}

/// The scheduler's times, kept between ticks.
struct Clock {
    started: Instant,
    /// found games still waiting from the last run: asked about again once
    /// the app has settled
    leftovers: bool,
    next_scan: Instant,
    next_uninstall: Option<Instant>,
    last: (u64, u64),
}

fn run() {
    let started = Instant::now();
    let mut clock = Clock {
        started,
        leftovers: true,
        next_scan: started + STARTUP_DELAY,
        next_uninstall: None,
        last: (0, 0),
    };
    loop {
        std::thread::sleep(TICK);
        // a bug in one tick must not stop the automatic scan for good
        let tick = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| tick(&mut clock)));
        if tick.is_err() {
            log::error!("[AutoScan] a tick panicked; carrying on");
        }
    }
}

fn tick(clock: &mut Clock) {
    let settings = settings();
    if !settings.enabled {
        stop_watching();
        return;
    }
    watch(&settings.folders);
    let now = Instant::now();
    if clock.leftovers && now >= clock.started + STARTUP_DELAY {
        clock.leftovers = false;
        let waiting = auto_scan::pending(&app::db());
        if settings.ask && !waiting.is_empty() {
            notify_found(&waiting);
        }
    }
    // a changed interval applies from now
    if clock.last != (settings.interval_minutes, settings.uninstall_minutes) {
        if clock.last.0 != 0 {
            clock.next_scan = clock
                .next_scan
                .min(now + minutes(settings.interval_minutes));
        }
        clock.next_uninstall = Some(now + minutes(settings.uninstall_minutes));
        clock.last = (settings.interval_minutes, settings.uninstall_minutes);
    }

    // new executables whose folder went quiet: never paused
    let settled = take_settled(now);
    if !settled.is_empty() {
        link(&settled);
    }
    // something left a watched folder: never paused (it only checks
    // that the executables exist)
    if take_removed(now) && auto_scan::clear_missing(&app::db()) > 0 {
        ui_thread::invoke(crate::shell::reload_library);
    }

    // the rest waits while a game runs, and runs once it closes
    if !super::games::running_keys().is_empty() {
        return;
    }
    let dirty = with_state(|s| std::mem::take(&mut s.dirty));
    if !dirty.is_empty() {
        log::info!("[AutoScan] notifications overflowed: walking {dirty:?}");
        link(&dirty.into_iter().collect::<Vec<_>>());
    }
    if now >= clock.next_scan {
        periodic(&settings.folders);
        clock.next_scan = Instant::now() + minutes(settings.interval_minutes);
    }
    if clock.next_uninstall.is_some_and(|at| now >= at) {
        if auto_scan::clear_missing(&app::db()) > 0 {
            ui_thread::invoke(crate::shell::reload_library);
        }
        clock.next_uninstall = Some(Instant::now() + minutes(settings.uninstall_minutes));
    }
}

fn minutes(m: u64) -> Duration {
    Duration::from_secs(m * 60)
}

/// The periodic scan: only the new or changed folders.
fn periodic(roots: &[PathBuf]) {
    let db = app::db();
    let (walk, index) = auto_scan::plan(&db, roots);
    if walk.is_empty() {
        auto_scan::save_state(&db, &index);
        return;
    }
    // the index is saved only after a scan that worked, so a failed one
    // (no API) walks the same folders next time
    if link(&walk) {
        auto_scan::save_state(&db, &index);
    }
}

/// Links and adds (or asks about) the games found in `folders`; true when
/// the scan ran.
fn link(folders: &[PathBuf]) -> bool {
    let (db, api) = (app::db(), app::api());
    let settings = settings();
    match auto_scan::link(
        &db,
        &api,
        folders,
        &settings.folders,
        settings.ask,
        &AtomicBool::new(false),
    ) {
        Ok(found) => {
            if !found.linked.is_empty() || !found.added.is_empty() {
                super::achievements::after_scan(&found.linked, &found.added);
                ui_thread::invoke(crate::shell::reload_library);
            }
            if !found.added.is_empty() {
                notify_added(&found.added);
            }
            if !found.proposed.is_empty() {
                notify_found(&found.proposed);
            }
            true
        }
        Err(e) => {
            log::warn!("[AutoScan] scan failed: {e}");
            false
        }
    }
}

/// "New game detected": with Hydra on screen the Yes/No opens right away
/// (a notification is easy to miss); else a notification whose click
/// brings Hydra up with it. Translations work on the UI thread only: built
/// there.
fn notify_found(found: &[auto_scan::Proposal]) {
    let found = found.to_vec();
    ui_thread::invoke(move |cx| {
        if crate::shell::main_window_visible(cx) {
            ask_next(cx);
        } else {
            notify_found_now(&found);
        }
    });
}

fn notify_found_now(found: &[auto_scan::Proposal]) {
    let title = app::tr_string("settings.auto_scan_found_title");
    let body = match found {
        [one] => app::tr_with_string(
            "settings.auto_scan_found_body",
            &[("title", one.title.clone().into())],
        ),
        many => app::tr_with_string(
            "settings.auto_scan_found_many",
            &[("count", many.len().to_string().into())],
        ),
    };
    let picture = match found {
        [one] => one.icon_url.clone(),
        _ => None,
    };
    super::notify::show_clickable_async(title, body, picture, || {
        ui_thread::invoke(|cx| {
            super::deeplink::show_main_window(cx);
            ask_next(cx);
        })
    });
}

/// "Game added": a click opens its page. Built on the UI thread (the
/// translations).
fn notify_added(added: &[hydra_core::scan::FoundGame]) {
    let added = added.to_vec();
    ui_thread::invoke(move |_| notify_added_now(&added));
}

fn notify_added_now(added: &[hydra_core::scan::FoundGame]) {
    let title = app::tr_string("settings.auto_scan_added_title");
    let (body, picture, page) = match added {
        [one] => (
            app::tr_with_string(
                "settings.auto_scan_added_body",
                &[("title", one.title.clone().into())],
            ),
            one.icon_url.clone(),
            format!("/game/{}/{}", one.shop, one.object_id),
        ),
        many => (
            app::tr_with_string(
                "settings.auto_scan_added_many",
                &[("count", many.len().to_string().into())],
            ),
            None,
            "/library".to_string(),
        ),
    };
    super::notify::show_clickable_async(title, body, picture, move || {
        let page = page.clone();
        ui_thread::invoke(move |cx| crate::shell::focus_main_and_navigate(page, cx))
    });
}

/// The Yes/No for the oldest found game, then the next one. Does nothing
/// while another confirmation is open.
pub fn ask_next(cx: &mut gpui::App) {
    use crate::components::modal::{self, Confirm};
    if modal::is_open(cx) {
        return;
    }
    let Some(next) = auto_scan::pending(&app::db()).into_iter().next() else {
        return;
    };
    let id = next.object_id.clone();
    let declined = next.object_id.clone();
    modal::confirm(
        Confirm::new(
            app::tr("settings.auto_scan_ask_title"),
            app::tr_with(
                "settings.auto_scan_ask_description",
                &[
                    ("title", next.title.clone().into()),
                    // its folder: easier to recognize than the .exe
                    (
                        "path",
                        Path::new(&next.executable_path)
                            .parent()
                            .map_or(next.executable_path.clone(), |p| {
                                p.to_string_lossy().into_owned()
                            })
                            .into(),
                    ),
                ],
            ),
            app::tr("settings.auto_scan_yes"),
            app::tr("settings.auto_scan_no"),
            false,
            move |_, _| {
                // off the list now, so the next question isn't this one
                let Some(proposal) = auto_scan::take_pending(&app::db(), &id) else {
                    return;
                };
                std::thread::spawn(move || {
                    let (db, api) = (app::db(), app::api());
                    if let Some(added) = auto_scan::accept(&db, &api, &proposal) {
                        super::achievements::after_scan(&[], std::slice::from_ref(&added));
                    }
                    ui_thread::invoke(crate::shell::reload_library);
                });
            },
        )
        .pinned_with_cancel(move |_, _| auto_scan::decline(&app::db(), &declined)),
        cx,
    );
    // the next found game once this one is answered
    modal::on_closed(|_, cx| cx.defer(ask_next), cx);
}

/// The game folders that have been quiet long enough, taken out.
fn take_settled(now: Instant) -> Vec<PathBuf> {
    with_state(|s| {
        let settled: Vec<PathBuf> = s
            .pending
            .iter()
            .filter(|(_, at)| now.duration_since(**at) >= QUIET)
            .map(|(p, _)| p.clone())
            .collect();
        for path in &settled {
            s.pending.remove(path);
        }
        settled
    })
}

/// Something left a watched folder and it has been quiet since: taken out.
fn take_removed(now: Instant) -> bool {
    with_state(|s| match s.removed {
        Some(at) if now.duration_since(at) >= REMOVED_QUIET => {
            s.removed = None;
            true
        }
        _ => false,
    })
}

fn stop_watching() {
    *WATCHER.lock().unwrap_or_else(|e| e.into_inner()) = None;
    with_state(|s| {
        s.watched.clear();
        s.pending.clear();
        s.dirty.clear();
        s.removed = None;
    });
}

/// Watches `folders` (recursively), replacing the watch when the list
/// changed. A folder that isn't there (an unplugged drive) is skipped and
/// tried again when the list changes or the app restarts.
fn watch(folders: &[PathBuf]) {
    if with_state(|s| s.watched == folders) {
        return;
    }
    let mut watcher = match notify::recommended_watcher(on_event) {
        Ok(w) => w,
        Err(e) => {
            log::warn!("[AutoScan] folder notifications unavailable: {e}");
            with_state(|s| s.watched = folders.to_vec());
            return;
        }
    };
    for folder in folders {
        if let Err(e) = watcher.watch(folder, RecursiveMode::Recursive) {
            log::warn!("[AutoScan] can't watch {}: {e}", folder.display());
        }
    }
    *WATCHER.lock().unwrap_or_else(|e| e.into_inner()) = Some(watcher);
    with_state(|s| {
        s.watched = folders.to_vec();
        s.pending
            .retain(|p, _| folders.iter().any(|f| p.starts_with(f)));
    });
    log::info!("[AutoScan] watching {folders:?}");
}

/// The notifications' thread: only bookkeeping here, no disk access.
fn on_event(result: notify::Result<notify::Event>) {
    let event = match result {
        Ok(event) => event,
        Err(e) => {
            // a lost notification (overflow): walk everything once
            log::warn!("[AutoScan] notification error: {e}");
            with_state(|s| s.dirty.extend(s.watched.iter().cloned()));
            return;
        }
    };
    if event.need_rescan() {
        with_state(|s| s.dirty.extend(s.watched.iter().cloned()));
        return;
    }
    let now = Instant::now();
    // a file or folder left (deleted, or moved out): check the executables
    if matches!(
        event.kind,
        EventKind::Remove(_)
            | EventKind::Modify(notify::event::ModifyKind::Name(
                notify::event::RenameMode::From | notify::event::RenameMode::Any
            ))
    ) {
        with_state(|s| s.removed = Some(now));
    }
    if !matches!(event.kind, EventKind::Create(_) | EventKind::Modify(_)) {
        return;
    }
    // a folder moved or copied in whole: no event for the files inside it,
    // so a folder holding executables counts like a new executable
    let arrived = matches!(
        event.kind,
        EventKind::Create(_) | EventKind::Modify(notify::event::ModifyKind::Name(_))
    );
    let folders: Vec<&PathBuf> = event
        .paths
        .iter()
        .filter(|p| arrived && !is_exe(p) && has_executable(p, 0))
        .collect();
    with_state(|s| {
        for path in &event.paths {
            if !is_exe(path) {
                continue;
            }
            if let Some(folder) = game_folder(&s.watched, path) {
                s.pending.insert(folder, now);
            }
        }
        for path in folders {
            if let Some(folder) = arrived_folder(&s.watched, path) {
                s.pending.insert(folder, now);
            }
        }
        // the folder is still being written: its quiet time starts over
        for path in &event.paths {
            if let Some(folder) = game_folder(&s.watched, path)
                && let Some(at) = s.pending.get_mut(&folder)
            {
                *at = now;
            }
        }
    });
}

fn is_exe(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
}

/// A folder with an executable at most 3 levels down.
fn has_executable(path: &Path, depth: usize) -> bool {
    let Ok(entries) = std::fs::read_dir(path) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let path = entry.path();
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => depth < 3 && has_executable(&path, depth + 1),
            Ok(_) => is_exe(&path),
            Err(_) => false,
        }
    })
}

/// The game folder of a folder that arrived: itself when it's right inside
/// a watched folder, else the one inside the watched folder that holds it.
fn arrived_folder(watched: &[PathBuf], path: &Path) -> Option<PathBuf> {
    let root = watched.iter().find(|r| path.starts_with(r))?;
    let first = path.strip_prefix(root).ok()?.components().next()?;
    Some(root.join(first))
}

/// The folder right inside the watched folder that holds `path` (the game's
/// install folder). A file right in the watched folder (a downloaded
/// installer) is no game folder: the periodic scan covers it.
fn game_folder(watched: &[PathBuf], path: &Path) -> Option<PathBuf> {
    let root = watched.iter().find(|r| path.starts_with(r))?;
    let rest = path.strip_prefix(root).ok()?;
    let mut parts = rest.components();
    let first = parts.next()?;
    parts.next()?;
    Some(root.join(first))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_game_folder_is_the_one_inside_the_watched_folder() {
        let watched = vec![PathBuf::from("/games")];
        assert_eq!(
            game_folder(&watched, Path::new("/games/Silksong/bin/game.exe")),
            Some(PathBuf::from("/games/Silksong"))
        );
        assert_eq!(game_folder(&watched, Path::new("/games/setup.exe")), None);
        assert_eq!(game_folder(&watched, Path::new("/other/a.exe")), None);
    }

    #[test]
    fn a_new_executable_marks_its_game_folder() {
        let root =
            std::env::temp_dir().join(format!("hydra-auto-scan-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Game/bin")).unwrap();
        let root = root.canonicalize().unwrap();
        watch(std::slice::from_ref(&root));
        std::fs::write(root.join("Game/bin/data.pak"), b"x").unwrap();
        std::thread::sleep(Duration::from_millis(500));
        assert!(
            with_state(|s| s.pending.is_empty()),
            "only .exe files count"
        );
        std::fs::write(root.join("Game/bin/game.exe"), b"x").unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while with_state(|s| s.pending.is_empty()) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(with_state(|s| s.pending.contains_key(&root.join("Game"))));
        // not settled before the quiet time
        assert!(take_settled(Instant::now()).is_empty());
        assert_eq!(
            take_settled(Instant::now() + QUIET),
            vec![root.join("Game")]
        );
        // a whole game folder moved in: its executables raise no event
        let outside = root.with_extension("outside");
        let _ = std::fs::remove_dir_all(&outside);
        std::fs::create_dir_all(outside.join("Moved/bin")).unwrap();
        std::fs::write(outside.join("Moved/bin/moved.exe"), b"x").unwrap();
        std::fs::rename(outside.join("Moved"), root.join("Moved")).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while with_state(|s| s.pending.is_empty()) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(
            take_settled(Instant::now() + QUIET),
            vec![root.join("Moved")]
        );
        let _ = std::fs::remove_dir_all(&outside);
        // the game folder leaves: the executables get checked once quiet
        std::fs::remove_dir_all(root.join("Game")).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while with_state(|s| s.removed.is_none()) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(!take_removed(Instant::now()), "not before the quiet time");
        assert!(take_removed(Instant::now() + REMOVED_QUIET));
        assert!(!take_removed(Instant::now() + REMOVED_QUIET), "once");
        stop_watching();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_executables_count() {
        assert!(is_exe(Path::new("/g/Game.EXE")));
        assert!(!is_exe(Path::new("/g/data.pak")));
    }
}
