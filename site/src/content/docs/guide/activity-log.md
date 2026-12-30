---
title: Activity, log and server report
description: What OpenXClient writes down. Activity, the record of who changed what; the log of the service with a reference per request; and the server report for support.
---

OpenXClient keeps two records of its own and can pack them for support. All three are under **System >
OpenXClient** and for members of the Administrators role only.

| | |
| --- | --- |
| **Activity** | Who did what through OpenXClient, in sentences. For people. |
| **Log** | Every request, every call to Milestone and everything the service does by itself. For finding a fault. |
| **Server report** | One ZIP with logs, settings and state, for somebody who helps you. |

Milestone's own logs are on [another page](../milestone-logs/).

## Activity

![Activity](../../../assets/screens/activity.png)

Every change made through OpenXClient gets one entry, also when Milestone refused it:

| Column | |
| --- | --- |
| **Time** | |
| **By** | Who was signed in; "Service" for what OpenXClient did by itself |
| **What** | For example "Camera renamed", "Role deleted", "User deactivated", "Certificate replaced" |
| **Reference** | The reference of the request. Press it to see the lines of the Log that belong to it. |
| **Detail** | The thing, and for a changed value the old and the new one: `name: "old" -> "new"` |

The search finds words in all of it. **Columns** chooses which columns are shown, and the right edge of a
column's head is dragged to change its width (a double click gives it back); the Log has the same. Both are
remembered in this browser.

Also written down, although nothing changes: signing in and out, the start of a live view (once in ten minutes
per person and camera), opening and watching the archive, snapshots, PTZ moves, exports and their downloads,
reading Milestone's logs, downloading a log as CSV, downloading a server report.

Of [forums](../../viewing/forums/) the titles of threads are written down, never the text of a post. Ticks, following a
thread and what you have read are not written.

A password never appears: a changed password reads "(changed)".

Activity is kept in the database of the service until it reaches 100 MB; then the oldest tenth goes.

## As a CSV file

**CSV**, at the bottom of Activity, of the Log and of [Milestone's logs](../milestone-logs/), downloads a file for Excel
or another program. It holds everything that matches what is set on the page (search, level, filters, time range, order),
not only the rows in sight, and every column, also those you hid.

- Times are written as `2026-12-10T17:23:14.940+01:00`: local time of the service with its zone.
- Passwords and other secrets are taken out, as in the log. A text that a spreadsheet would take for a formula begins
  with an apostrophe.
- A file has at most 50,000 rows of Activity or of the log (the newest 16 MB of it, as on the page) and 20,000 of a log of
  Milestone. When something was left out, a message and the last line of the file say so.
- Each download is an entry in Activity, with the search and the filters.

## Log

![The Log page](../../../assets/screens/log.png)

The log of the service is the file `openxclient.log` in the
[data folder](../../start/installation/#the-data-folder-backup-and-move), and the page **Log** shows it:

- the columns **Time**, **Level** (an icon: red for an error, orange for a warning, blue for normal, grey for detail;
  point at it for the word), **Part**, **Reference** and **What**,
- a search and the levels **All / Normal / Warnings / Errors**,
- **Filter** adds a field to filter by: **User**, **Reference** or **Part**. The small button beside it takes
  it away again,
- **Follow** keeps showing new lines as they are written.

### One line per event

```text
2026-12-10T17:23:14.940+01:00 INFO  api rid=1a2b3c4d5e6f POST /api/login status=200 ms=191 user=anna
```

Local time with its zone, the level, the part of the service, the reference, then what happened. From the log
alone you can say who did what, on which thing, with which calls to Milestone, how long it took and how it
ended:

- one line per **request** of a page, with its answer, its duration and the user,
- one line per **call to Milestone** that the request caused, with the same reference,
- the Activity entries, the opening and closing of live, archive and PTZ connections, the start and the stop of
  the service with its version and settings,
- faults of the page in the browser, which the page reports to the service by itself.

Passwords, tokens, cookies, private keys and licence codes are taken out of every line before it is written.

### The reference

Every request has a reference (`rid=…`). It is on the lines of the log, in the column Reference of Activity,
and at the end of an error message in the page: "(reference 1a2b3c4d5e6f)". On the Log page, add
**Reference** from **Filter** and type it there to see everything that belonged to that one request. What the service does by itself has `rid=-`.

### Level and files

**System > OpenXClient > General**, section **Logging**:

| | |
| --- | --- |
| **Level** | **Errors only**, **Warnings and errors**, **Normal** (at first) or **Detailed** |
| **A new file after** | 1 to 200 MB, 20 at first. A new file also starts with every day. |
| **Keep files for** | 1 to 365 days, 30 at first |
| **All files together at most** | 10 to 10000 MB, 500 at first. The oldest files go first. |

The level changes at once, without a restart. **Detailed** always switches
itself off after an hour and is not kept over a restart: it is meant for catching one thing.

Older files are named `openxclient-<day>-<time>.log`.

## Server report

![Certificate, logging and server report on the General page](../../../assets/screens/connection.png)

**System > OpenXClient > General**, section **Server report**: choose the **Days of logs** (1, 3, 7 or 14),
tick **Anonymise names and addresses** if you like, and press **Download**. You get one ZIP file to send to
whoever helps you.

It holds the log files of those days, a summary of warnings and errors, Activity, the settings of the service,
the work schedules and user groups by name, the list of reports, a summary of its database, and what Milestone says about itself: version, sites,
counts, recording servers with their state, and a licence summary without codes.

**Never in it:** passwords (the password of the service account is searched for and removed by its value, also directly beside
punctuation and in the forms JSON and an address give it),
session cookies, tokens, private keys, licence codes.

**With Anonymise:** users, computers, IP addresses, cameras, hardware and other devices, roles, groups, views,
work schedules and XVideo-Wall entries are replaced by stand-ins such as `user-1`, `host-2`, `ip-3`. A stand-in is the same in
every file, so the report still reads as a whole. The list of who is who is never written anywhere. Names
shorter than three characters and the built-in role names stay.

The report is at most 200 MB; beyond that the oldest logs are left out, and the file `manifest.txt` in it says
so. It waits ten minutes for its one download and is then deleted from the service. The download is written to
Activity.

Read a report before you send it: it is made to carry no secrets, but it does describe your system.
