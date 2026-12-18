//! One app per data folder. A second launch hands its arguments (a
//! `hydralauncher://` link, `--hidden`) to the running app over a local
//! socket and exits.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;

use interprocess::local_socket::{GenericNamespaced, ListenerOptions, Stream, prelude::*};

/// The socket name for a data folder, so test instances on other folders
/// (HYDRA_USER_DATA) run side by side.
fn socket_name(user_data: &Path) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    user_data.to_string_lossy().to_lowercase().hash(&mut hasher);
    format!("hydra-native-{:016x}.sock", hasher.finish())
}

pub enum Lock {
    /// This is the only instance; `on_args` gets later launches' arguments.
    Acquired,
    /// Another instance took the arguments; exit now.
    Forwarded,
}

/// Call before opening the database. `on_args` runs on the listener thread.
pub fn acquire(
    user_data: &Path,
    args: &[String],
    on_args: impl Fn(Vec<String>) + Send + 'static,
) -> Lock {
    // The X11 retry after a Wayland failure runs while the failed process
    // (which holds the lock) waits for it: it is the one instance.
    if std::env::var_os("HYDRA_X11_RETRY").is_some() {
        return Lock::Acquired;
    }
    let name = socket_name(user_data);
    let Ok(ns_name) = name.as_str().to_ns_name::<GenericNamespaced>() else {
        return Lock::Acquired;
    };
    // autoscan fork: the official Hydra (another build on the same data
    // folder) holds it: the player closes it, or this launch stops
    if Stream::connect(ns_name.clone()).is_ok()
        && let Some(other) = other_build()
        && !close_other(&other)
    {
        return Lock::Forwarded;
    }
    // Someone is listening: hand over the arguments, and let it take the
    // foreground (Windows only lets the foreground process do that).
    if let Ok(mut stream) = Stream::connect(ns_name.clone()) {
        #[cfg(windows)]
        {
            #[link(name = "user32")]
            unsafe extern "system" {
                fn AllowSetForegroundWindow(process_id: u32) -> i32;
            }
            const ASFW_ANY: u32 = u32::MAX;
            unsafe { AllowSetForegroundWindow(ASFW_ANY) };
        }
        let payload = serde_json::to_string(args).unwrap_or_else(|_| "[]".into());
        let _ = stream.write_all(payload.as_bytes());
        let _ = stream.write_all(b"\n");
        let _ = stream.flush();
        return Lock::Forwarded;
    }
    let listener = match ListenerOptions::new().name(ns_name).create_sync() {
        Ok(listener) => listener,
        Err(error) => {
            log::error!("single instance: {error}");
            return Lock::Acquired;
        }
    };
    std::thread::Builder::new()
        .name("single-instance".into())
        .spawn(move || {
            for stream in listener.incoming().filter_map(Result::ok) {
                let mut line = String::new();
                if BufReader::new(stream).read_line(&mut line).is_ok()
                    && let Ok(args) = serde_json::from_str::<Vec<String>>(line.trim())
                {
                    on_args(args);
                }
            }
        })
        .ok();
    Lock::Acquired
}

/// autoscan fork: a running Hydra that is another build than this one (the
/// official Hydra, from its own folder): its process id and executable.
fn other_build() -> Option<(sysinfo::Pid, std::path::PathBuf)> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let me = std::env::current_exe().ok()?;
    let own = sysinfo::get_current_pid().ok()?;
    let mut system = System::new().ok()?;
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_exe(UpdateKind::Always),
    );
    system.processes().iter().find_map(|(pid, process)| {
        let exe = process.exe()?;
        let name = exe.file_name()?.to_string_lossy().to_lowercase();
        let hydra = name == "hydra neo.exe" || name == "hydra.exe" || name == "hydra";
        // the same build is the ordinary second launch
        (hydra && *pid != own && !same_file(exe, &me)).then(|| (*pid, exe.to_path_buf()))
    })
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a
            .to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy()),
    }
}

/// Asks to close the other build (before any window, so a system dialog,
/// in the system's language: the app's isn't loaded yet). True once it is
/// gone; false when the player cancels or it won't close.
fn close_other((pid, exe): &(sysinfo::Pid, std::path::PathBuf)) -> bool {
    // no logger yet: stderr
    eprintln!(
        "hydra: another build holds the data folder: {}",
        exe.display()
    );
    let portuguese = sys_locale::get_locale().is_some_and(|l| l.to_lowercase().starts_with("pt"));
    let (title, text, close, cancel) = if portuguese {
        (
            "Outro Hydra está aberto",
            format!(
                "O Hydra oficial (ou outra cópia) já está aberto e usa a mesma biblioteca:\n{}\n\nEste Hydra só abre com ele fechado.",
                exe.display()
            ),
            "Fechar o outro Hydra",
            "Cancelar",
        )
    } else {
        (
            "Another Hydra is open",
            format!(
                "The official Hydra (or another copy) is already open and uses the same library:\n{}\n\nThis Hydra only opens once it's closed.",
                exe.display()
            ),
            "Close the other Hydra",
            "Cancel",
        )
    };
    let answer = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Warning)
        .set_title(title)
        .set_description(text)
        .set_buttons(rfd::MessageButtons::OkCancelCustom(
            close.to_string(),
            cancel.to_string(),
        ))
        .show();
    if answer != rfd::MessageDialogResult::Custom(close.to_string()) {
        return false;
    }
    let mut system = match sysinfo::System::new() {
        Ok(system) => system,
        Err(_) => return false,
    };
    let refresh = |system: &mut sysinfo::System| {
        system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[*pid]), true)
    };
    refresh(&mut system);
    if let Some(process) = system.process(*pid) {
        process.kill();
    }
    // its lock goes with it
    for _ in 0..50 {
        refresh(&mut system);
        if system.process(*pid).is_none() {
            std::thread::sleep(std::time::Duration::from_millis(300));
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    false
}
