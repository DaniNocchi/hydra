# Security Policy

This is the **Auto Scan fork** of Hydra, kept by one person. It isn't run by
the official Hydra team.

## Reporting a vulnerability

Report vulnerabilities privately through GitHub:
[Report a vulnerability](https://github.com/DaniNocchi/hydra/security/advisories/new).
Only the fork's maintainer sees the report.

Don't report a vulnerability in a public issue, Discord or any other public
channel.

Please include:

- what is affected (Auto Scan, the Patch updater, the fork's build and release
  workflows, or something else) and which fork version (shown at the bottom of
  the Settings sidebar);
- the steps to reproduce it, with a proof of concept if you have one;
- what an attacker gains.

I'll reply in the advisory, keep you posted while I work on a fix, and credit
you in the published advisory unless you ask me not to. This is a hobby
project, so replies can take a few days.

## Supported versions

Only the newest fork builds get security fixes:

- the latest release (e.g. `v5.0.2-01`);
- the latest snapshot (e.g. `v5.0.2-01-Snapshot.07`), for people who turned
  on snapshots.

Older releases and snapshots don't get fixes. Update with the Patch button.

## Scope

In scope, the parts this fork adds or changes:

- **Auto Scan:** folder watching, scanning and adding games;
- **the Patch updater:** the update feed, Ed25519 signature checks and
  installing updates from this fork's GitHub Releases;
- **the fork's GitHub workflows:** building, signing and publishing releases,
  and syncing with upstream.

Out of scope:

- bugs that also happen in official Hydra: report those to the official
  project through its
  [security policy](https://github.com/hydralauncher/hydra/security/policy);
- Hydra's services on hydralauncher.gg, which this fork only uses;
- the games, download sources and file hosters Hydra lets you use;
- the missing Windows code signature (SmartScreen warnings are expected);
- reports from automated scanners without a working proof of concept.
