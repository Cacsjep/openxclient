# Changelog

Notable changes to OpenXClient, newest first. Format: [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
versions: [Semantic Versioning](https://semver.org/). New changes go under **Unreleased**; a release renames that
section to its version and date, and the release workflow copies it into the GitHub release. Each entry is one
short line in plain words (what the user gets, not how).

## [Unreleased]

Nothing is released yet: this section becomes 0.1.0, the first release under the name OpenXClient. Before it
the project was developed in private under another name ("Milestone Commander"); nothing was published under
that name.

### Added

- Rules and alarm definitions name the items and kinds of plug-ins; what Milestone cannot name says "Unknown …" and why when you point at it, never an id.
- Names that OpenXClient keeps of Milestone's configuration are read again as soon as Milestone announces a configuration change.
- Sign in with your own Milestone basic user; Milestone decides what you may see and change.
- A feature completeness sheet in the documentation: every row of what Milestone's clients offer, with its status, the effort of what is missing, what cannot be built, what only OpenXClient has, and a percentage reckoned from the rows.
- A service account, stored once on the computer of the service, for work schedules, reports and status.
- Overview: four figures in one band (cameras online, recording servers, the fullest storage, device licences), the recording servers as a table and the cameras by state; what is wrong is shown where it belongs.
- Device groups for cameras, microphones, speakers, metadata, inputs and outputs, with drag and drop.
- The Configuration side is a rail of the areas (Overview, Servers, Rules, Devices, Security, System) with the tree of the chosen area beside it; Security holds Users, Roles and Work schedules, and Warnings on top while a user has one; a state icon on a rail button or a folded row says something inside is down or warns; Alt+1… chooses an area.
- One picker for everything chosen from a list: search, ticks, folders, "All …" standing for its whole kind, and switched-off things hidden until "Show disabled".
- List pages as cards, strips, lanes and tables: user groups, work schedules and reports as cards, users as a directory under their letters, recording servers as strips, failover servers as lanes per group, device groups and cameras as tables that fold open.
- Menus without a title line, with the key that does the same beside an entry.
- The rows in the lists of rules, alarm definitions and XVideo-Wall have the menu of the tree (right mouse button or menu key).
- States, chips and fill bars look the same on every page; a storage that is nearly full says so in words in the table of storages.
- Messages (toasts) at the top right, under the round button, each with the icon of its kind.
- Add hardware with a scan of addresses or a range, or with Express scan, which finds the devices on the network of the recording server by itself; rename, enable, update, move, replace and remove hardware; change its password.
- Camera page with the tabs Info, Settings, Streams, Record, Motion, Events, Client and Privacy, one search and one save bar.
- Live view with 4 to 36 tiles on a page, H.264 and H.265 decoded in the browser, JPEG as fallback.
- Roles as one table with two views: Members (user groups as circles that open into their users) and Areas (the overall security of every role, read in the background and filled in as it comes).
- Roles: create from a template or as a copy, members, overall security, and the effective device permissions of a role in one grid, with where each permission comes from.
- Basic users: create, new password, activate, deactivate, delete; warnings for users in several roles.
- A tour of five short pages for the first person who signs in after the installation, shown once and never again.
- User groups and work schedules: users can sign in to XProtect during their shift only.
- A user group can ask its members for a reason before they play back or export recordings; the reason is written to Activity.
- Reports: roles and users (daily and on demand, PDF and Excel) and camera permissions (PDF and CSV).
- Servers: recording servers with storage, failover, multicast and network settings; failover servers and groups; the mobile server.
- Licence pages and system status.
- XVideo-Wall: when an event comes, chosen users and user groups see cameras or a view in a tab of their Viewing mode, for a time; administrators make the entries and can show one now.
- Rules and events: rules with a wizard (on an event, in a time interval, on a recurring time), shown as a card When, If, Then, Until whose blocks open their step (also on the last step of the wizard); how it stops, with the stop actions of plug-ins; copy, delete, switch on and off. A new rule is switched on unless the last step of the wizard says otherwise; a rule made switched off is never live.
- Alarm definitions: a page in three parts (trigger, when, handling), the same three as steps of a new one, copy and delete.
- The list of rules shows each rule as a strip (when, if, then, until) with its event, sources and actions by name; the list of alarm definitions is grouped by event group, each with its priority and event.
- User-defined events (new, rename, trigger, delete), time profiles, notification profiles, analytics events and generic events: list, new, change and delete.
- Time profiles: the calendar of a calendar profile (appointments by day, series in words) with add, change and remove of appointments and series.
- Viewing mode: cameras, camera groups, own and shared views and XProtect views in a grid with a layout editor; a view can be linked.
- XProtect views: make, rename, change (layout and cameras) and delete them in the Viewing mode, in your private group (administrators everywhere); a change other than the name makes the view anew in XProtect.
- Tabs in the Viewing mode: every pick opens a tab of its own (Ctrl or Shift on a camera grows the selection in the open tab unless it is pinned); pin, close, close others, close all, drag to reorder, the middle mouse button closes a tab that is not pinned, and a sequence that shows the tabs one after the other every 10, 30 or 60 seconds. The browser keeps the tabs.
- The Viewing tree shows how every camera is by its icon (online, offline, not licensed, disabled or unknown); the tip of its row has the word and the reason of the recording server.
- Archive: recordings of several cameras on one clock with a timeline that has a row per camera (recordings and motion), speeds, reverse, single pictures, previous and next recording.
- PTZ: move, zoom, click to centre, presets and home.
- Snapshot of the shown picture.
- Alarms in the Viewing mode: the list of the alarms you may see with the number of new ones on the switch, a message for a new alarm, the cameras of an alarm live or from the alarm inside its dialog, with a short timeline around the moment of the alarm (the grid stays as it is), and acknowledge, put on hold, close, assign and comment for one alarm or several.
- Export of recordings: mark a span on the timeline in Archive and get the cameras' own video as MP4 or Matroska files, or still images (JPEG) at an interval; up to 16 cameras of the view and 24 hours in one export. Several files come as one ZIP with `export.txt` (cameras, span, who, and the SHA-256 of every file); a video larger than 2 GB is split into parts. The export is kept until it is downloaded, 24 hours at most.
- Smart bar: **Ctrl+K** in both modes (or from the menu of the corner) opens one field that finds cameras, camera groups, views, XProtect views, open alarms, the pages of the Configuration and commands (the other mode, Live or Archive, a time in Archive, the alarms, the Client Settings, the theme, full screen, sign out), and goes there. Recent picks come first; Tab chooses several cameras for one grid. The key is a Client Setting.
- Viewing: the side with the cameras and views folds away when its edge is dragged to the left; a small tab at the left edge of the window brings it back.
- Digital zoom in live view and in Archive: the mouse wheel zooms towards the pointer, up to 8×, a drag moves the picture; Escape or the badge on the picture goes back.
- Stream statistics over the pictures, for every cell: frames per second received and shown, bit rate, resolution, codec, dropped pictures, decoder queue, last GOP, and the recording server, hardware and address of the camera.
- Client Settings, kept in the browser: dark or light theme, camera names always or on hover, pictures in their own shape or filling the pane, recording and motion dots, stream statistics.
- One round button at the top right opens the other mode (Viewing or Configuration), the smart bar, Client Settings (in the Viewing mode), Documentation and Sign out; in the Viewing mode it stands at the end of the row of tabs. Administrators also find Configuration beside Live and Archive.
- Install OpenXClient as an app from Chrome or Edge ("Install as app" in the Client Settings; needs a trusted certificate or localhost).
- The number of cameras recordings are played for at once is a setting (`archiveMaxCells`, 16 by default), and cells beyond it say so.
- Server report for administrators (Connection page): one ZIP with logs, settings, Activity and what Milestone says about itself, without secrets, optionally with names and addresses anonymised.
- Activity says why for every change Milestone refused, not only that it failed.
- Every request has a reference that is in the log, on the calls to Milestone it caused, in Activity and at the end of an error message; the Log page filters by level, user, reference and part.
- Log level and the size and age of the log files are set on the Connection page while the service runs; faults of the page in the browser are written to the log.
- When Milestone stops answering, OpenXClient waits and says "Milestone is not answering, trying again in N s" instead of asking again and again.
- Activity log, service log, and the audit log and system log of Milestone, each with a search, columns to choose and widths to drag; the logs with filters added from a "Filter" menu. In a narrow window each entry's message takes a second line across the table.
- A certificate of your own for the page (PEM or PFX), replaced without a restart.
- Windows installer (MSI) with the service, the firewall rule and HTTPS with a certificate made at the first start.
- The installer uses a data folder that is there already only when nobody but the system can have made or changed it; any other is renamed to `OpenXClient.set-aside-<time>`, and a new one is made.
- An icon of its own: the program, its entry in the list of installed programs and its Start menu entries show the mark of OpenXClient.
- "OpenXClient" on the desktop (of all users) opens the page. `DESKTOPSHORTCUT=0` on the msiexec command line leaves it out; an update keeps that choice.
- The documentation as a website (a start page, a Download page for the installer of the latest release, the Changelog with `CHANGELOG.md` to download, the user guide) and as a copy inside the product ("Documentation" in the menu of the top right corner).

### Upgrading from a pre-release build

A build under the earlier name was never released; whoever ran one from the sources gets these changes with 0.1.0.

- **New names.** The program is `openxclient.exe`, the Windows service `OpenXClient`, the data folder `%ProgramData%\OpenXClient` with `openxclient.db` and `openxclient.log`, the environment variables `OXC_LISTEN` and `OXC_DATA`. `MC_LISTEN` and `MC_DATA` are still read, with a warning in the log.
- **The data comes along by itself.** At a start without anything of its own (no connection, no user group, work schedule or view), OpenXClient copies the database (settings, stored connection, user groups, work schedules, views, Activity), the certificate and the reports from `%ProgramData%\MilestoneCommander`. The old folder is left as it is; delete it when you no longer need it. A copy that fails is taken away again and tried at the next start. The old log, exports, a PFX file and its password are not copied.
- **Only from a folder that is the system's.** The old folder and every file taken from it must belong to SYSTEM, the Administrators or the account of the service, and nobody else may be allowed to write there; a folder that still has the rights Windows gives under `%ProgramData%` (Users may create files) is not taken, and the log says why. Restrict it first (`icacls`), then start the service again.
- **Stop the old service first.** While a Windows service `MilestoneCommander` runs, nothing is taken over and the log says so.
- **A data folder chosen with `--data` or `OXC_DATA`** that holds `commander.db` is taken over where it is: the database is copied to `openxclient.db` beside it.
- **When the stored connection cannot be read** by the account the service runs as now, the log says so and the first setup is asked for again on the computer of the service, with the user groups, work schedules, views and Activity in place.
- **The installer does not replace an installed "Milestone Commander".** It is a product of its own (new upgrade code): uninstall the old one first.
- **The service runs as its own Windows account** (`NT SERVICE\OpenXClient`), no longer as LocalSystem, and the stored password of the service account is sealed for the account that stored it. A password sealed for the whole computer by an early build is read and sealed anew. One sealed for another account (a build run by hand under your own account, then the installed service) cannot be read: the first setup is asked once more, and the log says why.
- **The firewall rule** covers the Domain and Private profiles; `FIREWALLPUBLIC=1` on the msiexec command line adds Public.
- **Installer.** `PORT` and `FIREWALLPUBLIC` given on the command line of an installation or an upgrade win over the remembered values. It needs Windows 10 or Windows Server 2016 or newer, and refuses a `PORT` that is no number from 1 to 65535. To change the port of the installed version, remove it and install it again with `PORT=…`; the data folder stays.
- **A report folder outside the data folder** needs write access for the account of the service: until it has it no report is written, and the Reports page, the log and Activity say so.
- **Everyone signs in once more:** the session cookie is now `__Host-oxc_session`. The browser keeps the theme and the remembered user name; widths and last tabs start anew.
- **The import of user groups from the predecessor service (MAUARM) is gone.**

### Changed since the pre-release builds

- Section headers have the primary colour on every page; "sign in" is the one word for it; titles are in sentence case.
- After a PTZ move is refused, nothing more is sent until the pointer is released.
- The log starts a new file every day and at 20 MB and keeps 30 days (500 MB at most); live, archive and PTZ connections are written with their duration and volume.
- The members of all roles are read in one request instead of one per role; clearing device permissions is paced like every other permission change.
- Deleting says what was deleted in the same words everywhere ("Deleted user group …"); the titles of the Overview cards have the colour of section headers.
- Sign-in answers within 20 seconds when the management server is busy, with a sentence instead of a long wait.
- Activity, reports, user groups, work schedules, the log and the connection are for administrators only, reading included.
- Whether somebody is an administrator is asked from Milestone again while they are signed in (within five minutes), not only at sign-in. A refusal by Milestone means no administrator; while Milestone does not answer the last answer counts for 15 minutes at most.
- The service runs as its own Windows account instead of LocalSystem, the stored password is sealed for that account, and the firewall rule covers the Domain and Private profiles only.
- A remembered sign-in ends after 90 days at the latest; the session cookie has the `__Host-` prefix over HTTPS.
- Detailed logging always goes back to Normal after an hour.
- Wrong passwords are counted per name and address, per address and for all, before Milestone is asked. A right password never counts, whatever fails after it; what one count refuses is not counted into the others; the computer of the service itself is held back by name only, unless the request came through a proxy on it (a forwarding header says so).
- The page no longer sends `Strict-Transport-Security`: a browser would hold it for every port of the host name, which is usually the management server's too.
- The service stops within 25 seconds (it was up to 75), so that an upgrade or a removal by the installer does not give up on it; a running export is ended by the stop and has to be started again.
- A change of permissions (overall, of devices, of device groups, Clear) and of the members of a device group shows at once in what everybody may see, without waiting for the next reading.
- One person runs one export at a time; all exports together take at most 20 GB (`exportsMaxTotalGb`) and none is written while the disk has less than 2 GB free.
- The timeline and previous / next recording need the "Read sequences" permission of the camera; an export is downloaded only while the camera may still be exported.
- A report folder must be on a drive of the computer of the service, not on a share.
- A self-signed certificate is renewed while the service runs; a replaced certificate is kept for 30 days.
- Somebody who is not an administrator no longer sees what they cannot use: the OpenXClient section of the tree, and the buttons and menu entries for users, roles and whatever Milestone is known to refuse them.
- A change of somebody's administrator role shows in the open page within a minute, without signing in again.
- While the Viewing mode is on the screen the Configuration asks nothing and shows no live pictures; it picks up where it was when it comes back.
- Dates and times are written one way everywhere, as the browser's language has them.
- Activity has the column Reference; a press on it shows the lines of the log of that request.
- Deleting a role also deletes the empty view group Milestone made with it, and the dialog says so.
- What Milestone refuses when something is created (a password that is too simple) is said as a plain sentence.
- Explanations inside the pages are gone; what an action has as a consequence is said in its question.
- A dialog with fields no longer closes by a press beside it once something was typed.
- The Configuration opens the page that was open before a reload.
- Add hardware warns before more cameras are enabled than device licences are free.
- Deleting or stopping an export, deleting a view and taking devices out of a group by the Delete key ask first and say what was done.
- "Add hardware" is shown to who has Read and "Manage hardware" on a recording server, as Milestone asks for it, not to who may edit recording servers.
- A shared view of somebody else can be kept as a view of one's own ("Save as view…").
- The date and time in Archive and in the export dialog are typed in fields of their own, in the order and with the 24 or 12 hours of the browser's language, like every other time of the page.
- A change of the administrator role waits while a page has unsaved changes or a dialog is open, and says so.
- When the address of the management server is set (first setup, Connection page), the reason it was not reached is said: the name does not resolve, the connection was refused, no answer in time, the certificate is not trusted, or the address sends on to another one.
- Moments in Activity (a snapshot, an archive span, an export) are shown in the manner of the browser's language.
- The certificate section says until when the previous certificate is kept.
- The Viewing tree is used by keyboard like the Configuration tree; PTZ buttons work with Space and Enter, and the arrow keys move the camera.
- The Overview is laid out anew: four figures in one band, below them the recording servers as a table and the cameras by state, and for administrators users, roles and work schedules as rows. It keeps one width on a wide screen and no longer has a separate "Needs attention" list: what is wrong is shown where it belongs.
- Fewer lines of text: counts that a list, a table or a badge shows already, sentences that introduce a control and the second line of an empty page are gone from the pages and dialogs of the Configuration.
- The search of a page (roles, users, the permissions of a role, camera tiles, devices of a recording server, the settings of a camera or a hardware) is an icon at the end of its row: press it to get the field, press it again to clear and hide it.
- Add hardware: the method is chosen from three cards; the free device licences stand beside the title of the dialog; the connection (HTTP or HTTPS) stands first on the logins step, which is left only with a user name; the factory default login is no longer offered; the Express search can be cancelled, and its line of counts is gone.
- A device group counts and shows the cameras of the groups below it too.
- The logs have a "Filter" menu instead of a row of lists. In the Milestone audit log and system log, "Filter" adds the field to filter by to the bar, with its values; a small button takes it away again. The Log does the same for User, Reference and the new Part. The fields that were added are kept in the browser, their values are not.
- Activity, Log and the Milestone audit and system log: the table scrolls inside itself in both directions with its head in place, "Columns" chooses which columns are shown, and the width of a column is dragged at the edge of its head (all kept in the browser per page).
- Viewing: the title above the pictures is gone; the tab and the row in the tree say what is shown. In Live the switch between Live and Archive is a pill that floats over the bottom edge.
- Viewing: the bar "N cameras shown" under the tree is gone. "Save as view…" is in the menu of a camera, a selection, a group, "All cameras" and the pictures (right mouse button).
- The trees carry no numbers any more: neither how much is in a row nor how many cameras of a group are offline.
- Live tiles have no "Try now" button any more: a tile that waits tries again by itself.
- Archive: the timeline has a thin row per camera (recordings as a bar, motion as a stripe inside it, the names on the left, the scale beneath) in place of one thick band, and is lower than before. With more than eight cameras the rows are thinner and the row under the pointer says its camera. While one camera is enlarged, the timeline shows the row of that camera alone.
- An export is deleted from the service once it was downloaded. The download that took the whole file takes the export off the list and deletes its files; a download that stopped half way leaves it. Without a download it is kept for 24 hours, as before.

### Fixed since the pre-release builds

- Two administrators who change the same user group, work schedule, XVideo-Wall entry or shared view no longer overwrite each other: the second is told, and sees it as it is now.
- Users, roles, user groups and work schedules changed by somebody else show by themselves on an open page.
- A time profile, event or camera made a moment ago can be chosen in the rule wizard and in the role editor without signing in again.
- A changed storage size or retention shows in the Overview and the list of recording servers at once.
- A link to the Archive with a time that is no date no longer freezes the page.
- A password sent in a wrong form, or repeated by a wrong server address, is never shown or logged.
- Requests that never end are given up, so nobody without a login can fill the memory of the service with them.
- A link to a camera group or view that is gone, or not yours to see, says so; the Viewing mode no longer stays at "Reading the cameras".
- The smart bar finds the pages of "Rules and events", and the side follows to the area of a page opened from the Viewing mode.
- The keyboard focus stays where it was after a save that was refused, in dialogs, wizards and pages.
- A tip no longer stays over the next page when what it belonged to is gone.
- Archive: the button of the exports is no longer cut at the right edge in a window of about 1600 pixels.
- XVideo-Wall: the list says how long an entry shows also in a narrow window.
- A page that was open while OpenXClient was upgraded loads itself anew before the next sign-in. It used to go on with its old scripts, and the Archive then said "There is no such address." and had an empty timeline.
- Several users chosen in the tree can be deleted together, from their menu or with the Delete key; the menu of several users under "Basic users" did not appear at all.
- Creating or deleting several users or roles within a minute no longer ends in "Too many requests" with a stale page.
- Somebody who signs in after another person in the same tab no longer sees that person's device groups, search text or selection, nor a note about the cameras of that person's last view.
- Role editor: a tick stays visible while its device is read; a save that was stopped or failed in part says how many changes were not saved and keeps them; a save with nothing to send says nothing.
- New basic user: after the user was created and adding to a group failed, a second press no longer uses another name typed meanwhile.
- A camera dropped into a view is kept when its layout is changed or the view is duplicated right after.
- PTZ: a move whose start got no answer is stopped once more when the answer could still have arrived, also when a preset, home or centre was asked for in between; the same move asked again while a stop is owed is sent after the stop instead of being dropped; a press of the pointer no longer stops a move it just began (Firefox).
- Work schedules: a user locked by OpenXClient is not forgotten because one reading of Milestone left the user out, nor because two readings within a minute did.
- Server report: the password of the service account is taken out whatever its length, also where it stands directly before a letter, inside JSON or in an address.
- A certificate of the management server that Windows does not trust is said as such in every language of Windows.
- The installer remembers the folder of the program for an update, as it does the port; run once more as a repair it keeps port, firewall profiles and folder whatever its command line says.
- The data folder belongs to the Administrators after an installation, also when somebody else had made it before.
- The installer takes its firewall rule away at a removal; an installer of the same version that was built anew replaces the installed one instead of standing beside it.
- A certificate key renewed by a run by hand (`--reset-connection`) stays readable for the installed service.
- Deleting a role keeps its view group when a view was saved into it meanwhile.
- The hourly look at the certificate also runs while there is no connection to Milestone.
- Stopping an export that got ready meanwhile no longer deletes the finished file; a download that is refused says so in the page.
- The upgrade no longer resets the rights of the private key of the certificate to inherited ones.
- Role editor, Devices: a tick made just before Save could be left out of the save.
- The record Milestone leaves of a deleted basic user is cleaned up, also for users deleted elsewhere.
- Activity names a deleted basic user instead of its id.
- A request for a camera that no longer exists says so (404) instead of an error of Milestone.
- The recorder page in a narrow window: tiles keep a readable width and the Why column of the list
  has room.
- The page a tab had open is kept per user: somebody else who signs in in that tab starts on the
  Overview.
- Tree: Ctrl on a second row after a plain press on the first chooses both, so dragging takes both.
- Timeline: the label of the clock no longer lies over the label of a tick.
- Creating a basic user whose name is taken says so in plain words.
- PTZ: a stop that did not get through is sent again until it does, a move whose start got no answer is stopped, and cameras are stopped when the service stops.
- A session that is over is dropped (with the password kept in memory) by itself, not only when its browser comes back.
- One busy user can no longer hold all requests to Milestone; long lists and frequent refreshes are limited.
- Replacing the certificate can no longer leave a certificate and a key that do not belong together.
- An export that fails or is stopped gives one entry in Activity; the 2 GB limit of a file is kept exactly.
- CSV files (reports, server report) no longer hold cells a spreadsheet would run as a formula.
- A change that Milestone or the own database did not take is no longer answered as saved, and Activity says how it ended.
- The log file is no longer emptied when it cannot be put aside.
- Role editor, Devices: Discard while permissions were still being read could leave changes that a later Save wrote without showing them.
- Changing a shared view no longer takes out of it the cameras the person changing it may not see.
- After signing out, nothing of the previous person stays: lists, open dialogs, exports, timers.
- Archive: a single step with a camera shown twice steps the right camera; changing the grid keeps the time and playing; the link in the address follows the clock; "Next recording" at the newest recording says that there is none.
- A link that names more cameras than a grid holds, or cameras that cannot be shown, says so.
- "Change layout" counts rightly how many cameras do not fit.
- Add hardware: the dialog cannot be closed by Escape while it adds; an address whose adding failed can be scanned again.
- New basic user: when the user was created but a group could not be set, pressing the button again no longer fails with "already exists".
- Archive and PTZ connect again by themselves after the service restarts, with growing pauses, and stop trying after sign-out.
- Problems reading the overall security of a role, the timeline or the hardware menu are shown instead of being dropped.
- A work schedule changed a moment before the page is left is saved.
- Archive: Pause (and every button with an icon that changes) takes every press. A press on the icon of the Play / Pause button was lost while the recordings played.
- Archive: the timeline stays where it was dragged to. It could spring back to where the drag began, or step back for a moment after the release.
- The licence page shows what the Management Client shows: add-on products by their names ("XProtect Incident Manager") and no rows for add-ons nobody uses.
- The page of a failover server or mobile server that is switched off opens at once: it no longer waits to hear whether the server answers. The tree shows that.
- A browser that had other cookies for the same host was signed out right after signing in.
- Add hardware: an Express search in which no hardware took one of the logins says "Nothing found" instead of a failure, and a search that was cancelled is waited for before the next one starts.
