//! autoscan fork: keeps the version that Windows shows in Settings > Apps
//! right after a Patch.
//!
//! The installer writes the version into its uninstall entry once. Patch
//! replaces the app's files but not that entry, so on start the app writes
//! its own fork version there. Only when this copy is the installed one:
//! the zip and the official Hydra are left alone.

/// Inno Setup's uninstall entry: the installer's AppId plus `_is1`.
#[cfg(any(windows, test))]
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{6E1B8C52-3F0A-4C3B-9D1E-A7A5F0C2B9D4}_is1";

/// The version shown to the user: the fork's tag without the leading `v`
/// (`v5.0.2-01` → `5.0.2-01`).
#[cfg(any(windows, test))]
fn display_version(tag: &str) -> &str {
    tag.strip_prefix('v').unwrap_or(tag)
}

/// Runs off the UI thread: a few registry reads, at most one write.
pub fn sync() {
    #[cfg(windows)]
    std::thread::spawn(|| {
        if let Err(error) = registry::sync() {
            log::warn!("Couldn't update the installed version: {error}");
        }
    });
}

#[cfg(windows)]
mod registry {
    use std::path::Path;

    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE};

    use super::{UNINSTALL_KEY, display_version};

    pub(super) fn sync() -> std::io::Result<()> {
        let Some(tag) = hydra_update::fork_tag() else {
            return Ok(()); // a local build has no fork version
        };
        // not installed with the installer (zip, or uninstalled): nothing to do
        let Ok(key) = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(UNINSTALL_KEY, KEY_QUERY_VALUE | KEY_SET_VALUE)
        else {
            return Ok(());
        };
        let location: String = key.get_value("InstallLocation")?;
        let exe = std::env::current_exe()?;
        if !same_folder(exe.parent(), Path::new(&location)) {
            return Ok(()); // another copy, e.g. a zip somewhere else
        }
        let version = display_version(tag);
        let shown: String = key.get_value("DisplayVersion").unwrap_or_default();
        if shown != version {
            key.set_value("DisplayVersion", &version)?;
            log::info!("Installed version shown in Windows: {version}");
        }
        Ok(())
    }

    /// Inno writes the folder with a trailing `\`; Windows paths ignore case.
    fn same_folder(exe_dir: Option<&Path>, installed: &Path) -> bool {
        let normal = |p: &Path| {
            p.to_string_lossy()
                .trim_end_matches(['\\', '/'])
                .to_lowercase()
        };
        exe_dir.is_some_and(|dir| normal(dir) == normal(installed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_drops_the_v() {
        assert_eq!(display_version("v5.0.2-01"), "5.0.2-01");
        assert_eq!(
            display_version("v5.0.2-02-Snapshot.03"),
            "5.0.2-02-Snapshot.03"
        );
        assert_eq!(display_version("5.0.2"), "5.0.2");
        assert!(UNINSTALL_KEY.ends_with("}_is1"));
    }
}
