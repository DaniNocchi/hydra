# Changelog (autoscan fork)

What changes for players in each release of the fork. Snapshots list their
own commits in their release notes; this file is what a **release** says.

How to keep it: every change goes under "Next release" as it lands. If a
later change undoes it (a feature added in one snapshot and removed in the
next), take its line out instead of adding a new one. The release workflow
publishes this part as the release's notes, then moves it under the
release's own heading.

## Next release

## v5.0.4-01 (2026-12-24)

- Based on Hydra **5.0.4** (was 5.0.2): everything new in the official 5.0.3 and 5.0.4.
- The metallic Hydra Neo icon everywhere: app, Windows installer, Linux packages and notifications.
- Windows: the "Another Hydra is open" box now asks Yes/No; before, its OK button didn't close the other Hydra.
- Windows: Settings → Apps shows the fork's full version (like 5.0.2-02) and keeps it current after each Patch.

## v5.0.2-01 (2026-12-18)

First release of the fork, based on Hydra 5.0.2.

### Auto Scan
- New **Settings → Auto Scan** category: off by default; watched folders (add/remove), scan interval and uninstalled-games check in minutes (5 to 1440).
- Finds games in the watched folders as they arrive: a new `.exe` or a whole game folder moved or copied in is scanned once the folder has been quiet for 10 seconds.
- **Ask before adding new games** (on by default): with Hydra on screen a Yes/No pops up right away; otherwise a Windows notification, and the Yes/No appears when Hydra is opened. No means it's never asked again. Off: games are added and a notification says so.
- Recognizes games by their executable names, and when that fails by the game folder's name (exact catalogue title; always asked).
- Links games already in the library to their executables. Games removed from the library are never added back.
- When a game leaves a watched folder it's marked as not installed (it stays in the library); also checked every 30 minutes by default.
- The periodic scan only opens folders that changed, and waits while a game is running.

### Updates
- The fork updates from its own GitHub releases, signed with the fork's key. The **Patch** button in the title bar downloads and installs only when clicked.
- **Get snapshots** (Settings → General → Updates) also offers the test builds.
- The official updater, early access and update reports are off; the fork sends no reports.
- Windows: an installer (per user, no admin, Start menu shortcut, uninstaller) besides the zip.
- Linux: AppImage (updates through Patch), deb and rpm. **Not tested yet**: feedback welcome through the Linux feedback issue form.

### Other
- The settings sidebar shows the fork's version.
- Opening the fork while the official Hydra is running offers to close it (they share the data folder).
