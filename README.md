<div align="center">

<img src="resources/icon.png" width="128"/>

<h1>Hydra Launcher: Auto Scan fork</h1>

<p><strong>An unofficial fork of <a href="https://github.com/hydralauncher/hydra">Hydra Launcher</a> that finds your games' executables on its own.</strong></p>

[![release](https://img.shields.io/github/v/release/DaniNocchi/hydra?label=fork%20release)](https://github.com/DaniNocchi/hydra/releases)
[![upstream](https://img.shields.io/github/v/tag/hydralauncher/hydra?sort=semver&label=upstream)](https://github.com/hydralauncher/hydra/tags)

</div>

> [!IMPORTANT]
> This is **not** the official Hydra Launcher and is not made or supported by the Hydra team.
> Please don't report bugs from this fork to them. For the official app, go to [hydralauncher.gg](https://hydralauncher.gg).

## What this fork adds

Everything from the official Hydra stays the same. On top of it:

### Auto Scan

Install or extract a game into one of your watched folders and Hydra notices it on its own. No need to press **Scan** in the library. Auto Scan is **off by default**: turn it on in **Settings → Auto Scan**.

- **Asks first (by default).** A Windows notification says a new game was detected; click it and Hydra asks **Yes** or **No**. Say No and you won't be asked about that game again. Turn **Ask before adding new games** off and it adds the game straight away and tells you.
- **Only games Hydra's catalogue knows.** A game is recognized by its `.exe` name (Hydra's list of game executables). When no game uses any `.exe` in a folder, the folder's name is looked up in the catalogue, and only an exact title match counts. Those games are always asked about, even with asking turned off. Anything else is left alone.
- **Finds the executable** of games already in your library that don't have one yet.
- **Respects your choices.** A game you removed from the library is never added back.
- **Light on your PC.** It doesn't walk your drives on a timer. Instead it uses:
  - **Folder notifications** from Windows: when a new `.exe` or a game folder shows up in a watched folder, it waits until that folder has been quiet for 10 seconds (every change starts the 10 seconds over, so a game still extracting or copying isn't scanned half-way), then scans only that game's folder.
  - **The process watcher** (part of the official Hydra, always on): when you start a game that's already in your library, its `.exe` gets linked right away. It doesn't add new games.
  - **A periodic scan** (every 60 minutes by default) that only opens folders whose contents changed since last time, using an index of folder timestamps kept in Hydra's own database. Nothing is written into your game folders.
  - **An uninstall check**: a few seconds after something leaves a watched folder, and every 30 minutes by default, games whose `.exe` is gone are marked as not installed (they stay in your library).
- **Pauses while you play.** The periodic scan and the 30-minute uninstall check wait until your game closes. The folder notifications and the process watcher keep running.

Settings live in **Settings → Auto Scan**:

| Setting | Default | Notes |
| --- | --- | --- |
| Turn on auto scan | Off | Everything below works only when it's on |
| Ask before adding new games | On | Off: adds and notifies |
| Watched folders | Your downloads folder | **Add folder** / **Remove** |
| Scan interval | 60 min | 5 to 1440 |
| Uninstalled games check | 30 min | 5 to 1440 |

### Updates through the Patch button

The official updater is turned off. This fork updates only from **its own** [Releases](https://github.com/DaniNocchi/hydra/releases):

- When a new fork build is out, a **Patch** button shows up in the title bar.
- Nothing downloads until you click it.
- Every update is checked against the fork's signing key. Unsigned or tampered updates are refused.
- Two kinds of builds:
  - **Releases**, `v5.0.4-01`: what Patch offers. The number after the Hydra version starts over at 01 whenever the fork moves to a new Hydra version. The release notes list what really changed since the release before ([CHANGELOG.md](CHANGELOG.md)).
  - **Snapshots**, `v5.0.4-02-Snapshot.03`: test builds on the way to release 02, published as pre-releases. Patch offers them only with **Settings → General → Updates → Get snapshots** turned on.

New official Hydra versions are merged into the fork automatically, built and released by GitHub Actions, so the fork follows upstream without anyone building it by hand.

## Install

### Windows

1. Download the latest `Hydra-Neo-...-windows-x64-setup.exe` from [Releases](https://github.com/DaniNocchi/hydra/releases) and run it (no admin needed; it installs to `%LOCALAPPDATA%\Programs\Hydra Autoscan`, with a Start menu shortcut and an uninstaller).
2. Or take the `...-windows-x64.zip` instead and extract it anywhere, for example `C:\Games\HydraFork`.
3. **Close the official Hydra first.** Both use the same data folder, so your library and settings carry over.
4. Zip: run `Hydra\Hydra Neo.exe`. Both update through the Patch button.

The fork's executable isn't code-signed with a paid certificate, so Windows SmartScreen will warn you the first time: click **More info → Run anyway**.

### Linux

> [!WARNING]
> **The Linux builds haven't been tested yet.** If you try them, please [open an issue](https://github.com/DaniNocchi/hydra/issues/new?template=2-linux.yml) saying what worked and what didn't (your distro, AppImage/deb/rpm, and the log from `~/.config/hydralauncher-native/logs`).

1. Download the latest `Hydra-Neo-...-x86_64.AppImage` (or the `.deb` / `.rpm`) from [Releases](https://github.com/DaniNocchi/hydra/releases).
2. AppImage: `chmod +x Hydra-Neo-*.AppImage` and run it. The Patch button updates the AppImage in place. deb: `sudo apt install ./Hydra-Neo-*.deb`. rpm: `sudo dnf install ./Hydra-Neo-*.rpm`. The deb and rpm update by installing the new one.
3. As on Windows, close the official Hydra first: both use the same data folder.

## How the fork is built

| Workflow | What it does |
| --- | --- |
| [`fork-sync.yml`](.github/workflows/fork-sync.yml) | Every 6 hours, merges the newest official Hydra release into `autoscan`. Stops if there's a conflict. |
| [`fork-build.yml`](.github/workflows/fork-build.yml) | Runs the tests, builds the Windows zip and the Linux AppImage, deb and rpm, signs the update feeds and publishes a snapshot (`v<version>-<release>-Snapshot.<n>`) or a release (`v<version>-<release>`). |

Pushes to `claude/**` branches run the tests and the Windows build without publishing anything.

The fork's own code lives mainly in:

- `crates/hydra-core/src/auto_scan.rs`: settings, folder index and linking
- `crates/hydra-gpui/src/services/auto_scan.rs`: folder watcher and timers
- `crates/hydra-gpui/src/pages/settings/autoscan.rs`: the settings page
- `crates/hydra-gpui/src/services/app_update.rs` and `crates/hydra-update`: the Patch updater

## License

Same as Hydra: the [Apache License 2.0 with the Commons Clause](LICENSE). You may use, change and share it, but you may not sell it. Some bundled components keep their own licenses; [NOTICE](NOTICE) lists them.

Hydra is made by [Los Broxas](https://github.com/hydralauncher). This fork only adds the features above.
