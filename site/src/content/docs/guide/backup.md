---
title: Backup and restore
description: One file with everything OpenXClient keeps, made by hand or every day, and restored on the same computer or a new one.
---

XRules, data points, connectors, sounds, dashboards, maps, alarm views, overlays, forums, user groups and work schedules exist only in
OpenXClient. A backup of Milestone does not have them. The page **System > OpenXClient > Backup** makes a backup of
them and puts it back. It is for members of the Administrators role only.

## Make a backup

Under **Back up now** enter a password twice (12 characters or more) and press **Back up**. The file
`OpenXClient-<date>-<time>.oxcbackup` is then downloaded. The **Local map file** of the
[tile servers](../tile-servers/) is left out unless you switch it on, because it can be large.

The file is encrypted with your password. It holds names of people and cameras, and the passwords and keys of
connectors, HTTP nodes, tile servers and AI assistants. **Whoever has the file and its password can read them**, so
keep it as you keep passwords.

## Automatic backups

Under **Automatic** switch it on, set the time and a password. A backup is then written every day into the folder,
and the newest 7 are kept. One that was missed, because the service did not run, is made up for. A failed backup is tried again an hour later and noted in
[Activity](../activity-log/) once a day.

- The folder is `backups` in the [data folder](../../start/installation/#the-data-folder-backup-and-move) at first.
  Choose a folder on another drive, so that a broken disk does not take the backups with it.
- A network share cannot be chosen. Let your backup program pick the files up from the folder.
- Automatic backups do not hold the local map file.

Each file of the list can be downloaded, restored or deleted.

## Restore on the same computer

This brings back what was broken or deleted.

1. Press **Restore** beside a file of the list, or **Choose file…** under **Restore** for a file you downloaded.
2. Enter the password of the file. For a file of the automatic backups it may stay empty.
3. Look at what is in the backup and what is there now.
4. Press **Restore…** and confirm. The service restarts, which takes about a minute, and the page loads again.

Some things stay as they are now: the Activity, the statistics, the users that work schedules locked, the connection to Milestone,
the port, the certificate and the chosen folders. The database from before is kept for 30 days as
`openxclient.db.before-restore` in the data folder.

## Move to a new computer

1. Make a backup on the old computer, with the local map file switched on if you want it.
2. **Stop the service on the old computer.** Otherwise both run the same work schedules and rules.
3. [Install](../../start/installation/) OpenXClient on the new computer and do the first setup.
4. Open **Backup**, choose the file, enter its password and check the summary.
5. XRules and connectors arrive switched off. Turn on **Switch XRules and connectors on** to have them as they were.
6. Press **Restore…** and confirm.

Then set up what belongs to the computer: the [certificate](../../start/installation/#certificate-and-https), the port
and the folder for [reports](../reports/).

A backup of another Milestone system can be restored too, with a warning: its cameras and roles do not fit, and
nothing is translated.

## What is in a backup

| In it | Not in it |
| --- | --- |
| User groups, work schedules, XRules, data points and their values, connectors, sounds, the settings of Data storage | Milestone's own configuration and recordings |
| Dashboards, alarm views, overlays, forums and maps with their pictures, tile servers, AI assistants | The password of the Milestone service account |
| Passwords and keys of connectors, HTTP nodes, tile servers and assistants | The certificate and its key |
| Settings, the model of Object Tools | The history of [Data storage](../data-storage/), statistics, Activity, logs, the run log of XRules, exports, reports |
| The local map file, if switched on | What each browser keeps (object watches, layout, client settings) |

## A lost password

The password cannot be read or reset, and without it no backup can be opened. For automatic backups press
**Change…** and set a new one. It is used from the next backup on; older files keep their old password.

## Limits

- A backup of a newer version of OpenXClient is refused. Update first.
- There is one full restore. Single parts cannot be restored.
- A downloaded backup waits on the service for 10 minutes. A chosen file that is not restored is forgotten after an hour.
- One backup or check runs at a time.
- A restore that fails leaves everything as it was, and the page says why.
- When the service does not come back after a restore, start the service **OpenXClient** on its computer. A service
  started by hand is always started by hand again.
