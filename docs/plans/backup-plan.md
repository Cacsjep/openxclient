# Plan: backup and restore

Status: a plan, nothing is built. The owner's choices are made (at the end).

## Why

XRules, data points, connectors, dashboards, maps, alarm views, user groups and work schedules exist only in
OpenXClient. A backup of Milestone does not have them. Today's way (documented under "The data folder, backup and
move") is to stop the service and copy the folder. It has three holes:

- **Secrets do not move.** They are sealed by Windows for the service's account on that computer. On a new one the
  MQTT passwords, the passwords and tokens of HTTP nodes and the keys of tile servers and assistants are lost. The
  documentation says so of the service account only, and that "everything else" moves: to be corrected.
- It needs a stop, a person and rights on the server, so it is not done regularly.
- Copying an old folder back also brings back old state that is dangerous (see "What must not come back").

## What it is for

1. The computer is lost, or the service moves: install, first setup, restore.
2. Something was broken or deleted: back to yesterday on the same installation.

Not for: things Milestone keeps (roles, views, rules, devices), recordings, and what each browser keeps by itself
(object watches, layout, Client Settings). The page says this in one sentence.

## What goes in

| Part | In the backup |
| --- | --- |
| User groups, work schedules, XRules, data points with their values, connectors, dashboards, alarm views, maps with their pictures, tile servers, assistants | always |
| Settings (reports, limits, statistics, assistant, hooks, address for Smart Client, terms of a lift and so on) | always |
| Activity | always |
| Secrets of connectors, HTTP nodes, tile servers, assistants | always (owner, 2026-12-30) |
| The model of Object Tools (about 20 MB) | always |
| `statistics.db` (up to its set size, 1 GB by default) | a tick, off |
| The map file of the Local tile server (can be many GB) | a tick, off |
| The Milestone service account's password | **never**: the first setup on a new computer asks for it anyway |
| Certificate and key | **never**: belongs to the computer and its name |
| Exports, reports, logs, server reports, run log of XRules | never |

The service account stays out on purpose. No route hands out its password today. In a backup whose password the
administrator chooses, any OpenXClient administrator could decrypt it and read it.

## The file

- `OpenXClient-<date>-<time>.oxcbackup`, one file, **always encrypted with a password** (12 characters or more): it holds
  names of people and cameras, addresses of hooks and secrets.
- AES-256-GCM in pieces, key from the password by PBKDF2-HMAC-SHA256, both from `ring`, which is a dependency already.
  Each piece is bound to its number and the last one is marked, so a cut or reordered file is refused. No new dependency.
- The head, readable without the password: format version, program version, date. Inside, first a manifest: what is in
  it, how many of each, the id of the Milestone site, the id of the installation; then the database, the secrets, the files.
- The database is taken while the service runs with `VACUUM INTO` (one consistent state, on the thread for blocking
  work), into a temporary file in the restricted data folder, deleted afterwards. Data points are saved first.
  Secrets are unsealed in memory only and never written unencrypted.

**Nothing may be forgotten later.** One table in `backup.rs` says for each table and each settings key: goes in, comes
back, stays. Tests fail when the database has a table that is not listed, and when a sealed value is found in a filled
database that the backup did not collect. So a feature with a new table cannot be added without deciding this.

## Restore

1. Choose the file, type its password. The service streams it into the data folder, checks it whole and shows what is in it:
   date, version, counts, whether it is of this Milestone system, what is there now and will be replaced.
2. "Restore" (says what is replaced, confirmation).
3. The service makes a **database of its own** and copies the known rows into it. The database out of the file is never used
   itself: it is outside data. Secrets are sealed for this computer. The result lies ready beside the current database.
4. The service restarts and changes the two databases at the start, before a rule, a schedule or a cache is
   running. The rules, points and connectors live in memory, so a change under a running service is not attempted.
   The restart uses what the installer set up: ending without "stopped", which Windows restarts after 30 s (twice a
   day). When it does not come back, and for a run by hand, the page says to start the service.
5. The replaced database is kept as `openxclient.db.before-restore` for 30 days. If the change fails at any step the
   earlier database goes on, with an ERROR line and an Activity entry.

A backup of a **newer** version is refused with a sentence; an older one is taken and brought up to date as at an update.

### What must not come back

| State | On the same installation | On a new one |
| --- | --- | --- |
| `shiftLocked`, `shiftMissed` (users we locked) | **the current one stays**: an old list would unlock somebody an administrator has locked by hand since, or forget a lock of ours for good | from the backup, and the names are shown before |
| Activity | the current one stays, so that a restore cannot wipe a trail | from the backup |
| `connection`, `port`, `vmsInstanceId`, certificate, folder settings, `takenOver` | stays | stays (as set at the first setup) |
| `open_tasks`, `xrulesRecordings`, `rules.unreadable` | stays | from the backup |
| `xrulesStruck`, `tourShown`, notes about updates | stays | stays |

"Same installation" is decided by `vmsInstanceId`.

### Rules act

- On a **new** installation restored XRules and connectors come **switched off**, with a tick "Switch them on as they
  were". Otherwise the old computer, if it still runs, and the new one would both switch outputs and send messages.
  Work schedules have the same trouble, so the card says: stop the old service first.
- On another Milestone system the ids of cameras and roles do not fit. It is allowed with a clear warning; nothing is
  translated in this version.

## Automatic backups

- Off or daily at a time, into a folder on a drive of the server, the newest 7 kept, one a day, so 7 days at most (owner, 2026-12-30); no setting for it.
  Counted by files, not by age: when backups fail for a week, the last good ones stay. Default folder
  `backups\` in the data folder; the page recommends another drive.
- No network share: that is a decision for reports already (`report::local_folder`), and the same function is used. A
  backup program picks the folder up from there.
- The password is kept sealed for this. **It cannot be shown again**, and without it no backup can be read: said where it is set.
- A failure is an Activity entry (once a day, not each try) and a line on the page. Before writing, free space is checked;
  a file is written as `.part` and renamed; only our own files are ever deleted.

## The page

System › OpenXClient › **Backup**, administrators only:

- *Back up now*: password twice, the two ticks, Download.
- *Automatic*: switch, time, folder, password; below it the list of files with Download, Restore and Delete.
- *Restore*: choose a file, password, the summary, Restore.

Activity entries: backup downloaded, automatic backup failed, settings changed, backup deleted, restore begun, restored, refused.
All routes are under `settings/backup` (`admin_only`), under `not_too_often`, one at a time, and in `NOT_TOOLS`: the assistant
gets none of it.

## Steps

1. **Backup by hand**: `src\backup.rs` (format, list of what goes in, secrets), `src\api\backup.rs`, the page with
   "Back up now", the tests of completeness and of a changed, cut or wrongly opened file.
2. **Restore**: check, stage, change at the start, the table above, before-restore copy. Not released without step 1's
   files being read back in a test, whole, on a second data folder.
3. **Automatic**: timer, folder, keeping, list.
4. **Documentation**: a page "Backup and restore", the corrected part of the installation page (its table lacks
   `statistics.db`, `tiles\` and `objecttools\` too), `features.json`, one changelog line, the guide (2.2, 2.3, 2.4, 2.9, 4.5, 5.5, 9).

All four are released together (owner, 2026-12-30: automatic backups are in the first version).

**To be tried for real before a release:** restore on the dev instance; move into an empty second data folder under
another Windows account (so that sealing anew is really used); the restart of an installed service, which must be done on
a test computer, not on the installed service here; a power cut between the two renames (simulated in a test).

## Not in this version

- Restoring single parts: one backup, one full restore (owner, 2026-12-30).
- Translating ids to another Milestone system, network shares, cloud storage, a backup before each update.

## Decided by the owner

1. Secrets of connectors, HTTP nodes, tile servers and assistants in the file: **yes** (owner, 2026-12-30). The page says that
   whoever has the file and its password can read them.
2. Single parts: **no**, one backup and a full restore (owner, 2026-12-30).
3. Automatic daily backups in the first version: **yes**, 7 days at most (owner, 2026-12-30).
