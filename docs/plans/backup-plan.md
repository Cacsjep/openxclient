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
| `shiftLocked`, `shiftMissed` (users we locked) | **the current one stays**: an old list would unlock somebody an administrator has locked by hand since, or forget a lock of ours for good | from the backup, and how many is shown before |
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

## Contract for building

### The file (`src\backup\file.rs`, no knowledge of the product)

Magic `OXCBACKUP1\n`, u32 LE length of the head (64 KiB at most), the head as JSON (`format` 1, `version`, `created` RFC 3339, `iterations`,
`salt` base64 of 16 random bytes, `prefix` base64 of 7 random bytes), then the pieces: each is 1 MiB of plain text (the last one 0 to 1 MiB)
sealed with AES-256-GCM, tag behind it. Nonce: prefix, u32 BE number of the piece, one byte 1 for the last piece else 0. Additional data: the
magic, the length and the head as they stand in the file. Key: PBKDF2-HMAC-SHA256 with 600,000 iterations; a file that names fewer than 100,000
or more than 5,000,000 is refused. Exactly one last piece, nothing behind it.

The plain text is a row of entries: u16 LE length of the name, name (UTF-8), u64 LE size, the bytes. Written and read as streams (`Read` / `Write`),
never whole in memory. Names known: `manifest.json` (first), `secrets.json` (both 16 MiB at most), `openxclient.db`, `model.onnx`,
`statistics.db`, `local.mbtiles`; any other, or one twice, is refused. The first piece not opening is "The password is wrong, or the file is
damaged."; a later one "The backup file is damaged.".

### What goes where (`src\backup.rs`)

`TABLES`: `Back` (from the backup), `New` (from the backup on a new installation only, else the current rows stay), `Stays` (not in the
backup). Back: groups, work_schedules, points, connectors, xrules, walls, dashboards, alarm_views, maps, map_pictures, tile_servers, assistants.
New: audit, open_tasks. Stays: xrule_log, views, managed_members. A test asks a fresh `Store` for its tables and fails for one not listed.

Settings keys: Stays: connection, port, vmsInstanceId, takenOver, xrulesStruck, tourShown, terms, updates.*, report.lastDaily,
report.folderSaid, smartClientFolder, backup, backup.last, restoredFrom. New: shiftLocked, shiftMissed, xrulesRecordings,
rules.unreadable, leftRoleMembersNoted. Every other key: Back. Of `report` the `folder` stays the current one.
A key that is Back and is not in the backup is removed by the restore.

The database in the backup: `VACUUM INTO` a file in `<data>\backup-work\`, then there with `secure_delete` on the tables and keys that
stay are emptied and it is vacuumed. Points are persisted before. `<data>\backup-work\` is emptied at each start.

**Secrets are found, not listed**: in that snapshot every settings value that starts with `u1:` and, in every table with a `json` column and in every
settings value that is JSON, every object with a non-empty string `sealed` (at any depth). `secrets.json` is a list of
`{table, id, pointer, plain}` (pointer: JSON pointer to the object, empty for a settings value that is sealed whole). One that cannot be
unsealed is left out and counted; Activity says so. The restore seals each anew at its place and sets `set`. Plain text is overwritten (`zeroize`) after use.

Manifest: `version`, `created`, `installation` (`vmsInstanceId`, made when there is none), `server` (address of the management server),
`site` (id and name, may be missing), `by`, `parts` (names of entries), `counts` (rows of each table that comes back).

**Same installation**: the manifest's `installation` is our own id or the setting `restoredFrom`. After a restore of another one's backup
`restoredFrom` is that id, so a second restore of an old file does not bring old locks over ours.

### Restore

Folder `<data>\restore\`: `upload.oxcbackup` (`.part` while it comes), `staged\openxclient.db` and the other files, `ready.json` (written last,
through a temporary name and a rename: the mark that the start has something to do).

1. *Check*: read the whole file; the database goes to `restore\from.db`, is opened with SQLite's defences (as `api\localtiles.rs` does) and
   `quick_check`; a staged database is made with `Store::open` and the rows of tables that come back or are New are copied by the
   columns both have; secrets sealed anew. A row of a known `json` table whose JSON does not parse is an error. A version newer than ours is refused.
2. *Confirm*: on another installation without "switch on" `enabled` of every xrule and connector becomes false. `ready.json`: created and version of the
   backup, who, same or not. Then the restart.
3. *At the start*, in `main.rs` after `take_over` and before `Store::open`, `backup::finish_restore(&data) -> Option<Finished>`: in one
   transaction of the staged database the rows and keys that stay are taken from the current one (which is opened read-only for that), New ones too on the same
   installation; on a new one the current Activity is put behind the restored one (new ids). A key `restoreMerged` in it makes this step happen once.
   Then: current database folded (checkpoint TRUNCATE) and closed; renamed to `openxclient.db.before-restore` (an earlier one of that name removed); the staged
   one renamed into place; the other files likewise (each replaced file simply goes); `ready.json` and the folder removed.
   Every point where it can be cut off is taken up by the next start: no current database but a staged one: go on; no current and no
   staged one: the before-restore one comes back. An error before the rename leaves the current database and removes the folder; one after it brings the
   before-restore one back. `main` writes the Activity entry (`Backup restored`, ok or not, who) and the log line once the store is open.
4. `openxclient.db.before-restore` is deleted 30 days after the restore (by the loop, by its own time stamp file name or the setting `backup.last`).

**Restart**: `AppState.restart: Restart { asked: AtomicBool, now: Notify }`. In `run` the stop future becomes "asked to stop or restart
asked"; the stop is the ordinary, orderly one; when a restart was asked `run` answers `Err("The service ends to be started again with the restored
data.")`, which under the service manager is `End::Died`: Windows starts it after 30 s. By hand the program ends and says so.

### Routes (all `admin_only` through `settings`; answers in camelCase)

- `GET settings/backup`: `{ service: bool, sizes: {statistics, tiles}, auto: {on, time, folder, passwordSet}, defaultFolder, last: {at, ok, said} | null,
  folderError: string | null, files: [{name, size, at}], job: null | {what: "backup" | "check", done, total}, ready: null | {id, name, size}, failed: null | string,
  staged: null | {name, created, version, same, server, sameServer, site, counts: {table: n}, now: {table: n}, parts, secretsMissing, locked} }`
  `sizes` are 0 when there is nothing. `failed` is why the last job by hand failed, until the next one begins.
- `PUT settings/backup` `{on, time, folder, password?}`: password at least 12 characters; on without one stored is refused; the folder through the rule
  of `report::local_folder` with a sentence about backups, and tried by writing. Empty folder: `<data>\backups`.
- `POST settings/backup/make` `{password, statistics, tiles}`: begins the job, answers the GET. 409 while one runs.
- `GET settings/backup/made/{id}`: the file, as an attachment, streamed; deleted 10 minutes after it was made, and at the start.
- `GET settings/backup/files/{name}`, `DELETE settings/backup/files/{name}`: only a name out of the list as the service reads it.
- `PUT settings/backup/upload?name=`: streamed (`UPLOAD`, in the list of `to_the_end`), to `restore\upload.oxcbackup`; the magic is looked at. Answers the GET.
- `POST settings/backup/check` `{file: name | null, password}`: null is the upload; an empty password uses the stored one. Begins the job.
- `POST settings/backup/restore` `{switchOn}`: needs `staged`; answers `{restart: true}` and then asks for the restart. Not while a job runs.
- `DELETE settings/backup/restore`: forgets upload and stage. They are forgotten after an hour as well.

One job at a time, automatic ones included. `not_too_often` on every write. All in `NOT_TOOLS`. No password in log, Activity or an answer.

Automatic: file `OpenXClient-<first 8 of the installation id>-<yyyyMMdd-HHmmss>.oxcbackup`, written as `.part`, synced, renamed, then ours beyond the newest 7
deleted. Once a day after its time (as `report::due`); after a failure again an hour later, with one Activity entry a day. By hand: `OpenXClient-<yyyyMMdd-HHmmss>.oxcbackup`.
Neither model nor map nor statistics are missing silently: the model is always in, statistics and map only by hand and ticked.
