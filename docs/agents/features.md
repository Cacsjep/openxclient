> Part of the guide `AGENTS.md`: section 8, feature status. Read the register `AGENTS.md` first.

## 8. Feature status

### 8.1 The public sheet and its figures

The public sheet is **`site\src\data\features.json`**: update it in the same change as the feature. It
is kept in line with the code; keep it there.

- **Rows** (`areas`): one per thing Milestone's Management Client, Smart Client or Web and Mobile Client offers, each
  with one status: `built`, `differ` (the need met in OpenXClient's own way) or `missing`. Built is built: the public texts
  do not say what was tried (section 9); what was not is the list "Not exercised" below and the [U] of section 6. A missing row has a
  `plan` (`planned`, `check`: to be found out first whether it can be done, `not planned`, `left out`) and an `effort`: `low`, `medium`, `high` (plain work with documented
  interfaces), `extreme` (only through Milestone's .NET MIP SDK, hosted beside the service), `impossible` (not even
  that; "probably" where not certain) or `unknown` (not measured, not settled by the documentation). A row that
  covers part of a thing is split, so every row has one status. A claim about Milestone names its `source`
  (`openapi`: Milestone's OpenAPI description of Config REST; or a section here).
- **The two figures** (`site\src\lib\features.ts`, reckoned at build time), each a bar of built, built differently and
  missing: **Overall** (every row compared with Milestone's clients) and **What we plan to build** (built, differ and missing
  rows with `plan` `planned` only). Built and differ count 1, missing 0 (extreme too); impossible rows are left out of both, and
  `extras` and `service` never count. The page states the rule in one sentence under the bars; the start page shows Overall.
- **Coming next**: above the table, the missing rows with `plan` `planned`, one line each linked to its row (a sentence when there is none), then that the plan is open with a link to the issues on GitHub (not offline).

### 8.2 Built: sign-in, Configuration, devices, servers, licences

**Built**

- Sign-in with the user's own Milestone login (basic user, or a Windows account: tried with a local account of the
  management server), Remember me, first setup on the service's computer; the Viewing mode alone for who may not read the
  configuration (5.1; [U] with recordings and on 2026 R2).
- Sign-in through an external identity provider, its settings, its claims and the claims of a role (5.8, 6.1).
- User groups (named lists of users, used by work schedules), work schedules (lock and unlock users),
  roles as one matrix with the lenses Members and Areas (the overall security of every role, read in the
  background, 6.5) and the role editor (members, overall security, device permissions with origin, group
  permissions, Clear with preview).
- Reports: roles and users (daily, on demand), camera permissions, device inventory and recordings (on demand, PDF and Excel; [M] 2026 R2, 2026-12-23: both written against a system with 19 hardware and 17 enabled cameras).
- A page for each area of the Configuration, opened by its rail button and by its top row in the tree; the Overview
  without a tree beside it (4.5).
- Tree with hardware directly under the recorder, device groups, multi-select, context menus, drag and
  drop.
- Hardware: add wizard with manual scan and Express scan (the
  factory-default login is not offered by the page), settings, removal with a confirm
  dialog and no typing, password.
- Add hardware with a check first: an RTSP source or an ONVIF device (4.5.1). [M] 2026-12-23, through the page on one
  camera: both checks, an ONVIF add refused by Milestone for a device it has already, an ONVIF add and an RTSP add with
  the Universal driver, each to its first picture (6.7). [U] a PTZ device, audio, H.265, a secure address, a device
  that takes only the user token, a sub-administrator.
- Several cameras set at once (4.5), exercised on own test cameras of two models (2026-12-17).
- Devices: properties from definitions, streams, recording storage, motion regions, privacy mask, client
  settings, events; a page, rename and enable for microphones, speakers, metadata, inputs and outputs (6.8);
  the recorded metadata of a metadata device with its XML (6.12); an output activated, deactivated or triggered by hand.
- Servers: recording server tabs (Info, Storage, Failover, Multicast, Network), a recording server deleted from its menu, storages and their archives (6.10;
  exercised against a real system without recordings, 2026-12-16), failover servers and groups, mobile server, its status and who uses it (6.10).
- Statistics over time with their settings (4.5 of the page in `statistics.js`), seen working against a real system (2026-12-17).
- Licence and system (System › Milestone): one page with the licence and the management server (the site's name changed; 6.10).
- Licence activation online and offline, another licence file, automatic activation stopped (6.9).
- Licence pages, system status, live view (tiles, WebCodecs, JPEG fallback), Activity, own log (2.7),
  server report for administrators (2.8), Milestone audit and system logs, the rule log (6.14), Milestone's event log for administrators (6.14), own
  certificate, installer.
### 8.3 Built: Viewing mode, Archive, PTZ, export, alarms

- Viewing mode: tree of cameras, camera groups and the views of XProtect in their folders (views changed, made, moved and deleted,
  folders made, renamed and deleted where the user may: 6.13); grid with a layout editor, drag from the tree; tabs and a sequence through them; Live
  or Archive; links by hash; digital zoom (also by a rectangle); Smart Map and hotspot cells of XProtect views (6.19), a hotspot made by a right click, a map of ours or a dashboard in a cell of a view; stream statistics; settings of the browser.
- Archive: playback of up to `archiveMaxCells` cameras on one clock with a timeline (recordings,
  motion), speeds, reverse, single pictures, previous and next recording or bookmark.
- PTZ: move, zoom, click to centre, presets, home; dead-man stop; back-off after a refusal.
- Playback of one camera in its live cell, with a short timeline, while the others stay live (4.5).
- PTZ presets (6.13): a menu on the live cell and in the PTZ layer, made, renamed, set to another position, made the
  default, locked and deleted there and on the tab Presets of the camera page; those stored in the camera taken over
  (never run against a real camera).
- Patrolling profiles (6.13): made of presets, changed and deleted on the tab Presets of the camera page and in the dialog
  "Edit presets…"; started and stopped from the menu of the live cell.
- Time-lapse of one camera (4.5.5): one picture every so often over up to 31 days, continuous or event-based, a daily window; made as MP4 by the service, played in its dialog and downloaded.
- Snapshot of the shown picture; export of up to 24 hours of up to 16 cameras as MP4, Matroska or still
  images (JPEG), as one ZIP with `export.txt` and SHA-256 sums.
- A reason before playback and export (5.7).
- Alarms in the Viewing mode (6.16): list, search, state filter, number of new ones on the strip at the foot of the side, toast
  of a new alarm (seen 4 s after a test alarm on a real system), dialog with history and the alarm's
  cameras (live or from the moment of the alarm), acknowledge, hold, close (reason, comment), assign to me, to
  somebody else or to nobody, change of the priority and comment for one alarm or several.
### 8.4 Built: rules and events, XVideo-Wall, XRules, data points

- Rules and events (6.17): rules (event, interval, recurring; the page as a card When → If → Then → Until; the list grouped by
  Group by; copy, delete, several deleted together, made off without ever being live; an unreadable rule removed by an administrator), alarm definitions
  (three parts, wizard, copy, delete), user-defined events (with Trigger), time profiles (with the calendar
  of a Calendar profile: appointments and series added, changed and removed; exercised against a real
  system on a throwaway profile, 2026-12-16), notification
  profiles, analytics and generic events. Exercised against a real system (2026-12) with log entries as
  actions that ran; rules with most other actions and with a plug-in stop action were made switched off, read back and
  deleted (6.17). The four settings of a Sunclock time profile were changed on a throwaway profile.
- Rules exported to a JSON file and imported from one, also of another system, with what this system lacks chosen anew, every
  imported rule switched off (6.17).
- XVideo-Wall (6.18, 4.5.9): the wall's tab in the Viewing mode of the users named by a rule. Seen working against a
  real system with a throwaway user-defined event (2026-12-16); views, a cell, nothing and "what showed before" run
  by hand.
- XRules (4.5.15, 4.5.16), for administrators: rules of events, time, logic and actions built on a canvas, watched
  live, tested and logged; the events that come in; HTTP requests that arrive start a rule, and an action sends one;
  values picked from what arrives are used in places, data points and conditions; the recording of a camera is
  started, stopped or made for some seconds; values of Modbus TCP devices are data points, read
  as long as their connector is on and written by rules where that is allowed; a device is set up once as a connector (name, host, port, switch, state, test);
  values of MQTT topics are data points too; messages of an MQTT broker start rules and are sent by them, over one connection held open for each connector;
  values of nodes of OPC UA servers are data points too, brought by a subscription over one session held for each connector, found by browsing the server and written by rules where that is allowed;
  values of SNMP devices (versions 1 and 2c) are data points too, read, walked from a start OID and written by rules where that is allowed, and SNMP traps start rules;
  a connector says whether it is connected and what went wrong last, as data points and on a page of its own; a data point that changes starts a rule; an action sends an email through a mail server set up as a connector, with live pictures of cameras.
  Built, not yet seen working against a real system; no request was sent to or from a real device, and no real
  Modbus device was read or written.
- XRules "Metadata arrives" (4.5.15, 4.5.16): a metadata device is followed live and starts a rule at a matching object
  or event, with values picked from its recorded metadata. The page was not seen; the live stream of a real camera was
  measured (6.12), the node not run against it.
- XRules "System health" (4.5.16): a rule starts when a recording server does not answer, a camera or a storage has a
  problem, recordings are kept too short or there are no new ones, and when that is over. Seen against a real system (2027-01-01):
  the node on the canvas, its dialog and what it says of cameras and a storage that have a problem; no run was seen.
- Data points (4.5.15): numbers, on/off values, texts and positions the service keeps, which rules change and compare, and which dashboards and maps
  show with their live value (4.5.10, 4.5.13). Built, not yet seen working against a real system; on dashboards and
  maps the page was seen with invented data in headless Chrome. A position (latitude, longitude; from MQTT or a rule) moves
  as a marker on a geographic map (4.5.13); not tried: an MQTT position against a real broker, a real tracker, a viewer who is
  no administrator in the page, a map with many moving items.
- Data storage (4.5.10.d, 4.5.10.f, 4.5.13.f, 4.5.16.k, 4.5.17): chosen data points keep their values over time; the Chart
  widget (data points and system statistics), looking back at a dashboard and at a map, tails of moving items, and overlays over recordings. Tried in a headless
  browser against the dev instance with a test system's data points: dashboard charts, looking back with all six looks of a
  data point, overlays in the Archive while playing, a map's tail and track with a position moved by a script, charts of statistics (this
  service, cameras together, recording servers together and of three chosen cameras through the chooser), a viewer who is
  no administrator (a basic user of one role: the shared dashboard and map with their charts, statistics and looking back;
  what is not shared or not named by a chart refused), overlays while playing at 8 and 32 times, backwards and in a live
  cell that replays, two moving items with a stop of the service between their positions, a floor plan looked back at. On a
  copy of the data with 186 numbers kept every second and six days of made-up values (212 MB): fewer days and a smaller
  size with their confirmation, and the pruning that follows. **Never** tried: a time-lapse (a file of one camera, it
  shows no overlays), pruning of a file of gigabytes, a position that stands still for a month, a viewer in a role
  through a Windows group.

### 8.5 Built: assistant, masks, bookmarks, Visuals, maps, the service, Object Tools

- Installable as an app (no service worker).
- Alarm statistics (4.5), read, counted and saved against a real system (2026-12-17).
- Smart bar (Ctrl+K, key a Client Setting) in both modes.
- The AI assistant in the smart bar (5.10): questions about the system, showing and opening things, with a model behind
  Claude's API or an address that speaks the OpenAI chat API. Where "Propose changes" is on, it proposes renaming,
  descriptions, switching on and off of devices, and codec, frame rate and resolution of camera streams, made after a
  press on the card. Other changes are not proposed.
- Privacy masks painted over the pictures of a camera, in Live, the Archive, the alarm dialog and the tiles; the liftable ones
  lifted for 30 minutes by who has the right, or with the approval of another user who has it (4.5, 6.12).
- Bookmarks on the Archive timeline (4.5, 6.13): seen, added, changed and deleted against a real system (2026-12-17),
  as an administrator. Links to bookmarks: opened against a real system (2026-12-28); the refusal without the right is tested with a stand-in only.
- Evidence locks on the Archive timeline (4.5, 6.13): seen, set and lifted against a real system (2026-12-17), as an administrator.
- Recordings retrieved from a camera's own storage for a span, from the Archive (4.5, 6.8).
- Recording started and stopped by hand from a live camera, with the user's own login (4.5.5; tested with a stand-in only).
- Dashboards (4.5): OpenXClient's own under Visuals, seen by the roles chosen, in a tab or named by a cell of an XProtect
  view. A cell of a view that names one was made, read back and deleted against a real system (2026-12-17, as a whole
  dashboard then); no button was pressed there.
- Data point overlays (4.5.17): the value of a data point over live and recorded pictures, under Visuals. Looked at with invented cameras and
  values (sizes of a cell from 190×230, zoom, PTZ, replay and the object watch, dark and light) and with invented values over
  real video; not tried: a value of a real device, a user of a role in the page, a phone.
- Forums (4.5.18): threads, to-dos, pictures, links and mentions for the roles of a forum, under Visuals. Routes, rights,
  links, notes and the socket's filter are tested with a stand-in, the editor's reader by `tools\editor-check.mjs`.
  Seen in the page against a real system as one administrator in two sessions; a second user and a viewing-only session
  only with the stand-in.
- Alarm views (4.5.14): walls of the open alarms with a camera under Visuals, seen by the roles chosen, in a tab of the
  Viewing mode; accept and give back measured on a test alarm (6.16, 2026-12-23). Seen in the page as an administrator with
  six test alarms; not tried: a second user (take over, somebody else's alarm), more alarms than fit, a view shared with a role.
  The bar at the top right, the zoom, PTZ and presets of a tile, live for a tile without a still and the grid that grows by itself
  (2026-12-24) were seen by the owner in the page, not by a test.
- Maps, floor plans, geographic maps and the service (areas came last, in phase 4 below; the public sheet says "partly"): the table `maps` (floor plans and geographic maps, these flat or as a globe in the Viewing mode, with cameras, view cones and links, shared with Milestone roles), the tile-server entries with a sealed key, and the one tile route and the one style-asset route, which fetch each request from the provider and keep and fetch ahead nothing (5.9). Tried with a stand-in server on this computer and not against a real provider: a provider's own answers (its content types, its way to say a key is wrong) are [U]. Phase 2: the tree under Visuals (Maps with Tile Servers), the editor (picture, cameras dragged from the device tree, cone, links with a start place), the Tile Servers page, and floor plans in a Viewing tab (state colours, hover card, live panel, links with a Back trail). The hover card shows a short live picture, as there is no still route. Seen only against a stand-in service, not against Milestone. Phase 3: geographic maps with MapLibre (vendored), the basemap of the active tile-server entry (raster or vector; the user chooses the base map among those offered), clusters, view cones in metres, links, the search box (cameras, links, maps, places through the geocoder address), presets in the Tile Servers page. Seen in headless Edge (software WebGL) against a stand-in that served generated tiles, dark and light; **not** seen against a real provider or a real Milestone; a camera's own coordinates from Milestone are not used (placed by hand). Phase 4: areas on floor plans and geographic maps (polygon, rectangle, circle with name and colour, edited with handles; a press on one in the Viewing mode lists the cameras inside and opens them as a live grid, at most 16). The shape maths was run under `node` outside the repository (no web test runner exists), the service checks by unit tests; seen in headless Edge against a stand-in page that mounts the stage (dark and light, plan and map), not through the whole product and not against a real Milestone. Not built: link markers are phase 3's, areas have no alarm, rule or status link.
- Floor plans from CAD drawings (1.1.0): a DXF file or a part of it, layers set by the administrator and
  changed by each user in their browser, a scale by measuring a length, search in the texts. Not: DWG and PDF (only if users ask), hatching.
- Port of the page under General (2.4, 2.6): changed while the service runs, the taken port, the fallback at the start and
  `--reset-port` were tried with an own instance, a stand-in for Milestone and headless Edge. **Not** tried: the installed
  service, the firewall rule, the shortcuts and an upgrade from 0.6.0.
- Terms of use before the first setup, or once for an administrator (5.1); notice of a newer release with its changelog and the
  link to the installer, daily check under General (5.4). Seen against a stand-in and the real first-setup page;
  **not** tried: a newer release on GitHub as it will be, as there is none yet.
- First-start tour of five pages, once per installation (4.5).
- UI consistency pass (2026-12): section headers, wording, sentence case.
- Backup and restore (5.15): by hand and daily, encrypted, full restore at the next start. Tried on 2026-12-30 with two data folders by hand
  against a real Milestone, through the page too. Not tried: the restart of the installed service, a restore under another Windows account,
  a backup with a large map file, a backup of another Milestone system.
- Object Tools: a model an administrator uploads (YOLOX or
  DETR, ONNX) runs in the browser. Object search in the Archive over the key frames of one camera (4.5.5); Object watch on
  live cells (area alert, line counter, count in an area) with our own alerts in the alarm panel (4.5.5, 4.5.11). Seen in
  the page. **Not** tried: a watch in a hidden or minimised tab, H.265 and 4K key frames, an integrated graphics chip.

### 8.6 Not exercised

**Not exercised (built, but never run against a real system; for whoever looks into a report about one of them)**

- Video of a camera in AV1: live, playback and export (6.12, 6.13).
- SNMP connector of XRules (4.5.15, 4.5.16): seen through the page against a test agent of another make on this computer (2027-01-01: the connector made, values found, read in both versions and written, traps of both versions taken, a wrong community and an inform ignored, the device lost and back); never run against a real device (a UPS, a switch, a camera) or over a network, and no trap from another computer was received.
- Other items of a map, icons, saved positions, links back and home: the service by unit tests, the page with invented data in headless Edge (dark and light); not against a real system, so no output was switched and no event triggered from a map.
- Camera places and view cones, and places of microphones, speakers, inputs and outputs, and saved positions as Smart Map locations, shared with Milestone's Smart Map both ways (cone values, one device of each kind and one location measured on a real system, 2026-12-20), tile servers taken over from it (`viewitems/smartmap`, 6.19): the service against a stand-in, the page with invented data in a browser (that places are written from a map was seen on a real system, 2026-12-19).
- The Local tile server (an uploaded MBTiles file, raster or vector with our own dark and light style; `api\localtiles.rs`): the service by its tests, with small files made in them; the fields the styles read compared with 400 tiles of a real OpenMapTiles extract of one country (2026-12-26). Not seen in a page: the upload with its progress, a map over the file in both themes, the labels in a font of the computer [U]. The coarser tile and the hatch where the file has no tile: seen 2026-12-26 in headless Chrome with the map library, `mapmath.js` and a stand-in for the service over a vector file of one country and a raster file with holes, in both themes; not seen through `geomap.js` in the page [U].
- The Local map for Milestone's Smart Client (an address with a key, off at first; `api\smarttiles.rs`, drawn by `mapdraw.rs` for a vector file): the service by its tests; blocks of a real extract of one country drawn and looked at in both looks, zoom 0 to 16, 0.02 to 1.2 s each (2026-12-29). Works in a Smart Client with a vector file (the owner, 2026-12-29); a raster file not tried there [U].
- The wizard of a new tile server and its test (`viewitems/tileservers/test`): the service against a stand-in, the page with invented data in a browser; the test route and the map also against OpenFreeMap (2026-12-22).
- Privacy masks in the page and their lift (6.12; the header was measured with the probe, the service and page only against stand-ins).
- Recordings retrieved from a camera's own storage (6.8; tested with stand-ins only: the test system has no camera that records there).
- The status of a mobile server read by the service and its users with connections (6.10; the protocol tested with a stand-in, the answer
  without connections measured with the probe).
- Export and import of a file of rules (6.17; tested with stand-ins only).
- The Windows accounts of a domain listed in the dialog "Add Windows accounts" (the test computer is in no domain: only the list of the computer ran, and the dialog was seen with invented accounts on a stand-in page, not in the product).
- Sign-in with an account of a real Active Directory domain, through Kerberos, or with the role held through a Windows
  group only (6.1).
- The last part of an external sign-in, from the provider back to a session (6.1; tested with stand-ins).
- A recording server deleted (6.10; tested with a stand-in only, the test system has one).
- XRules "System health": no run that a real problem began or ended was seen, in any of its five choices; the two checks of recordings were never seen past their first reading; camera groups and chosen sources were not tried.
- Move hardware (value format a guess), replace hardware, update hardware (no driver at hand offers
  it), password "also on the device", HTTPS add, factory-default login path,
  light-theme measurements, the breaker's banner in the page (unit-tested, never tripped against a real
  system), hot standby (6.10), saving the position a
  PTZ camera stands at and sending it to a preset made here, starting and stopping a patrol, taking over the presets stored in the camera (the camera was offline, 6.13),
  the rule actions new device settings, remote recordings between two times, event on another site, archiving and Matrix (6.17), an
  output switched by hand (only against a stand-in, 6.8).
- Licence activation in every one of its ways: no task was ever called (6.9); the owner tries it.
- Installer and Windows service (installed and set up with a real Milestone system; these were not looked at there): the log and server
  report under the installed service, `PrepareData` as SYSTEM
  (its code is tested in temporary folders with junctions), command-line values over remembered ones, launch conditions, the same-version upgrade,
  the stop within the 30 s of Windows Installer, the take-over of the data of the earlier name under
  the installed service's own account.
- Exercised in a browser against a real system (2026-12): stream add and remove from the page, drag of
  a multi-selection onto a device group, a tick made just before Save in the role editor.

### 8.7 Planned

**Planned** (chosen by the owner, 2026-12-16; the next plan 2026-12-17)

The next plan, in this order:

1. Sound of a camera's microphone in Live and Archive: built after Milestone's documentation (6.12), heard live and recorded from
   a real microphone (2026-12-19). Its recordings on the timeline: to be seen against the real system.
   Talking through the camera's speaker from the page: built after Milestone's documentation (6.12), heard by the owner on a real
   speaker (2026-12-31); one camera at a time, 5 minutes, never tried: two people on one speaker, a rule's Play audio meanwhile.
   Sounds of XRules and the action "Play a sound" (4.5.15): an uploaded sound played by a rule on a real speaker, heard by the owner
   (2026-12-31); never tried: several speakers in one action, speakers of two recording servers, a busy speaker.
2. Storages moved and encrypted, after a question: built, tried on a storage of our own (2026-12-19, 6.10). Never truncated.

Need to check (owner, 2026-12-19; `plan` `check`): XProtect 2025 R2 and 2025 R3 (2026 stays the supported version until then), search for motion in a part of the picture (documented, 6.13).

Not planned (owner, 2026-12-31): a test e-mail of a notification profile, generic events with Search and Match, the data sources
of generic events, CPU, memory and network of the servers with their history (System Monitor).

To try against a real system (throwaway objects only, section 7; each needs the owner's word before it starts):

1. Replace hardware; the password also on the device; add over HTTPS (test devices named by the owner).
2. A Milestone that stops answering, with a relay between a dev instance and the management server.
3. A move or an encryption of a storage with very many recordings (hours), and one that breaks off.
4. The presets stored in a PTZ camera taken over (6.13), with a preset, a patrolling profile and a rule of our own there
   before: what becomes of each. The position of a PTZ camera saved as a preset, the camera sent to it, and a patrol of two such presets started and
   stopped, once it is online.
5. A view with a cell of an unknown plug-in type (6.13) opened in the Smart Client: does it stay blank, say the plug-in is
   missing, or crash? The owner looks; the view is made for it in a private group and deleted afterwards.

Not possible yet: the Management Client profile of a role ([D] Milestone's public reference of Config REST names neither the field nor the profiles; SOAP not looked into).

Not wanted for now: weekly and monthly schedules of an archive, a reserved PTZ session, feedback of the motion detection on the camera page (level bar and overlay; 6.12), the 2-step method of each user at the mobile server (6.10), making of Smart Client
profiles, buttons in the live picture for outputs and user-defined events, Milestone's other Tools > Options (`toolOptions`; of that dialog only the external identity provider), image settings of a camera, maps (perhaps later), load of the
recording servers, a list of recordings with pictures, passwords of several devices at once, tries of moving
hardware to another recording server and of hot standby.

### 8.8 Known limitations

**Known limitations** (each is explained in the section named)

- The redirect address of an external sign-in is entered in the Management Client, for each address the page is opened with (6.1).
- Archives of a storage: weekly and monthly schedules are kept but not made here; the path is fixed; never tried with
  recordings in them (6.10).
- Alarm statistics count at most the newest 20,000 alarms of a range and 366 days (6.16).
- Alarms: at most the newest 1000 of a state are listed and counted; members of a Windows group are not
  offered as the person an alarm is assigned to; no deletion, a sound only while the tab is in sight, no map; the users of a new role
  cannot change alarms for up to about half an hour; which right a change needs is not settled (6.16).
- Rules and events: the events of a plug-in that Milestone's REST does not list (on the test system
  "Certificate Watchdog") are "Unknown event"; an action with
  devices added to a rule that does not have it makes the rule anew (a new id); exceptions of one
  occurrence of a series in a time profile and the data sources
  of generic events are set in the Management Client; a change of an appointment or series removes it
  and adds it anew; generic events with the expression types Search and Match are refused by
  Milestone 2026 R2; Milestone's webhooks are not listed or changed (a rule of XRules sends an HTTP request instead); rights other than an administrator's not measured (6.17).
- Rules grouped (Group by): the actions of all plug-ins stand under one heading "Plug-ins", and an event group of a plug-in
  is named only once an event tree of a rule has been opened (until then "An event group of a plug-in") (4.5).
- Rules from a file: a rule whose event only the other system has (its user-defined, generic and analytics events, the
  events of a plug-in), or that names a preset, a patrolling profile or a video wall monitor this system lacks, is not
  imported; a rule Milestone stores without an event group is not taken back; every imported rule arrives switched off;
  200 rules and 2 MB a file (6.17).
- Cameras with a privacy mask: the unmasked picture reaches the browser, which paints the mask (as in Milestone's own clients);
  a lift lasts 30 minutes; recordings of a masked camera are not exported; a mask the service cannot read shows nothing of the
  camera (6.12).
- `admin` follows Milestone within five minutes of use, not at once (5.1).
- Everything of OpenXClient's own is for administrators only, reading included (5.4), but the dashboards shared with a user.
- A dashboard is shared by Milestone roles; a user who is in a role only through a Windows group does not see it (4.5).
- Exports: one per user at a time; video with the sound of the cameras' microphones, or still images, of at most 16 cameras and 24
  hours, files of at most 2 GiB; kept until ten minutes after its first whole download, 24 hours at most; a
  download given up at its very end (or of a small file) counts as taken; an export whose camera
  permission was withdrawn stays listed but is not downloaded; signature, password and a masked camera only in
  the XProtect format, which needs .NET Framework 4.7.2 and, for the Player, an XProtect Smart Client on the
  computer of OpenXClient; no AVI, burnt-in timestamps or cameras side by side (6.13).
- Permissions of a role on single items (6.5): built, read and saved against a real system (2026-12-19), but for access control and Matrix, where only reading or nothing was there. None for recording
  servers, alarms, rules and LPR lists, as Milestone has no such task: those only as a whole area. The number of a PTZ priority cannot be set.
- With more than eight cameras the rows of the Archive timeline have no names beside them (4.5).
- Recordings are retrieved from cameras' own storage for at most 16 cameras and 24 hours at a time, a task per camera (6.8).
- Bookmarks are searched for the cameras played only, in at most a year, 1000 read at a time ("Read older bookmarks" goes on); 200 rows are listed. Evidence locks
  are listed as a list of the cameras played (200 rows at most, searched). An evidence lock is set, changed (header, description, times, how long it is kept; its cameras stay) and lifted here; one that spans more than 31 days (made elsewhere) cannot be changed. The change has not run against a system (6.13).
- A viewer keeps their pictures as long as Milestone does not answer whether they still may (6.13).
- A reason is asked when recordings are opened; an Archive already open when a group starts asking
  plays on until its socket connects again; the recorded packets on the page of a metadata device (Configuration)
  ask for none (owner, 2026-12-21) (5.7).
- A multi-selection in the Viewing tree is its own grid; into an open view cameras are dragged one at a
  time or as a group.
- A report folder on a share is not used; reports go to the own folder then.
- The data of the earlier name is not taken from a folder that still has the default rights under
  `%ProgramData%`; when a take-over works only at a later start, the certificate the first start made
  stays (2.4).
- A data folder in which an administrator gave somebody else the right to write, or that was made a link to another
  drive, is set aside at the next installation, upgrade or repair; nothing in it is lost, but the service starts
  without it (2.4).
- Behind a reverse proxy on the computer of the service that adds no forwarding header, every visitor
  counts as the console for the sign-in limits (5.1).
- A stored connection cannot be read by another Windows account (a change of the service's account, a
  copied database): the first setup is asked again. An older build cannot read a newer database's
  connection.
- The released MSI of 0.1.0 itself was tried by `release.yml` on a clean Windows runner; with a real Milestone system
  a build of the day before was installed and set up, not every line of the install test (`RELEASING.md`) was gone through.
- The assistant: tried by the owner with Claude against the test system (2026-12-23): questions, rows and figures, and a
  rename through the card. Not tried: a local model, a user who is not an administrator, the other write tools.
- "Edit" on a single device cannot be granted (6.5).
- Video Push of the mobile server: the switch and the number of channels only (6.10).
- Work schedules do not treat daylight-saving changes specially.
- A connection moved to another management server leaves the users a work schedule has locked at the old one locked
  there (owner's decision, 2026-12-16): they are enabled in the Management Client.
- A self-signed certificate made before the rename still names the old product until renewed (5.6).
- A management server out of breath gives an error page after a minute; sign-in gives up after 20 s
  (6.2, 5.1).
- The Milestone logs need 2026 R1 or newer with the API Gateway.

End of the guide.
