---
title: Limits and settings
description: Every limit of OpenXClient in one place, with the numbers, which of them can be changed and where; and the arguments and environment variables of the service.
---

OpenXClient limits what one person or one page can ask of the service, of Milestone and of the recording
servers, so that one busy page does not starve the others. When a limit is reached the page says so in a
sentence. What OpenXClient does not do at all is on the [feature completeness](../../project/feature-status/) page.

## Signing in and sessions

| | |
| --- | --- |
| Session without **Remember me** | 12 hours from the last use, 24 hours at most |
| Session with **Remember me** | 30 days from the last use, 90 days at most |
| Sessions of one user | 10 |
| Wrong passwords a minute | 5 for one user name from one address, 20 from one address, 100 from everywhere |
| Sign-ins that ask Milestone at once | 4 |
| A sign-in waits for Milestone | 20 seconds |
| A sign-in through an identity provider has to be finished within | 10 minutes |
| Sign-ins through an identity provider begun a minute | 20 from one address, 100 from everywhere |
| User name | 256 characters |
| Administrator rights are asked again | Every 5 minutes of use; without an answer the last one holds for 15 minutes |

## Video

| | At first | Can be set |
| --- | --- | --- |
| Live streams at once, for everybody | 512 | yes, 1 to 4096 |
| People watching one stream live | 64 | yes, 1 to 4096 |
| Archive sessions at once, for everybody | 16 | yes |
| Archive sessions of one person | 4 | yes |
| Cameras one archive session plays | 16 | yes, 1 to 64 |
| Cameras in a grid picked from the tree | 16 | no |
| Rows of the [smart bar](../../start/smart-bar/) | 50 | no |
| Recent picks of the smart bar, per user and browser | 10 | no |
| Cells of a view | 64 | no |
| A [dashboard](../../viewing/dashboards/) | 200 dashboards; 40 widgets each on a grid of 48 × 48; button texts of 60 characters, other texts of 200; addresses of 2000 characters, `https://` only; an uploaded picture about 600 KB; 1.5 MB in all; shared with up to 500 roles; an Inputs and outputs widget names 1 to 20 | no |
| PTZ calls a second per person | 5 | no |
| A PTZ preset | a name of 256 characters, once per camera; a description of 1024 | no |
| A patrolling profile | a name of 256 characters, once per camera; 1 to 50 presets, up to 86,400 seconds at each, 1 to 3,600 seconds for a movement | no |
| A PTZ move without a sign of life from the page | stops after 2 seconds | no |
| A viewer's permission is checked | every 20 seconds | no |
| A lift of a [privacy mask](../../viewing/live/#privacy-masks) | 30 minutes | no |

A live stream is one camera in one size; everybody who watches it shares it, and all users share the number. It protects
the memory of the service: a stream keeps a few seconds of video, about 2.5 MB at 4 Mbit/s and never more than 8 MB and
128 pictures, so 512 such streams take about 1.3 GB. Lower it on a computer with little memory. A person with the same
stream in several windows counts once among its viewers, with up to 16 connections to it and four streams of one camera.

The limits that can be set are read at the start of the service. This release has no page for them; they are
settings in the database of the service, and the defaults suit a system of a few hundred cameras.

## Exports

| | |
| --- | --- |
| Length of one export | 24 hours; a [time-lapse](../../viewing/export/#time-lapse) 31 days, with 10,000 pictures at most |
| Cameras in one export | 16 |
| Size of one file | 2 GB; a camera's video that is larger is split into parts |
| Still images in one export | 10,000 |
| Being written at once | 2 for the service, 1 per person |
| Kept per person | 10 |
| Kept | 10 minutes after it was downloaded, 24 hours at most |
| All exports together | 20 GB at first (can be set, 1 to 10000) |
| Free space that must remain on the disk | 2 GB |

## Object Tools

| | |
| --- | --- |
| Model file | 128 MB |
| Period of one Object search | 7 days, 4 hours of searching at most |
| Object searches at once | 2 per person, 8 for everybody together |
| Finds of one search | 5000, with small pictures for the newest 500; then the search stops and says so |
| Corners of an area | 64 in a search, 16 in a watch |
| Watches running at once, in one browser | 8 |
| Drawn things kept, in one browser | 20 |
| Looks of a watch | 1, 5 or 10 a second, as its **Speed** says (Low, Middle, High) |
| Alert of an area again | After it was empty for 10 seconds |
| Alerts kept, in one browser | 200 |

A watch uses a live stream of its camera and counts among the streams and viewers [above](#video). What
[Object watch](../../viewing/object-tools/#limits-of-object-watch) does not do is on its page.

## Recordings from the camera

| | |
| --- | --- |
| Span retrieved at once | 24 hours |
| Cameras retrieved from at once | 16 |
| Its end | at most a minute after now |

## Forums

| | |
| --- | --- |
| [Forums](../../viewing/forums/) | 200; a group of 60 characters; 50 tags of 30 characters each; 500 roles that read and 500 that write |
| Threads in a forum, posts in a thread | 20,000 and 5,000 |
| Title of a thread | 200 characters |
| One post | 20,000 characters, 100 links, 20 pictures, 400 paragraphs, 1,000 list entries |
| One picture | 2 MB and 4096 pixels on a side as sent (the page makes it smaller to 1600 pixels) |
| All pictures together | 1 GB |
| Pictures of one person that are in no post yet | 40; one that no post uses goes after a day |
| Pages of one person that follow the forums at once | 8 |
| Keeping threads | For good, or 7 to 3650 days after the last post; pinned threads stay |
| Notes of the bell, per user | The newest 200, for 90 days |

## Towards Milestone

| | |
| --- | --- |
| Requests to the management server at once | 6 for everybody together, at most 4 of them for one person |
| Permission changes (devices, groups, overall security, clearing) | One a second for everybody together; at most 600 of one person waiting |
| After 5 requests without an answer | Nothing is sent for 5, 10, 20, 40, then at most 60 seconds |
| Milestone logs | 31 days in one request, 500 rows a page, 2 requests at a time |
| Milestone's event log | 31 days in one request; its filters are counted in the newest 2000 events of the range |
| A log as CSV | 50,000 rows of Activity or of the log (its newest 16 MB), 20,000 of a log of Milestone or of the event log |
| Status is collected | Only while somebody looked at it in the last 90 seconds |
| Work schedules check Milestone | Every 60 seconds at first (10 to 3600, on the General page) |
| A user that OpenXClient deactivated and Milestone no longer lists | Forgotten only after two readings at least 60 seconds apart did not name the user |
| The service stops | Within 25 seconds of being asked. A running export is ended by the stop and has to be started again. |

## AI assistant

| | |
| --- | --- |
| Questions | 10 a minute per person; one answer at a time per person, 4 for everybody together |
| One answer | 5 minutes, 16 steps of the model, 40 lookups |
| Silence of the model | 120 seconds; 5 seconds to connect |
| One talk | 200 messages and about 1.5 MB; the oldest questions are let go |
| What the model is given of one lookup | 64 KB for Claude, 40 KB for another model; an answer over 256 KB is refused |
| Things shown as rows at a time | 64 |
| Cameras opened by it | 16 |
| Changes on one card | 200; a card holds ten minutes and is pressed once; 10 presses a minute per person |
| Assistants set up | 20 |
| Name of a model, address, key | 200, 2000 and 1000 characters |

## Per person and minute

Beyond these the answer is "Too many requests of this kind. Wait a moment":

| | A minute |
| --- | --- |
| Timeline of the archive | 120 |
| Previous and next recording | 60 |
| Refresh of the status | 60 |
| The list of alarms | 20 |
| Alarm statistics | 20; as a file 6 |
| Activity, the log, Milestone's logs and the event log as CSV, together | 6 |
| What changed in the alarms (the page asks every 5 seconds) | 30 |
| One alarm with its history, and the people alarms can be assigned to, together | 60 |
| Changes of alarms (each change counts once, however many alarms) | 30 |
| Triggers of a user-defined event | 30 |
| Look-aheads of the rule wizard (each step asks Milestone what comes next) | 120 |
| Lists of the pickers of rules and alarm definitions | 120 |
| Choices of the event of an alarm definition | 120 |
| New, changed, made anew and copied rules, together | 30 |
| New, changed and copied alarm definitions, together | 30 |
| Alarm definitions opened | 60 |
| The list of rules, and the list of alarm definitions | 60 each |
| The overall security of all roles (the page asks every 3 seconds while it fills) | 240 |
| Appointments and series of a time profile: added, changed, removed | 30 |
| Views and folders: new, saved, moved, renamed, deleted (together) | 30 |
| PTZ presets: read | 120 |
| PTZ presets: new, changed, made the default, deleted, taken over from the camera | 60 |
| Patrolling profiles: read | 120 |
| Patrolling profiles: new, changed, deleted | 60 |
| Patrolling started or stopped | 30 |
| XRules: new, changed, deleted | 30 |
| XRules: tests and actions run by hand | 30 |
| XRules: requests to the address of a "HTTP request arrives" node, from one computer and to one address | 120 each |
| XRules: what a metadata device sent ("Pick from recordings" of a "Metadata arrives" node) and "Try" of such a node, together | 30 |
| XRules: searches in what a metadata device sent | 120 |
| XRules: "Read now" of a data point of a connector, "Find topics" and each folder "Find nodes" opens, together | 30 |
| Connectors: new, changed, deleted | 30 |
| Connectors: tests | 30 |
| Data points: new, changed, deleted | 30 |
| Data points of a connector: added, changed, removed, together (counted apart from the line above) | 240 |
| Data storage: changes | 30 |
| History of data points and statistics of charts (charts, overlays over recordings, tracks of maps) | 120 |
| Maps: positions of the moving items of a map (an open map asks every second) | 300 |
| Bookmarks and evidence locks of a part of the timeline, read | 120 each |
| Every evidence lock of the cameras played (the button with their number) | 20 |
| Dashboards shown: the list and each one opened, together | 120 |
| Dashboards made, changed, copied and deleted, together | 30 |
| Values of overlays over live pictures (the page asks every 5 seconds) | 120 |
| Overlays made, changed and deleted, together | 30 |
| Forum posts: threads started, replies and edits, together | 20 |
| Forum threads changed (title, tags, pin, close, move) and threads or posts deleted, together | 60 |
| To-dos ticked in forums | 120 |
| Searches in forums (one at a time) | 60 |
| Forums: the list, a thread, a post, and what is marked as seen, followed or read | 240 each |
| Forum pictures: uploaded, and shown | 30 and 600 |
| Forums: the bell, people to mention, things to link to, "Threads about this" | 120 each |
| Forums made, changed and deleted, together | 30 |
| Alarm views shown (an open one reads its settings every 30 seconds) | 120 |
| Alarm views made, changed and deleted, together | 30 |
| States of inputs and outputs (a widget asks every 15 seconds) | 240 |
| Bookmarks added, changed and deleted, together | 30 |
| Evidence locks set, changed and lifted, together | 30 |
| Tasks of Milestone stopped | 30 |
| Outputs activated, deactivated or triggered | 30 |
| Cameras whose recordings are retrieved from their own storage, each camera of a request counted (looked at whether it may be: 120) | 32 |
| Readings of the [statistics](../../guide/statistics/) (the page reads each measure once, every 30 seconds) | 120 |
| The tasks Milestone is working on (the round button asks every 10 seconds) | 120 |
| Licence tasks (activate, request file, activated file, another licence file, stop automatic activation), together | 6 |
| Values of the filters of the event log | 60 |
| Checks of the redirect address of an external identity provider | 60 |
| Rules in a file: exports, looks at a file and imports, together (an import also counts once among the rule changes) | 6 |

Reading everything again from Milestone (F5 on the tree) is taken 30 times a minute per person. Beyond that the
service answers with what it read last, without an error.

## In one request

More than this is refused, not cut:

| | |
| --- | --- |
| Members or devices in one change | 500 |
| Cameras in one request | 64 |
| Addresses in one scan of a range | 254 |
| Logins tried by a scan | 3 |
| Drivers a scan tries | 100 |
| Name of a thing | 256 characters; a device group 200; a view 80 |
| Devices in a device group | A warning from 400 (Milestone's advice) |
| Alarms in the statistics | The newest 20,000 of a range of at most 366 days |
| Alarms in the list | The newest 1000 of a state; the list says when there are more |
| Rules, events, profiles or alarm definitions drawn in a list | 500; the search looks through all, and the list says how many it leaves out |
| Cameras in the tree and on the Cameras page | 5000; a line says how many are left out |
| Comment on an alarm | 1000 characters |
| XRules | 200 rules, 40 nodes in a rule, 500 data points of your own and 500 values of connectors; 8 values picked by a node, 200 characters each; 200 "MQTT message arrives" nodes in rules that are on; 32 Modbus and 32 MQTT connectors; MQTT topic 300 characters, message sent 8 KB, received 128 KB; 32 email connectors, an email to 20 recipients with 4 pictures and a text of 8 KB, and the emails an hour set on the connector; the newest 200 lines of the run log of each rule (40,000 in all); 4 pages of one user watch at once |
| Maps: moving items | 50 on a geographic map |
| XVideo-Wall | In one node 500 users and user groups and 16 cameras, 64 sources of an event; 8 open pages of one user follow it |
| Reason before recordings are opened or exported | 500 characters, one line; more is cut |
| A bookmark | A header of 100 characters, a description of 2000; at most a day long |
| An evidence lock | 16 cameras, at most 31 days; a header of 100 characters, a description of 2000 |
| Evidence locks in the list of the cameras played | 200 |
| Bookmarks of a part of the timeline | The newest 1000; a sentence says when there are more |

## Rules and events

| | |
| --- | --- |
| Exceptions of one occurrence of a series in a time profile | Set in Management Client |
| A change of an appointment or series of a time profile | Removes it and adds it anew |
| A series of a time profile | Every 1 to 999 days, weeks, months or years; until a day, after 1 to 999 times, or without end; each time lasts less than a day |
| An appointment of a time profile | Lasts at most a year; a subject of at most 256 characters |
| Instructions of an alarm definition | Set in Management Client |
| Data sources of generic events | Set in Management Client |
| Settings of a plug-in's action that name items of the plug-in | Every item of every plug-in is offered (Milestone does not say which kind the action wants); a rule that has them keeps them when it is copied or another part is changed |
| Events of a plug-in that Milestone does not list | Shown as "Unknown event"; a rule with one is changed here only by choosing another event |
| An action with devices added to a rule that does not have it | Milestone does not take it: the rule is made anew, with a new id |
| A new user-defined event | Can be triggered only once Milestone's event service knows it (measured: one was still unknown after more than an hour) |
| Name of a rule, an alarm definition or an event | 256 characters |
| [Rules in a file](../../guide/rules-events/#rules-in-a-file) | An export names at most 500 rules; an import takes a file of up to 200 rules and 2 MB, and replaces at most 2000 things another system has by those of this one |
| A rule of a file whose event only the other system has (its user-defined, generic and analytics events, the events of a plug-in) | Not imported; make it here with the wizard |
| A rule of a file that names a preset, a patrolling profile or a video wall monitor this system lacks | Not imported |
| An imported rule | Arrives switched off |

## Storages and archives

| | |
| --- | --- |
| Retention time of an archive | Longer than that of the storage or archive before it, shorter than that of the next one |
| Archives that can be deleted | The last one of a storage |
| Schedule of an archive | Once a day, or every 1 to 23 hours between two times of the day; weekly and monthly ones are set in Management Client |
| Path of an archive | Chosen when it is added, not changed afterwards |
| Frame rate of an archive | 0.00028 to 100 pictures a second |

## Kept for how long

| | |
| --- | --- |
| Statistics | 1 GB at first (100 MB to 100 GB, System › OpenXClient › Statistics); the oldest days go first. Points of 30 seconds for 7 days, of 5 minutes for 30 days, then hourly; a range of at most 366 days; the recording span of at most 5000 cameras, each asked once an hour; four streams of a camera drawn |
| [Data storage](../../guide/data-storage/) | 200 data points; 2 GB at first (100 MB to 100 GB) and 365 days (1 to 3660), the oldest values go first. Every value and a position 30 days, 5-minute values 366 days, hourly values, switches and texts until the limits; a Chart widget shows 1 to 8 lines, data points and statistics together |
| Log files | 30 days and 500 MB together at first; a new file after 20 MB and with every day (General page) |
| Detailed logging | Switches itself off after an hour |
| Activity | Until it reaches 100 MB; then the oldest tenth goes |
| Daily reports | 365 days at first (1 to 365, Reports page) |
| Device inventory and recordings report | At most 5000 hardware or cameras; first and last recording are asked for at most 10 minutes |
| Exports | 10 minutes after they were downloaded, 24 hours at most |
| A forum picture that no post uses | 1 day |
| A server report waiting for its download | 10 minutes; at most 200 MB |
| The previous certificate (`.bak`) | 30 days |
| The self-signed certificate | Valid 820 days, renewed 30 days before its end |

## Arguments and environment

The installed service needs none of these: the installer sets them. They are for running `openxclient.exe` by
hand.

| Argument | Environment | |
| --- | --- | --- |
| `--listen <address:port>` | `OXC_LISTEN` | Where the page is served. `127.0.0.1:5290` at first; the installed service uses `0.0.0.0:<port>`. A [port set in the page](../../start/installation/#change-the-port) takes the place of this one. |
| `--data <folder>` | `OXC_DATA` | The data folder. `%ProgramData%\OpenXClient` at first. |
| `--http` | | Serve without encryption. For development only. |
| `--reset-connection` | | Forget the stored service account and end: the first setup is asked again once the service is started. See [Troubleshooting](../troubleshooting/#the-service-account-no-longer-works). |
| `--reset-port` | | Forget the port set in the page and end: once the service is started it listens on the port of `--listen`. |
| `--open`, `--open docs` | | Open the page, or the documentation, of the installed service in the browser. The entries in the Start menu and on the desktop do this. |
| `--service` | | Run under the Windows service manager. Set by the installer. |
| `--help` | | Print these |

The installer has properties of its own: `PORT`, `DESKTOPSHORTCUT`, `INSTALLFOLDER`; see
[Installation](../../start/installation/#options-on-the-command-line).
