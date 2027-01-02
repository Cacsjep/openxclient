> Part of the guide `AGENTS.md`: section 4, conventions, and the table of 0.6 (what to use for each thing), of code, wording, errors, Activity, the page and tests. Read the register `AGENTS.md` first.

### 0.6 One version of each thing

Look here first, and extend what is there before writing a second one:

| For | Use |
| --- | --- |
| elements, icons, small drawings | `h`, `fill`, `icon`, `ic`, `svg` (`util.js`) |
| dates, numbers, sorting | `when`, `dated`, `bytes`, `bitrate`, `byName`, `byNameOf`, `clock`, `minutes` (`util.js`), `momentField`, `momentPopup` (`ui.js`), `numberError` (`sheet.js`) |
| a field for a key that goes to another server (no saved password filled in) | `unfilled` (`ui.js`) |
| a tooltip | `data-tip` (the kit's, `web\kit\elements\overlay.js`), never `title`; an icon button has the same words as `aria-label` |
| a picture made smaller in the page before it is sent | `pictureCanvas` (`util.js`) |
| messages, questions, forms, waiting | `toast` (`util.js`); `confirmDialog`, `formDialog`, `askName` (asks one name), `progressDialog`, `working`, `unsavedDialog`, `loading` (`ui.js`) |
| texts offered below a field while one types | `suggest(field, options, took)` (`ui.js`) |
| menus, tables, filters, pages of a list | `menuAt`, `tableComfort`, `sortable`, `sortChoice`, `filterMenu`, `pager`, `downloadButton` (`ui.js`), `findToggle`, `choiceChips` (`util.js`) |
| a figure, a row or a card of the Overview and the area pages | `figure`, `line`, `card`, `mark` (`status.js`) |
| a state with icon and word, chips, a fill bar, how full a storage is | `said`, `enabledWord`, `tag` / `tags`, `shareBar`, `storageBar` (`ui.js`), `stateWord` (a camera's, `live.js`), `CAM_TONE` (`state.js`) |
| the focus after a button was switched off, or a step drawn anew | `keepFocus` (`ui.js`), `filler` (`fields.js`) |
| keys of a row, its menu, an edge to drag | `rowKeys`, `isMenuKey`, `divider` (`ui.js`), `rowMenu` (`rules.js`) |
| a number held between two others; a line of the tree that is only said ("Reading…") | `clamp`, `treeNote` (`util.js`) |
| the toast of what came by itself (alarm, alert, mention): a press anywhere opens it | `alarmToast` (`util.js`) |
| a list or value read from the service and kept while signed in (last reading counts, forgotten at sign-out) | `readStore` (`state.js`) |
| a socket that only hears and opens again after a break | `listenSocket` (`api.js`) |
| a page that is cards with search and states; the roles at the foot of a card | `cardsPage`, `roleTags` (`ui.js`) |
| a file chosen and uploaded, one at a time, ended with the page | `oneUpload` with `uploadDialog` (`ui.js`) |
| the line at the end of a list that is cut | `moreLine`, `moreWords` (`util.js`) |
| a search that waits until the typing rests | `debounce` (`util.js`; `cancel` in `stop()`) |
| the wait before a socket is tried again | `spread` (`util.js`: a quarter shorter or longer by chance; live, archive, sound) |
| choosing things | `picker`, `pickDialog`, `pickEvent`, `userPicker`, `userItems` (`picker.js`), `pickLinks` (`fields.js`); `cameraTicks` (`ui.js`: the cameras of an export, a lock, a retrieval) |
| several steps, fields from definitions | `wizard`, `control` (`fields.js`), `pane` (`device.js`) |
| settings as cards, as a table to read | `section`, `card`, `cards`, `grouped` with `groupCards` / `groupTables`, `cell` (`sheet.js`) |
| values that are only read, on a card; an id to copy | `facts` of `pair`, `copyId` with `shownId` (`sheet.js`) |
| a text on the clipboard | `copyText` (`util.js`), behind a button that is there only with `navigator.clipboard` |
| requests, rights, state of a user | `get`, `post`, `put`, `del`, `download`, `socketUrl` (`api.js`), `can`, `onReset`, `sameId` (`state.js`) |
| this browser's storage | `keep`, `kept` (`util.js`) |
| errors of a route | `bad`, `conflict`, `gone`, `kept` … (4.3) |
| work beside a request, limits, repeated failures | `log::spawn`, `not_too_often`, `log::trouble` / `log::recovered` |
| work that runs as long as the service does | `log::background` (2.6): started again when it dies |
| text inside XML or a CSV cell, a moment in a sentence, a text cut to a length | `recorders::xml_escape`, `report::csv_cell`, `models::moment`, `models::cut` |
| the check of a name, the Activity entry of a write | `name_of` (`NAME_AT_MOST`), `note`, `note_refused` (`api.rs`) |
| our own things shared with Milestone roles (dashboards, maps, alarm views, overlays, forums) | `roles_of`, `shares` (may this user see it), `role_names`, `shared_with` (the roles asked), `seen_by` (`api\dashboards.rs`) |
| a changed text in an Activity entry, a write from an out-of-date `modified` | `from_to`, `unchanged_since` (what the page read), `changed_meanwhile` (the second look under `store.editing()`) (`api.rs`) |
| a file uploaded to the disk | `receive_upload` (`api\localtiles.rs`): the limit, the free room of the disk, the time, the sentences; a small picture in the body: `sent_as_bytes`, `sniff` (`api\maps.rs`) |
| a page socket with a time limit, its end at the stop | `live::Browser`, `live::Sockets` |
| a language model's words in the page | `parse`, `build`, `splitter`, `chips` (`saytext.js`): never a second reader, never markup |
| what a language model may see or ask for | `assistant::run` and its `hide` (5.10): never a handler called for it. A new route gets a row in a table of `src\assistant\tools\`, or in its `NOT_TOOLS` with why |
| a value or data point of XRules chosen | `pickPlace`, `pickPoint` (`xpoints.js`) |
| what a kind of connector is and takes | `KINDS` (`xconnectors.js`), `TABLES` (`xrows.js`), `connectorProblems` (`xcheck.js`) |
| the text of a forum post | `editor`, `drawBlocks` (`editor.js`): blocks, never HTML |
| a secret of XRules, sealed | `xhttp::Secret` |
| a secret sealed for the account of the service, and opened | `store::seal`, `store::unseal` (`FOR_ACCOUNT` before one that a backup finds by its mark) |
| whether a stored secret may stay when where it goes is changed | `xhttp::KeptFor` |
| connecting to a host an administrator wrote | `xhttp::resolve` (only what may be called), then `dial` (TCP) or `in_turn` (a protocol that connects itself): each address its share of the time |
| a connection to a recording server for what was recorded | `recorders::open_recordings` |

## 4. Conventions

### 4.1 Code

- Rules for new code and what exists already: 0.6. Dense code, little ceremony. Comments are short plain-English sentences that say **why** or record a
  measured Milestone fact ("measured on 2026 R2: …"). No banners, no change history in comments.
- Rust: functions named as verbs of what they do for the user (`change_item`, `keep_tidy`,
  `to_the_end`). Strict allow-lists for everything written to Milestone: a property not in the kind's
  table is refused, never passed through.
- JavaScript: plain ES modules, **no build step, no framework, no dependency** (two exceptions, vendored in `web\vendor\`: MapLibre GL JS, loaded only by `geomap.js`, and ONNX Runtime Web, loaded only by `objects-worker.js`). DOM through `h()`.
  Nothing in `web\kit\` is changed.
- British spelling in own prose ("licence"); Milestone's spelling where a label mirrors the Management
  Client ("License Information").

### 4.2 Sentences the user reads

- Whole plain sentences, no jargon, no codes, no exclamation marks, no "please", no "successfully".
  Say what happened and, when refused, why: "Milestone did not accept this: …", "Milestone does not
  allow you to do this: …", "Sign in first", "Only members of the Administrators role in Milestone may
  do this", "This request did not come from the page of this service".
- A missing thing is "… is gone" style through `gone(what)`.
- Buttons are verbs ("Save", "Remove", "Add hardware"). No in-app help texts (but for the two exceptions of 4.5.1), no tooltips explaining
  the obvious; documentation lives in `site\`.
- **One term per thing**: "sign in" / "sign out" (never "log in"; a *login* is the name and password of
  a device), "Delete" for what ceases to exist, "Remove" for taking something out of a list or off the
  system's books (hardware). Titles and labels in sentence case ("Work schedules").

### 4.3 Errors (backend)

| Helper | Status | Use |
| --- | --- | --- |
| `bad(…)` | 400 | the request is wrong (validation) |
| 401 | | no session |
| 403 | | not allowed here; also Milestone's own 403, passed on with `said` |
| `not_found`, `gone(what)` | 404 | the thing does not exist (any more); also a user group or work schedule saved with an id that was deleted meanwhile (`Saved`) |
| `conflict(…)` | 409 | state does not fit: needs a confirm (`needsConfirm`), a preview (`preview`), setup already done, login before setup |
| 429 | | too many wrong passwords (5.1); `not_too_often` (2.5); a login whose permission tasks fill the paced line (`TOO_MANY_PACED`, 6.5) |
| `kept(…)` | 500 | the own database did not take a write (`Store::try_…`); also a certificate or a report that could not be written |
| 503 | | the breaker holds (`retryIn`, 6.2) |
| `no_milestone`, `refused`, other `MsError` | 502 | Milestone unreachable or refused for another reason; the body carries the reason. At sign-in `no_milestone` answers a **fixed sentence per cause** ("The Milestone management server did not answer. The log of the service says more."); what answered goes to the log only. **Who sets the address** (first setup, General page) gets the cause through `why_not`: the name does not resolve, the connection was refused, no answer in time, the certificate is not trusted (by the words of the error and by Windows' numbers for it, `NOT_TRUSTED` in `milestone.rs`, so in any system language), or "This address sends on to <scheme://host[:port]/path>. Type that address." (from `Location`, never its query) |
| `log_failed` | 502 | Milestone log route failed, always with `reason` (deliberately not 403) |

Saves that write several things (permissions of many devices) answer 200 with an `errors` list when
some failed; the page must show them.

### 4.4 Audit entries (Activity)

#### 4.4.1 What every entry holds

- Every write gets one entry (but the mark of the first-start tour, 4.5): who, what, on which object,
  as a sentence fragment ("Camera renamed", "Certificate replaced", "Request stopped unexpectedly").
  One entry per outcome, also when Milestone or
  the service refused (`ok=false`).
- **Every refused write ends with why, in brackets**: "Gate (The camera no longer exists)", "Yard (camera group)
  (Milestone did not accept this: …)": the sentence the page shows, scrubbed, at most 600 characters, what was
  sent as a secret taken out (5.5). Written with `note` / `note_refused` (`api.rs`); `audit(…, false)` only where
  the sentence goes on after the reason or the outcome is the content (a scan, a certificate). `without_why` takes it off again (the server report learns names without it). When
  several things were to be saved the first reasons are listed ("2 not saved: Gate: …; Yard: …").
- Property changes: `name: "old" -> "new"` (ASCII arrow, JSON values, cut to 200 characters).
  Permissions and renames use `→`. **Secrets never appear**: a changed password reads `(changed)`.
- Every entry is also a line of the part `audit` in the log, with the request id.
- A save of device permissions with nothing to send writes no entry.
- **A moment inside a sentence** (span of an export or of "Archive viewed", a snapshot, the range of a
  read of Milestone's logs) is written with `models::moment`: ISO with the offset of the service's
  clock. The page shows it through `dated()`; the log and the server report keep it as written.
- **A reason** (5.7) ends the detail: `; reason: "<text>"`.

#### 4.4.2 Entries: licence, OpenXClient itself, users and roles, devices, identity provider, sites, storages

| Area | Entry names and details |
| --- | --- |
| Licence | "Licence activated online" (`automatic activation: on`), "Automatic licence activation stopped", "Licence request file made", "Activated licence file taken" / "Licence file changed" (`N bytes`); never the login of My Milestone. |
| Own | "Statistics downloaded" (`<tab>, <from> to <to>; N rows as CSV`), "Statistics settings changed" (`kept: on -> off; at most: 1024 MB -> 2048 MB`; refused, `at most: 100 MB`, for a size out of bounds and for one below what the statistics take that came without `confirm`), "Statistics deleted" (`N MB`), "Signed out", "Rights changed" (Milestone's answer about the Administrators role changed in a session), "Log settings changed", "Server report downloaded", "Activity downloaded" ("1,100 entries as CSV, search 'x'"), "Log downloaded" ("12 lines as CSV, level 'warn', user 'x'"), "Milestone log downloaded" (log, range, search and filters as "Milestone log read" says them, "; 222 entries as CSV"), "Certificate replaced", "Certificate renewed", "Port changed" (`5290 -> 5391`, refused: with the reason in brackets), "Report folder", "Request stopped unexpectedly". |
| Users and roles | "Item permissions changed" (`<role>: Commend: Relay (Gate: Manage off → on)`, the permissions as Milestone names them). "Playback limit changed" (`<role>: camera “x”: always → time profile “Day shift”, the last 4 hours`). "Role updated" (`<role>: name: "old" -> "new", sign-in with Web Client: off -> on, Smart Client profile: "A" -> "B"`: what was written, the profiles by their names; `; not all of it was saved` before the reason when a part failed). "Basic user updated" (`; new password at the next sign-in: off -> on`, by the user at the sign-in `on -> off (password changed)`; a new user with it: `…: on`) and "Basic user deleted" name the user, not its id (a deleted one leaves the user groups and the days of the work schedules); "View group deleted" for the view group of a deleted role (same request id as "Role deleted") or deleted by itself; "Warning dismissed" / "Warnings dismissed" (the users' names); "Group updated" for a user group, with `; ask for a reason: off -> on` (or `on -> off`; a new group that asks: `; ask for a reason: on`). |
| Devices | "Camera changed" and "Device changed"; the latter names the kind: `Gate (microphone): name: "old" -> "new"`, `Gate (output), settings: generalSettings 1.outputTriggerTime: 500 -> 750`. "Output activated", "Output deactivated", "Output triggered": the output's name, one per press and outcome (also when Milestone did not say whether it happened, `ok=false`). |
| Identity provider | "Identity provider created" / "changed" (`<name>; clientId: "old" -> "new", clientSecret: (changed)`) / "deleted", "Claim registered", "Registered claim removed" (`<provider>: <claim>`), "Claim added to role" (`<claim> = <value> → '<role>'`), "Claim removed from role" (`←`). "Signed in" says "Through an external identity provider". |
| Site | "Site changed" (`<name>: name: "old" -> "new"`). |
| Storages and archives | "Storage added" / "changed" / "removed" (with `; with its archives “x”, “y”`) / "made default"; "Archive added" ("<storage> / <name> at <path>, up to <size>, keeps <time>, every day at 01:00, 5 pictures a second"; `ok=false` also when the archive exists and its schedule was not set), "Archive changed" (`<storage> / <name>: maxSize: 2048 -> 1024, schedule: every day at 01:00 -> every 4 hours from 00:00 to 23:59`), "Archive deleted".. "Storage moved" / "Archive moved" (`<server>: <storage>: <old path> -> <new path>`), "Storage encrypted" (`…: Light`), "Storage encryption changed" / "password changed" / "removed": when the task has ended and was read back, never with a password |

#### 4.4.3 Entries: XRules, connectors, sounds, data points, AI Assistant

| Area | Entry names and details |
| --- | --- |
| XRules (the page) | "XRule created", "XRule changed" (`<name before>: name: "old" -> "new"; off -> on; nodes or wires changed`, the parts that apply), "XRule switched on" / "XRule switched off" (a change of nothing but the switch), "XRule deleted", "XRule tested" (`<name>: with its actions` / `without its actions`), "XRule action run" (`<name>`), "XRule button pressed" (`<name>`), "XRules run log cleared" (`412 rows`): each also refused (`ok=false`); a save that changes nothing writes none. A deletion of a data point a rule uses is "Data point deleted", refused. Milestone's own rules are "Rule …". |
| XRules (`xengine.rs`) | What a rule changed at Milestone, under who = `XRules: <rule>`, the failure too (with Milestone's reason): "User-defined event triggered" (the event), "Output activated" / "Output deactivated" (the output), "Bookmark added" (`<camera>: “<header>”, <begin> to <end>`), "Recording started" (`<camera>`, or `<camera>, for 30 s`; none when somebody recorded by hand already) / "Recording stopped" (`<camera>`, or `<camera>, its time was over`). Not every one of these is entered (a rule may act at every event): as for a device write below, per node, with the same count and the same words. A request a rule sends, and one that arrives, write none. A write to a Modbus device is "Modbus written" (`<connector> (<host>:502) unit 1, holding register 7: 21.5`, a picked value as its place `{value}`), the failure too, but not every write (a rule may write at every change): per node an entry is written when the outcome differs from the node's last entry (the first after a start or a save, a failure after a success, a success after a failure, another sentence), else the writes are counted until that entry is an hour old; the next entry ends "; 412 writes like the one before were not entered since <moment>" (before the reason of a failure). "Run now" and a test with actions are always entered and not counted. The count is kept in memory with the rule. A change of an MQTT data point is "MQTT written" (`<connector> (<host>:1883) site/lamp/set: on`; a text with its places unfilled), a change of an OPC UA data point "OPC UA written" (`<connector> (<address>) ns=2;s=Level: 21.5`), by the same rule. What is refused before it is sent is in the run log only, but for a write refused because the connector is not connected, which is a failed write; readings write none. What a rule shows on XVideo-Wall or writes to a data point writes no entry: the run log has it. Once, at the start: "XVideo-Wall entries moved to XRules" (the rules' names, without a user). |
| Connectors (4.5.15) | "Connector created" (`<name>: <host>:502`), "Connector changed" (`<name before>: name: "old" -> "new"; host: "a" -> "b"; port: 502 -> 503`; of a broker also encryption, untrusted certificate, user, status topic and "password changed", never the password), "Connector switched on" / "Connector switched off" (a change of nothing but the switch), "Connector deleted"; refused ones too. A test writes none. Of an SNMP connector: host, port, version, "community changed" (never the community) and trap port; a value of it in "Data point created" as `OID <oid>`, what a rule wrote to it as "SNMP written" (`<connector> (<host>:161) <oid>: 21.5`), counted as "Modbus written" is. |
| Sounds of XRules (`api\xsounds.rs`) | "Sound added", "Sound renamed" (`name: "old" -> "new"`), "Sound deleted" (the name); refused ones too. Hearing one in the page writes none. |
| Data points | "Data point created" (`<name>: value 0 cars`; a switch `<name>: off`, a text `<name>: text "…"`; a position `<name>: position 48.2082, 16.3738` or `<name>: no position yet`), "Data point changed" (`<name before>: name: "old" -> "new"; unit: "" -> "cars"; value: 0 -> 7`), "Data point value set" (only the value: `<name>: value: 0 -> 7`, `<name>: state: off -> on`, `<name>: text: "a" -> "b"`, `<name>: position: 48.2082, 16.3738 -> 48.21, 16.37`, before the first value `none -> …`), "Data point deleted" (`<name>`, with `; shown on Dashboard “X”, Map “Y”` where dashboards or maps show it). One of a connector with the name it is shown by: created `<connector> / <name>: unit 1, holding 5`, changed also `address: 5 -> 6`, `Modbus unit: 1 -> 2`; a position of a broker `topic <topic>, paths <lat>, <lon>`. A value a rule writes writes no entry. |
| Data storage (`api\datastore.rs`) | "Data storage changed": `added: <point> (every minute), <point> (on change)`; `<point>: keep: every minute -> on change`; `at most: 2048 MB -> 4096 MB; kept: 365 days -> 30 days`; `<point>: no longer stored, history deleted` or `… kept`; refused ones too. A save that changes nothing writes none, nor does the service taking out the row of a deleted data point. |
| AI Assistant | "Assistant added" (`<name>: <host>, "<model>", apiKey: (changed), untrusted certificate allowed`, the last two as they apply), "Assistant changed" (`<name before>: name: "old" -> "new"; address: "host" -> "host"` or `address changed`; `model`; `untrusted certificate: allowed / not allowed`; `apiKey: (changed)` or `(removed)`; `on -> off` or `off -> on`; last `used by: nobody -> Administrators, groups “A”, “B”, users “x”`, by names; "Assistant added" ends with `used by: …` and `on` as they apply), "Assistant removed" (`<name>: <host>`), "Assistant settings changed" (`answer and open things: off -> on; propose changes: …`). Of an address only the host. A save that changes nothing and a test write none; a turn writes none of its own (what a tool's route writes, it writes: a read of Milestone's logs, the question to the recording servers). A card of the assistant that is pressed writes the entries of the routes it sends to, each marked `via` "assistant" (a tag "Assistant" in the list, the column "Through" of the CSV), never words in the text; a failed item always has its entry: one that no route wrote gets a failed "Camera changed" / "Device changed" |

#### 4.4.4 Entries: Viewing and Object Tools

| Area | Entry names and details |
| --- | --- |
| Viewing | "Recording started" / "Recording stopped" (the record button of a live camera: the camera, one entry for every press; refused and failed ones with why), "Talk through speaker" ("<camera>: <speaker>", every talk the recording server took; with its reason and failed when it refused), "Live sound started", "Recorded sound opened" (the camera; once per ten minutes per user and camera), "Live view started" / "Live view ended" (once per ten minutes per user and camera), "Archive opened" (one entry with all cameras of the socket and the reason; again only when cameras or reason differ, or ten minutes passed), "Metadata searched" (cameras and span), "Archive viewed" (camera and span, when the session ends), "Snapshot taken", "Privacy mask lift approved" (`<camera>; approved by <approver>`, under who asked; refused: `<camera> (why)`, `ok=false`, without the name typed), "Privacy mask lifted" (`<camera>, live, for 30 minutes` or `, archive, …`, and `; approved by <approver>` for a lift another user approved; one per lift pressed for, a lift a new connection of the same view carries on within ten minutes is a log line only; refused: `ok=false` with why, once a minute per user and camera (each refusal is a log line); the mask coming back is a log line "privacy mask back" with `why`), "XProtect view created" / "XProtect view saved" / "XProtect view deleted" (`<group> / <name>`; a save says the cells, cameras and dashboards put in and what was kept, and `; made anew` when it was; a rename `name: "old" -> "new"`; when the old view could not be deleted `made anew as "<name> (saving …)", but the old view could not be deleted, both are there`, `ok=false`; when the new one could not be given its name back `made anew and the old view deleted, but the new one is still called "<name> (saving …)"`, `ok=false`; a refusal once the group or view is read (directly in a top group, a name twice in the group, changed by somebody else meanwhile) is an entry with `ok=false` and the sentence in brackets; when Milestone made a view without saying its id, the view of that name in the group is taken, and when there is none the entry says it was made but not found), "XProtect view moved" (`<folder> / <name> -> <folder>`; when the old one could not be deleted `; made there, but the old view could not be deleted, both are there`, `ok=false`; a name the folder has, the folder it is in, a group at the top: `ok=false` with the sentence, nothing sent; a save that made the view anew and a move end with `; XRules rule “<name>” follows it` (`rules “x”, “y” follow it`) when entries showed it), "View group created" (`<folder> / <name>`), "View group renamed" (`<folder> / <name>: name: "old" -> "new"`), "View group deleted" (`<folder> / <name>`; one that is not empty is refused, `ok=false`, with what it holds; the private group is "Private"), "PTZ moved" (one per gesture burst), "PTZ preset" (sent to one), "PTZ home", "PTZ preset created" (`<camera>: <name>`), "PTZ preset changed" (`<camera>: <name>; name: "old" -> "new"`, also `description`, `pan`, `tilt`, `zoom`, `locked`; nothing changed, no entry), "PTZ preset made the default", "PTZ preset deleted" (`; named by “<rule>”`), "PTZ presets taken over from the camera" (`<camera>: <n> taken over, <n> replaced; named by “<rule>”`; refused or failed before the replacing only `<camera>`, `ok=false`), "Patrolling profile created" (`<camera>: <name>; presets: “x” for 5 s, then speed 1, 3 s, …; at the end: …`; `; it was deleted again` when it could not be made whole), "Patrolling profile changed" (the parts that differ, `presets: … -> …`; nothing changed, no entry), "Patrolling profile deleted" (`; named by “<rule>”`), "PTZ patrolling started" / "PTZ patrolling stopped" (`<camera>: <name>`). "Bookmark added" (`<camera>: “<header>”, <from> to <to>`), "Bookmark changed" (`<camera>: “<header>”; header: "a" -> "b", description: …, time: <from> to <to> -> <from> to <to>`; nothing changed, nothing sent and no entry), "Bookmark deleted". "Evidence lock set" (`<cameras>: “<header>”, <from> to <to>; kept until it is lifted` or `; kept until <moment>`), "Evidence lock changed" (`<cameras>: “<header>”; header: "a" -> "b", description: …, time: <from> to <to> -> <from> to <to>, retention: "kept until it is lifted" -> "kept until <moment>"`, only what differs; nothing changed, nothing sent and no entry), "Evidence lock lifted" (`<cameras>: “<header>”, <from> to <to>`). "Task stopped" (`<name of the task> (<what it is about>)` or `(task <n>)`; `; it had not ended yet` after 8 s), "Recordings retrieved from the camera" (`<camera>: <from> to <to>`), written when the task ended (or at once when Milestone answered without one), `ok=false` with why when it was refused (no right, edge storage off, disabled), not known or failed; a task still running after 30 minutes is told later as "Task ended". |
| Object Tools | "Objects searched" (`<camera>, <from> to <to>`, with `; reason: "…"`, written when a connection begins, one by each with its own times, so one search is up to 2 entries, and one more refused when the second connection is one too many; refused: `ok=false` with why; a search refused for too many starts a minute or a missing reason writes none), "Object Tools changed" (`on: off -> on, model: yolox, 416 px, 80 kinds`; refused `switch on (why)` or `model (why)`), "Object model uploaded" (`<name>, <size>`, with `; on: on -> off`; refused: `<name> (why)`), "Object model removed" (`<name>`, the same). |

#### 4.4.5 Entries: backup, export, overlays, maps, forums

| Area | Entry names and details |
| --- | --- |
| Backup | "Backup made" (only when it failed, was refused or a secret could not be read), "Backup downloaded" (name and size), "Automatic backup failed" (once a day), "Automatic backup" (a secret could not be read), "Backup settings changed" (`on`, `time`, `folder`, `password set`), "Backup deleted", "Restore begun" (refused uploads and checks too), "Backup restored" (written by the next start, ok or not, by who began it). Never a password. |
| Export | One entry per outcome. "Export created" ("<cameras>: <format>, recordings from <span>, <size>"; format "MP4", "Matroska", both with " with sound" behind when a file has some, "still images (JPEG), one every 10 s", or "XProtect format" with ", signed", ", with a password", ", re-export prevented", ", with the Smart Client Player" as they apply (no SHA-256 list, as for still images); the folder of that Player: "Settings", "Smart Client folder: the usual place -> <folder>"; of a time-lapse with what behind, "MP4, time-lapse: a picture every 10 minutes, 10 pictures a second, only between 08:00 and 17:00" or "…, time-lapse: up to 10 pictures of each event, one every 5 seconds, …", also in "Export failed"; `<cameras>` those exported, the others after the size as "; not exported: <camera> (<why>), …"; then "; note: <what is wrong with files that are done>" (`Status::flaws`: it stopped before the end of the span, not everything was exported, a signature fault in the recordings; only sentences of ours that say so: missing sound, which may quote a recording server, and a mask burnt in are said in the export's row and in `export.txt` only); then of video "; SHA-256: <sum>, …", one per file in the order of `export.txt`, without the names of the files: the server report does not know a camera's name in the form a file gets; then the reason), "Export failed" (the same with the reason, also of each camera that could not be read), "Export cancelled", "Export deleted" (by its owner, without a download), "Export downloaded" (written when the download ends, with its request id; `<name>` is the export's name): "<name>: <size>; the export is deleted 10 minutes after its first download" (one entry for every download that took all of it), "<name>: <size>; the export was deleted by its owner meanwhile", not ok "<name>: the download stopped after <n> of <size>; the export is kept", or "… the export was deleted by its owner meanwhile". An export that goes by itself, ten minutes after its download or after its 24 hours, is no entry. |
| Overlays | "Overlay created" (`<name>: seen by <roles>; data point “<name>”, 3 cameras, top left, always`), "Overlay changed" (`<name before>: <what>: "<old>" -> "<new>"; …`, `look: changed`), "Overlay deleted" (`<name>`). |
| Maps | Counted with the other items in the words of a map: "Map created" (`…, 2 moving items`), "Map changed" (`2 moving items -> 1 moving item`). |
| Forums | "Forum created" (`<name>: read by <roles>; written by <roles>; 2 tags; kept for good`), "Forum changed" (`<name before>: <what>: "<old>" -> "<new>"; …`), "Forum deleted" (`<name>`). "Forum thread started" and "Forum post written" / "changed" (`<forum> / <title>`), "Forum post deleted" (`…, written by <name>`), "Forum thread deleted" (`…, started by <name>`), "Forum thread changed" (title, tags), "moved" (`: moved to <forum>`), "pinned" (`, until <moment>`), "unpinned", "closed", "opened"; refused writes of these too (a refused change of a thread under the first thing asked), a thing that is not to be seen writes none. By the service: "Forum threads deleted" (`<forum>: 3 threads, kept 90 days after the last post`). Never the text of a post; ticks, pictures, "seen", follow and notes read write none. |

#### 4.4.6 Entries: alarm views, alarms, rules, alarm definitions and events

| Area | Entry names and details |
| --- | --- |
| Alarm views | "Alarm view created" (`<name>: seen by <roles>; <order>, <new alarms>, <definitions>, grid up to 4×4`), "Alarm view changed" (`<name>: <what>: "<old>" -> "<new>"; …`), "Alarm view deleted" (`<name>`). |
| Alarms | "Alarm statistics downloaded" (`<from> to <to>; 280 alarms as PDF`), "Alarm acknowledged", "Alarm put on hold", "Alarm closed" (with `: reason “…”`), "Alarm assigned" (`to <who>`, `to nobody`), "Alarm priority changed" (`: High -> Medium`; the priority it has already: nothing is sent and no entry, unless a comment goes along), "Alarm commented", "Alarm accepted" (` from <who>` when somebody else had it) and "Alarm given back" (so already and no comment: no entry; a refusal too: taken by somebody else, not theirs to give back, closed, being changed, the last with `alarm <id>` as the object; not all of it taken by Milestone: `ok=false` with what did); one per alarm and outcome, `; comment “…”` when one went along. Object "<number> <name>" as Milestone said them; an alarm that is gone gets no entry. |
| Rules | "Rule created", "Rule changed", "Rule renamed", "Rule copied" (`from → to`), "Rule deleted", "Rule made anew", "Rule unreadable at Milestone" (always `ok=false`, with an ERROR line), "Unreadable rule removed" (one entry with its outcome, after `rules?disabled` was read again), "Rules exported" (`3 rules as JSON`); an import writes the entries of the routes above, each detail ending `; imported` (with what took the place of what: `; imported, Gate → Gate west`, cut to 600 characters), and "Rules import stopped" (`ok=false`) when it ended before its last rule. Details below. |
| Alarm definitions, events | "Alarm definition created / changed / copied / deleted"; "<Kind> created / renamed / changed / deleted" for user-defined events, time profiles, notification profiles, analytics events and generic events (`name: "old" -> "new"`); "User-defined event triggered"; "Time profile changed" for its calendar, one entry per request and outcome: "<profile>: added the appointment “x”, 2026-12-17 10:00 to 2026-12-17 11:00; removed …" (a series in words: "every week on Monday and Friday, 08:00 for 01:00, from 2026-12-17, without end"; wall-clock times of the management server, no offset), with "not added" / "not removed … (why)" when `ok=false`, also for a refusal after the profile was read (not a Calendar profile, gone: the profile's id stands for its name then). A change whose old entry is gone already adds nothing (409, "This was changed meanwhile. …"). A change whose new entry was added and whose old one could not be removed answers 502 "… Both are in the calendar now; remove the one that is not wanted." with `both: true`, and the page reads the calendar again before it shows the sentence. Choices are written by their words, not ids (`events::chosen`: the option's `displayName`, an identifier such as "EventTriggered" as "Event triggered"). |

Rules and alarm definitions in detail:

- A rule made switched off is **one** entry, "Rule created" ("Rule copied", "Rule made anew") with
  `; created switched off`; its steps (made held back, switched off, its own conditions) are INFO lines
  with the request id. A step that fails is an entry of its own (`ok=false`), and the creation entry
  then says where the rule was left ("created switched on, held back by conditions that are never
  true"). A creation Milestone refused is one entry `ok=false`.
- **Every failure after a new rule stands says what exists now**, in the answer (the sentence ends
  "The rule “x” exists now: …", and `made: {id, name, now}` lets the page open it instead of making it
  again) and in Activity: a replace whose old rule could not be deleted ("Rule deleted" `ok=false`,
  "both are there"), or whose new rule was not switched on ("Rule changed" `ok=false`, "it stays
  switched off, and the old rule is deleted").
- **An import of rules** (6.17) writes per rule what the routes write: a new one "Rule created" (`<name>; created switched off;
  imported`), one that replaces a rule that was on first "Rule changed" (`<name>: enabled: true -> false; imported`), then "Rule
  changed" with what differs (`; imported`; nothing differs, no entry), or, where Milestone does not take it in place, "Rule made
  anew" and "Rule deleted" (`; imported`). A rule the service refuses before anything is sent is one entry `ok=false`, "Rule
  created" or "Rule changed", `<name>; imported (<why>)`. Where things of the file were replaced by those of this system, `imported`
  goes on with them by name: `; imported, Gate → Gate west, Office → Office hours` (the file's name, or "Unknown camera"), cut to 600 characters.
- "Rule unreadable at Milestone" is written only for a rule this service has just written while the
  rules could be read right before (a create reads `rules?disabled` first; change, replace, copy and
  delete read the rule). A reading that fails before a write, or the opening of a rule, blames no rule.
- A look-ahead Milestone takes as a whole item is deleted at once: one ERROR line and "Rule deleted" /
  "Alarm definition deleted" with ": Milestone made it of a look-ahead". The delete goes out with the
  login that sent the look-ahead: for the shared event groups and events of the list of alarm
  definitions (6.17) that is the service account (`as=service` in its log line), and the entry is
  still written under the user whose request caused it.
- "Alarm definition created / copied" is **one** entry with the switches set after the POST
  (`; enabled: true -> false`); when that PATCH fails the definition is deleted again (`ok=false`, "it
  was deleted again"), and when that fails too the entry and the answer (`made`) say it exists,
  switched on, with its id.

### 4.5 Frontend patterns

#### 4.5.1 General

##### 4.5.1.a Tabs, editing in place, dialogs, busy state, no Refresh or help, Back and reload

- **Tabs first**: a page with several aspects uses `ak-seg` tabs on the page, not extra tree nodes.
- **Edit in place**: fields are editable where shown; a change marks the page dirty and shows the save
  bar (`.cam-save`). Leaving a dirty page asks (`unsavedDialog`: save, discard, stay); the open page asked for again (`nav.go`) is not drawn anew while dirty.
- **What was typed into a dialog is not lost by accident** (`typedIn` of `ui.js`: an `input` or `change` inside it; what it
  started with and a step only looked at is none): a form dialog then no longer closes by a press beside it, and a wizard
  (`wizard`) asks before Cancel or Escape closes it ("Close without finishing?", "What you entered here is lost.", Cancel has
  the focus). A choice made in a dialog of its own (a picker) raises neither event and does not count.
- **Busy until it is really done**: a dialog stays busy until Milestone has finished the task **and**
  the tree or page shows the result (`confirmDialog({run})`, `formDialog`, `progressDialog`, `working`
  after 350 ms, `treeShows` polls up to 12 × 1.5 s).
- **No Refresh buttons** (F5 on the tree reloads a node; pages reload themselves; the one exception is "Sync views" of the smart bar, 4.5.8), **no in-app help** (the two
  exceptions are the first-start tour, below, and the help of an XRules node, on demand (4.5.16); section 9), **no "Advanced" section**: rows that are not useful are hidden by a list (`LEFT.hardware`,
  `LEFT.camera`, `HIDDEN` in `sheet.js`).
- Configuration has no router, but the open page is kept in `sessionStorage` and reopened after a
  reload, and Back and Forward of the browser go through the pages opened (2.3). A page with unsaved changes asks first;
  Stay keeps it, and its entry comes back.

##### 4.5.1.b Cards, setting rows, colours and text sizes

- **A form is cards in two columns** (owner's choice of before and after pictures, 2026-12-26; `columns` and `card` of `sheet.js`, `.form-cols`):
  the External identity provider (General and Redirect addresses left, Claims right), a rule (General over its drawing), a time profile,
  a notification profile (General left, Pictures from "Include images" on right), a user-defined, analytics and generic event (General left,
  "Named by" right), an alarm definition (Trigger left, When and Handling right) and the tab General of a role (General and Client left,
  Sign in right). A card is half the page, its title in its head, thin lines between its rows, a large text field at
  most two thirds of the card; what is as wide as the page (the drawing of a rule, the appointments) stays below. No form row is as
  wide as the page. The lists Tile Servers and AI Assistant keep their width (owner, 2026-12-26).
- **One row of a setting on every page** (owner's choice of drafts, 2026-12-26; `.set-rows > .row` in `app.css`): 38 px high, with a switch
  or with a field; a field is 28 px high (`--ctl-s`) and has its border; a text field is up to 330 px wide (at most 62 % of its card), a
  choice 190 px, a number 140 px. A sentence row (`.stc`), a large text field (`rows`), a field with a button beside it and the rows of a
  list keep their own size. A new page takes these rows (`card`, `section` of `sheet.js`) and sets no height or width of its own.
- **Settings are cards side by side** (owner's choice): camera (all tabs but Streams), hardware, the other devices, recording,
  failover and mobile server, Connection. The switch a card is about stands in its head; what counts only while a switch is on
  is hidden while it is off. **What is only read stands in two columns, the name small above the value** (owner's choice of
  drafts, 2026-12-25; `facts` of `pair` in `sheet.js`): under the picture of a hardware and a camera, on the Info tab of the other devices, a recording server, a failover server
  and a failover group, in the first card of a mobile server and in the card Management server of the Licences page, under a line
  where rows of settings stand above; a value that leads to a page is a link with an arrow. **An id is not shown: "Copy Id" in
  the head of the card General copies it** (`copyId`; a page without a clipboard shows it among the facts, `shownId`). The group a
  failover server is in is a link among the facts of its card General. **A failover server is one page without tabs** (owner's choice
  of a draft, 2026-12-25): the cards General, Failover and Network; Network has "Enable public access" as its first line (a row marked
  `set-line` does not go into the head of its card), the public address and port under it while it is on, then "Multicast source IP address". The Info
  tab of a hardware has the cards General and Network: the web page of the device opens from the button at the end of the address,
  the password is changed beside the user name, and the driver is its name alone. **The first card of the tab Recording (Record on the other pages) is "Recording", of sentences** (owner's choice of drafts, 2026-12-24; `recordCard`
  in `device.js`, the same on the page of a camera, of another device and of several cameras): its switch in the head, then
  "Keep the [3] seconds before", "Stop a manual recording after [5] minutes" and, for cameras, "Record on related devices too" and, for one camera whose driver says it
  records in itself (6.8), "Fetch recordings from the camera when the connection is back",
  each with its switch in front of the words (`sentence` in `sheet.js`; owner, 2026-12-25), and all of them dimmed, still to change, while Recording itself is off (`rec-off`). The value of a sentence is dimmed and cannot be changed
  while its switch is off; it is not hidden. The storage is the last line of that card (owner's choice of a draft, 2026-12-24; `storageLine`):
  the word, how long the storage keeps and how large it gets ("3 days · up to 20.0 GB"; its path and what the device uses there as the tip), then
  its name, for a camera the choice. There is no card Storage, and the tab shows neither the edge storage nor the failover setting. Other cards keep their rows; a sentence row is for a switch with one value. **Camera › Streams is a table** (owner's choice): a column per stream in use, the rest of the
  settings as small tables; a value is pressed to become a field (Enter, a choice or leaving it closes it, Escape puts it
  back). Of several streams only what differs is shown until asked for all. No other tab says what a stream is used
  for: that stands on it, streams are added and removed like any change, with Save.
- **Cards stand off the page by one small step, the same in both themes** (owner's decision): `--group` and `--strip`
  are #0e0e0e on dark and #fafafb on light (hover #151517 / #efeff3), set at the top of `app.css` over the kit's.
- Compact density: 13 px fields (`density="compact"`). **Dark is the default, light must work too**
  (`data-theme="light"`); use kit tokens, never fixed colours.
- **No text is larger than 13 px; only headings (h1, h2: page, notch and dialog titles) are**, and the big
  figures of the Overview (`.ov-num b`) (owner's rule). The kit's larger sizes (body 15 px; small pills,
  pockets, `ak-seg`, toasts, banners, spinner, tables 14 px) are brought to 13 px at the top of `app.css`;
  a new rule never sets a text above 13 px.
- **Section headers (`.cap`) have the primary colour** on every page and in every dialog (one rule in
  `app.css`, which also covers `.ov-card h3`); a `.cap` inside a `label` stays
  grey.

##### 4.5.1.c Rail and tree, search, selection, rights, connection state

- **A search ends when something is opened** (owner's decision, 2026-12-17): a plain press on a row, another page, area or mode empties the
  search of the tree (both modes; `endSearch`) and shows the whole tree with the way to what was opened. Ctrl and Shift choose among the
  hits and keep it. A search on a page is gone with its page; nothing filters while its field is empty.
- Selection looks and behaves like Windows 11 lists (rule in `app.css` near the tree selection block).
  Tree: a plain press chooses and opens a row; Ctrl adds (the row opened by the plain press counts as
  chosen), Shift takes the range, Esc clears. Dragging one of several chosen rows takes all of its kind.
- **The Configuration side is a rail and a tree**: the rail holds the areas (icon over a 10 px word); the chosen
  one has a quiet grey fill without a bar (owner's decision), the rail is 52 px wide, hover is subtle; what is wrong inside an area is a
  state icon on its button and at the end of a folded row (red down, orange warning, the tip names what). Keys: Tab
  reaches the rail, ↑ ↓ Home End move in it, Enter or Space chooses, → goes into the tree, ← on a top row of the
  tree goes back; Alt+1… choose an area while the Configuration shows. **A rail button opens the page of its area**
  (owner's decision, 2026-12-18; below) with the area's tree beside it, whose top row is the area's name and opens the
  same page; System has a page for administrators only, for others its button shows its tree under its name as a
  heading. **Beside the Overview there is no tree**: the side is the rail alone, with a search button at its foot that
  unfolds the tree with its search field (Ctrl+F too); a connection that is lost or not answering unfolds it to say so.
  The tree shows the chosen area only; a search shows every area.
- A user who is not an administrator does not see what they may not use; the server enforces it
  regardless. **`S.admin`** governs OpenXClient's own things (the OpenXClient tree section, Activity,
  reports, user groups, work schedules, log, connection, certificate) and users and roles (only
  Administrators may change them in Milestone). 
  **`can('cameras' | 'microphones' | 'speakers' | 'metadata' | 'inputs' | 'outputs' | 'hardware' | 'recorders' | 'management' | 'addHardware')`** governs Milestone's things a sub-administrator may be allowed:
  hidden only when the service knows Milestone would refuse (`S.may.<what> === false`), otherwise shown
  and Milestone's refusal is said. **"Add hardware" goes by `addHardware`, not `recorders`** (6.5).
- `admin` and `may` can change while signed in: the page asks `/api/session` once a minute and after a
  403 "Only members of the Administrators role…", and rebuilds the shell when they changed. **Not
  under somebody's hands**: while there are unsaved changes or a dialog is open the rebuild waits, a
  quiet badge says "Your rights changed; the page updates when you are done", `/api/session` is not
  asked, and the badge takes no pointer presses.
- **The side says nothing about the connection while Milestone answers** (owner's decision): the tree search stands at
  its foot, under the tree. Only a connection that is lost or not answering shows a line above the search.
- While Milestone is not answering (breaker, 6.2) the page shows the badge "Not answering" and
  "Milestone is not answering, trying again in N s", and does not repeat requests by itself.

##### 4.5.1.d Lists and tables, states and chips, menus, pickers, toasts

- A list page follows new data with `update()` and keeps what is typed into its search. A list that
  polls rebuilds only the rows that changed, so a button under the pointer stays. An icon in a button
  takes no pointer events (`button svg { pointer-events: none }`) and is rewritten only when it
  changes: a press whose target is replaced before the release gets no `click`.
- **A list as a table sorts by a press on a column head** (owner's wish, 2026-12-17): `ak-table` by its columns' `sort`, a plain
  table by `sortable(table, key)` of `ui.js` (a page that shows only a part of its rows chooses them by `sortChoice` first; a cell's `data-value` before its text, natural order, empty last; rows of a tree among
  their siblings; the choice kept in `oxc.sort.<key>`). Not sorted: tables whose rows are settings or permissions to tick (sheets,
  streams, the role editor, the Roles matrix) and the five logs, which the service orders and pages.
- **One look each** (owner's decision) for a state with its icon and word (`said`), a chip that names a thing (`tag`, no button; a
  chip to press is `choiceChips`) and a fill bar (`shareBar`, 6 px). How full a storage is stays grey while nothing is wrong; orange
  and red always have the warning icon and words or the figure beside them. What evidence locks keep comes first
  in blue (owner's choice, 2026-12-30; orange on these bars means nearly full), with its size in the words or the tip (`storageBar`
  of `ui.js`, for every bar of a storage); the rest of what is used keeps its colour.
- **Menus** (`menuAt`, owner's choice "Fluent"): **no title line** (the user knows what was pressed; the
  title only names the menu for a screen reader), 13 px entries 30 px high, an icon column of 20 px only
  when an entry has an icon, the marked entry with an accent bar (red for a danger entry), the key that does
  the same in grey on the right only where that key does exactly that entry (`keyed` in `tree.js`), lines
  between groups and before what deletes, disabled entries passed over by the keys, an arrow for a submenu. An entry may carry `hint`, a second, quieter line that says what it is (the measures of Statistics). Over an
  open dialog the menu lies in that dialog, and Escape closes the menu only: so with every panel of the kit's `openPopup` (selects, menus,
  calendars, suggestions), by one listener in `ui.js`; a tooltip goes away and the key goes on (`dropTip`).
- A camera table follows its rows: all online (the filter Online) shows no State and no Why; none online (Problems) only camera, state, Why (and the server over all of them); a mix has Why only while a row has a reason.
- Device groups are a table that folds open (name, kind on the page of all kinds, devices of the group and
  below, groups below, state bar with words); a press opens the group, the menu, drop and Delete are the tree's.
- The Cameras page is a table that folds open, recording server › hardware › camera (address, state bar with words;
  hardware folded, recording servers open; the row of a hardware says in words and colour only what is wrong, a tick where all its cameras in use are online, and nothing about disabled channels: `stateOfHardware`, owner, 2026-12-25); live pictures are on the page of a recording server. The recording
  servers are strips and the failover servers lanes per group in their order (up and down after a question); which
  recording servers a group stands in for is not shown.
- **One picker** (`picker.js`): everything chosen from a list (users, devices, groups, links of rules and
  alarm definitions, events, actions, drivers, owners) is the same component. Rows and search are 13 px
  with a tick of 16 px; a picker dialog is 768 px wide (a fifth more than a form) with a list of 312 px,
  taller when the dialog holds only the picker. A list never shows more than 300 rows ("N more. Narrow
  the search to see them."). Where a folder is a set to take as a whole (the device groups in the chooser of the Statistics), it has a tick of
  its own that ticks all it holds (`tickFolders`: filled with all ticked, a dash with some; the rest of its row opens it), and a line
  parts the rows on top from the list (`divide`). Choosing all of a kind ("All cameras") is the first row of its kind
  wherever Milestone allows it; ticked, it stands for the kind: the other rows are dimmed and cannot be ticked, and what
  was ticked of them is let go. What is switched off in Milestone is hidden until "Show disabled" (offered only while
  the kind has such items; `off` of `rules/things`). What a link names (`pickLinks`) has a tab per kind, but a kind of
  group none where its kind of device may be named too: its groups stand on top of that tab under "Groups", and a
  search finds both. Folders may hold folders; a tree without an end (the nodes of an OPC UA server, "Find nodes") is searched only as far as it was opened (`searchUnread`). Data points (`pickPoint`, every place that names one): a folder per connector and `Internal` first, open where there are 20 or fewer or it holds the chosen one.
  Not on it: the report folder chooser, the Columns dialog, the export's
  camera ticks, the role editor's matrix, the scan results.
- What ends while nobody looks (an export) is said once with a toast. Toasts stand at the top right, under
  the round button and the row of tabs (owner's decision), the newest last, each with the icon of its kind (tick, bell,
  triangle, error, info).

##### 4.5.1.e Pages of cameras, hardware and devices, outputs, Add hardware

- **What is only read about a camera or a hardware stands under its picture, on every tab** (owner's choice of drafts, 2026-12-26;
  `.cam-under` in `device.js`): for a camera the card Hardware (hardware and recording server as links, model, address, "Enabled: No" only
  while the hardware is off, the storage and how long it keeps, which the tab Recording leaves to the line of its card); for a hardware
  the card Device (model, MAC address, firmware, driver, recording server, when the password and the hardware were changed).
  **A camera has the tabs General, Streams, Recording, Motion, Events, Client, Privacy and, with PTZ, Presets** (owner, 2026-12-26): General is
  one card General: the camera's own values, then what the driver has in its group General (`driverGroups` in `device.js`). Streams is
  the table of streams and the rest of the driver's settings; the group "Pan, tilt, zoom" is there only for a camera with PTZ (`hasPtz`;
  PTZ is switched on on the tab PTZ of the hardware). Recording is the card Recording, the card "Recording in the camera" (the driver's
  settings of the edge storage of the camera, which Management Client lists under General; those of the camera's own recorder, "Recorder …", and the driver's "Camera name"
  are not shown at all: `LEFT.camera` in `sheet.js`, owner, 2026-12-26). Motion is the card Motion
  detection with its switch, and only while that is on its other settings, the cards Sensitivity, Detection and Exclude regions and the
  grid over the picture. The search over all tabs names these tabs and cards and leaves out what the page does not show (`searched`). Several cameras at once keep the
  tabs Settings, Record, Motion and Client (`many.js`).
- Fields come from `?definitions` (`canSet`, `valueType` enum / bool / int / double / slider / string);
  sections sorted naturally with **General first**; lists sorted with the natural collator ("Camera 2"
  before "Camera 10").
- **Several cameras at once** (`many.js`): "Settings of N cameras…" in the menu of chosen rows, a hardware and a device group
  (not of a recording server: owner's decision, 2026-12-24), for two cameras or more. Left the cameras, right their shared sheet without what belongs to one camera (name, address, storage,
  events, exclude regions, masks, shortcut, relations). A value they do not share is the button "Different": who has what, "Use for all",
  "Another value…". Save asks once (each change with its number of cameras) and writes one camera after the other through the routes of one
  camera, only what it does not have; what a camera refused stays a change. The chosen rows stay chosen in the tree.
- The page of a recording server shows no disabled cameras, neither as tiles nor in the list (`state=enabled`): they are in the tree. A camera group shows them, that is where they are managed.
- A microphone, speaker, metadata device, input or output opens like a camera: from its row in the tree, in its group
  and on the tab Devices of its hardware (the tree then marks the hardware, whose rows are cameras only). Its page is the
  property sheet alone (but for metadata); a tab Milestone has nothing for is not there. F2, Rename…, Enabled and Add to group… as for cameras.
  **Go to hardware** is the first entry in the menu of a camera and of every other device (`toHardware`, `devadmin.js`) and opens the page of
  the hardware it is on; a camera shown under its hardware has no such entry. The hardware of a camera is the tree's, of another device it is read when pressed.
- **A hardware** shows live pictures of its enabled cameras only (owner, 2026-12-25); the disabled ones are on its tab Devices. Its menu has
  **Devices…** first (`hardwareDevices`, `devadmin.js`): a dialog 840 px wide of all its devices by kind, a press opens one, the tick "Hide disabled" starts ticked.
  **No menu has Open where a press on the row opens it** (owner, 2026-12-25); an alarm, which a press only chooses, keeps it.
- **The page of a metadata device** has what it recorded where a camera has its picture (owner's design, 2026-12-20): a thin
  line of 24 hours or 3 days with a mark at the time (a click or the arrow keys go there), the packets newest first (time,
  classes with their number, "Object" where the device names none, "Event", size) with "Load older", and the XML of the
  chosen one with Copy and Enlarge. At the newest the list follows by itself every 5 s (`poll`, ended in `stop()`; owner, 2026-12-25): not after a packet was picked or older ones
  were loaded, until Newest, and not while the list is scrolled, searched, filtered or has the focus. "Only with objects" and the search look through the loaded packets only, and the list says so.
- **Add hardware** is the wizard of `addHardware`, its first step the cards Express, Address range and Manual under
  "Search", and "RTSP source" and "ONVIF device" under "With a check first" (a card whose driver the recording server
  does not list is off and says so). These two go on in a dialog of their own (`addcheck.js`): Address, Check, Names
  and groups, Add. A check that found something wrong, or could not be run, warns and never blocks ("Go on anyway",
  "Go on without a check"); "Check again" is offered only then. The lines of a check stand alone: no
  line over them, no table of streams, no copy of the report. Nothing is written before "Add to Milestone", a new device group included. The add is sent
  once ("Try again" is a press), each later step says what came of it and the rest still runs; Close is off until the
  writes are done, and the wait for the first picture can be left. The end offers "Open the camera" and "Add
  another", or after a step that fell short "Open the hardware" and "Remove it again" (`removeHardware`). An ONVIF
  address typed with `https://` is checked and added with a secure connection (port 443 unless typed). An ONVIF add at
  the address and port of a hardware of that recording server is stopped before it is sent (6.7). A second click of a
  double-click and a held Enter do nothing, and while it writes the dialog is opened again should the browser close it.
- An output that is on has Activate…, Deactivate… and Trigger… in its menu and on its page, each after a question that names
  it, with the focus on Cancel. **Not on a map in the Viewing mode** (owner's decision, 2026-12-21): there Activate, Deactivate and Trigger of an output and Trigger of a user-defined event act at once from the marker's menu (`thingActions`, `mapthings.js`): a map is the operator's tool, and marker plus menu entry are two deliberate presses. Shown by `can('switchOutputs')`, on the page also by the right on this output (`maySwitch`).

##### 4.5.1.f User warnings, roles, user groups, work schedules, layout editor

- **A user's warning** is said on the user's row and under **Security › Warnings** (on top of Security, only while there
  is one); folded groups and roles do not repeat it (owner's decision). An administrator dismisses it (user's page, menus, "Dismiss all…" on the list after a question); it is gone for all of them until the user gets another role. Other problems (servers, cameras) are still
  marked on a folded row.
- **Roles** are one matrix with two lenses (owner's choice, draft "Lens"): Members (user groups as pies that
  unfold into their users) and Areas (the overall security of every role, filled in while the service reads it;
  a count "N to go" only while it reads). Camera groups are no lens: what is set per group would be a paced
  permission task per group and role (6.5); they stay in the role editor. **Users** are a directory with
  the letters at the side; it is never cut (owner, 2026-12-30): the cards are drawn in parts while scrolling, a letter draws up to its own. **A Windows account is added to a role as in Milestone, or to a user group** (owner, 2026-12-26):
  "Add Windows accounts…" asks "Add to" with the roles first and no choice made for the administrator, and the Members dialog
  of a role has the same button in its lower bar, which looks the names up and ticks them; nothing asks for a user group first. Accounts are chosen in the one picker (owner, 2026-12-26: one search field, no text box beside it): a tab for the computer and one for its domain, typing narrows the list, and a name with `\` or `@` that is not in it is a row "Look up this name" on top, which stays as "Typed" while it is ticked. What Windows does not know stays ticked after the press, the rest is unticked.
- Role editor, how it is drawn (owner, 2026-12-25): the tables of the tabs Devices and Items are `matrix perm`, rows 30 px, columns of 84 px beside the names with an empty last column for the rest of the width, the row under the pointer marked by CSS and the column by the class `hot` on its `col` and its head. Overall security: an area with more than 8 permissions (`FOLD_ABOVE`) shows what is set and what was changed here, and one button "N not set" for the rest; opened (`unfolded`, per area, forgotten with the tab) or while a search is typed it shows all, by name in columns of one width. The meaning of the colours and of the dashed ticks is plain text with a small sample, never something that looks like a control.
- The device permissions of a role list the devices the role may do something on first, then a line, then the others, each part by name (sorted when read, so a ticked row does not jump). Nothing of them shows before what is set on every group is read too: until then `loading` stands there with how many groups are read and how long the rest takes (owner, 2026-12-19).
- **User groups** and **work schedules** are cards (`lc-card`): an icon or the shift's dial, name and one line, then
  what holds now (faces of members or of who is on shift, states with icon and word, the next change), then chips
  of what it is tied to; a press opens it, the menu and the Delete key are those of the tree, the search icon stands
  in the page actions. **Reports** are control cards (Daily report, Folder, Camera permissions, Device inventory, Recordings; a folder that
  cannot be written says so on its card, no banner) and one list of the reports, newest first: each row says its report and below it, small, when it was
  written ("Today", "Yesterday", weekday and date, then the time), then its downloads and, on the row the pointer
  or the focus is on, a bin. Chips above the list show one kind of report only, with the number of each; **Delete
  all…** removes what is listed, one report at a time through the route of one. Both deletions ask first. No
  heading per day (owner, 2026-12-24).
- The layout editor has the steppers Columns and Rows and the board; no row of ready layouts (owner's
  decision).

#### 4.5.2 Saying things once

- **No extra lines of text.** No sentence that introduces a step or control, no line describing what
  the chosen option does beside it, no summary line of counts above a list that shows the same, no
  status sentence for what the tree or a badge already says. **Everything is said once, in the place
  it belongs**: on the control (a card, a row, a badge). A count is shown only where it is the
  information (an Overview figure) or where work is going on ("12 to go"). **No row of either tree
  carries a number.** When in doubt, leave it out.
- **The first-start tour** (`tour.js`, owner's exception to "no in-app help", 2026-12-16): five pages, shown
  **once per installation** to the first who signs in after it, whoever that is, never again for anybody;
  no smart bar command, corner entry or other way back. The service keeps it (`tourShown`, 2.4):
  `/api/session` and the sign-in answer say `tour: true` while it was never shown; the page calls
  `POST /api/tour/shown` and shows the tour only when the answer is `show: true` (the one caller that wrote
  the setting; another tab or user at the same moment gets false). It counts as seen when it is shown. No
  Activity entry, as it changes nothing anybody works with; one INFO line "first-start tour shown user=…".
  Offered after the shell is up at a sign-in or a start of the page (`shell({fresh: true})`), never at a
  rebuild for changed rights, not during first setup (no shell yet), not over an open dialog (then the next
  start), and not when the address names something beyond `#viewing` (a link to a camera, group, view,
  alarm or the archive: the next start without one). Administrators get "OpenXClient" (naming users,
  roles, devices, servers, rules and events), "Two modes, one key", "User groups and work schedules",
  "Roles at a glance", "What stays in Milestone’s clients"; everybody else (sub-administrators too)
  "OpenXClient", "Two modes, one key", "Live, archive and export", "Alarms beside the pictures" (always
  shown) and "What stays in Milestone’s clients"; who is viewing only (5.1) gets "One key" in place of "Two modes, one key". The smart bar's key is said as `client.keys`. Pictures
  are drawings of kit tokens (`currentColor`, `--accent`), no screenshots; text 13 px, only the title
  larger. **Every sentence must be true in the code**: a change that makes one false changes the tour.
- **No hint paragraphs.** A consequence belongs in the confirm or form dialog of the action
  (`.ak-ask`); how to use a page belongs in `site\`. An empty state is one heading; a section header
  and a search placeholder carry no count.
- **Switching off several at once asks first**: "Disable N…" of chosen rows (hardware, cameras, other devices; `bulkEnable`, `devadmin.js`) says how many of which kind and what it means, names the first ten and has the focus on Cancel; one row is switched off without a question, as its switch on the page is.
- **Delete has two buttons** (owner, 2026-12-30): in a row of a list or table a red bin icon button (`pill danger` with the bin alone, the size of the row's other buttons, `data-tip` "Delete", `aria-label` naming the thing); in a toolbar or at the bottom of a page a red pill with the word "Delete…" (`pill danger`, the bin before the word). Every icon-only button has a `data-tip`.
- **Every delete asks first** (also by the Delete key and for an export) and **says so in a toast that
  names kind and thing**: "Deleted role “x”", "Deleted user group “x”", "Deleted work schedule “x”",
  "Deleted view “x”", "Deleted report “x”", "Deleted the export of x". Remove dialogs name the thing and
  what is lost; no typing of names to confirm, with one exception: a recording server is
  deleted only with its name typed (`deleteRecorder`), and the service compares the name again.
- **A menu of several chosen rows offers what is valid for all of them, the delete too**: basic users
  are deleted together after one question that names them (`deleteUsers`); the Delete key takes users
  out of the group or role they are shown under, and deletes them in the list of basic users.
- Role editor: while a save of device permissions runs, a tick made is put back and Save does nothing a
  second time. A save that did not get through everything says how many changes were not saved and
  keeps them marked; nothing is said to be saved when nothing was sent.
- Role editor, **ticking a whole column** (a press on a column head of Devices or Items) first reads what is set on every shown
  device that is not read yet, one paced request each (one a second for the whole service, 6.5; `ownAll`). Up to 10 are read at
  once (a toast says how long above 3); more are asked about first ("Read what is set on 3,000 cameras?" with the time, button
  Read) and read behind `progressDialog`, which can be stopped. The reading ends when the tab or the page is left. Read to the
  end, the column is ticked; otherwise (declined, stopped, a failure) what was read stays read, nothing is ticked or marked
  changed, and Save does not wait for it.
- Role editor, **a save writes only what was changed in the page that saves**. General: the page sends the role as it is to be
  and, as `read`, the role as it had read it (`PUT roleeditor/roles/{id}`); the service (`RoleWrite::of`, `milestone.rs`) PATCHes
  only the properties that differ between the two and runs `SetClientProfile` / `SetClientTimeProfile` only for a profile that
  was changed there and is not what Milestone has; nothing differs, nothing is sent and no entry is written. Without `read`
  the role is compared with what Milestone has. Overall security: the page sends each changed area with `values` and `before`
  (as it had read it); the service reads the area at that moment, lays over it only the permissions whose value differs from
  `before` (without `before`: all that are given) and writes the area with that, one task per area. What somebody else
  changed meanwhile in another field or permission stays; the same field changed by two, the later save wins.

#### 4.5.3 Search, logs, dates

- **A search over a large list waits until the typing rests** (`debounce`, 0.2 s; an emptied field shows everything at once; what
  still waits ends in `stop()`), and draws at most 300 of what it finds with the line of the next point: the search of the tree
  (hits from the top; the row of the open page and a chosen row are there whatever their place), the Cameras page (rows; what is
  not drawn is not chosen either) and the Roles matrix (300 roles and 300 columns, the members of an unfolded group each a
  column: "N more. Filter the columns to see them."). The Cameras page is painted again only when something it shows changed
  (what it reads of the status, written out, and the tree's lists by identity), not with every answer of the status.
- **A list that is cut searches everything and says that it is cut** (owner's decision, 2026-12-21, his one exception here to
  "no extra lines"): the search and the chips look through everything the page has, then at most the list's limit is drawn
  (500 rules, events, profiles and alarm definitions; 300 in a picker) and one line ends it, `moreLine` of `util.js`: "N more.
  Narrow the search to see them." Nothing is said while the list is whole, and no count stands anywhere else. Where a narrower
  search would not bring the rest, the line says what is so instead: the alarm panel has the newest 1,000 of a state from the
  service ("Only the newest alarms are here."; the number on the strip ends with "+"; the questions of "Acknowledge all" and
  "Close all…" then name "the N alarms listed here", not all), and the tree and the Cameras page read 5,000 cameras
  ("N more. Only 5,000 cameras are read.", a note row at the end of the recording servers and a line under the table).
- **A search of a page is an icon at the end of its row** (`findToggle(field, label)`): a press shows
  the field with the focus, another press or Escape empties and hides it; a field with text stays open.
  Where the row holds nothing else the icon goes into the page actions (lists of users). Not for the
  tree search, a picker inside a dialog, "Search settings…" of a property sheet, and the five logs.
- **The level of a log line** (Log, Milestone's audit, system and rule log) is an icon in its colour (`levelMark`: error red,
  warning orange, information blue, detail grey), the word its name and tip; a level not known (another language) stays a word.
  The CSV file has the word. Its column is 64 px until dragged (`narrow` of `tableComfort`). A record with both a "Service name" and a
  `service.name` (the rule log) shows the first under its own name and the other as "Component", in the table, the
  record and the CSV file (`logLabel`, `milestone_head`).
- **The five logs** (Activity, Log, Milestone's audit, system and rule log; `pages.js`) share two helpers, and so does
  Milestone's event log (`eventLogPage`: its filters are Event and Device, its search the message; Milestone gives no total, so
  its pages say only where they are, `pager` without `total`). The four logs of Milestone take their range from
  `logRange`: the spans back from now, or "From … to …" with two `momentField`s (a half typed moment or an end
  not after the start asks nothing; the service's limit of 31 days is said by the service).
  **`filterMenu`**: one button "Filter" opens a menu of the filterable fields; a chosen field is added
  to the bar (list open or cursor in it) with a small button to remove it ("Remove the filter
  <field>"); a field in the bar is not offered again and a list has no "All". Which fields were added,
  never their values, is kept (`oxc.log.filters`, `oxc.mslog.filters.<kind>`). The Milestone logs offer
  the fields the service returned for the range; the Log offers User, Reference and Part and keeps
  search, level and Follow in view; **Activity has only its search** (filtered by words on the
  service). **`tableComfort`**: the table scrolls inside itself both ways with its head in place (class
  `comfy`), "Columns" chooses columns (time always stays), a width is dragged at the right edge of a
  head (double click: back); kept per page (`oxc.activity.*`, `oxc.log.*`, `oxc.mslog.*.<kind>`, each
  `hidden` and `widths`). In the Milestone logs every cell is one line; in Activity and Log the last
  column breaks and is at least 380 px wide. **A table under 1000 px wide** (a container query; owner's
  decision) puts each row's message (`message` of `tableComfort`: Activity's Detail, the Log's What,
  the Milestone logs' Description) on a second line across the row, under the other cells, which share
  the first line by their widths (the message's own width is not used; time keeps all of its width,
  the others at least 88 px, and the first line scrolls sideways when they do not fit, the message
  staying in sight); the message breaks in Activity and Log and stays one line in the Milestone logs.
  A wider table is as above. The XRules log (4.5.16) is a table of the same kind, without a message column.
- **All of one record** of a log (a press on a row of Milestone's logs and of the XRules log) is `recordDialog` of
  `ui.js`: each field with its value, Close, and what else can be done with it.
- **The five logs as CSV**: the page action "CSV" (`csvButton`) downloads everything that matches what is set at the
  press (search, level, filters, range, order), not the rows in sight, and whatever columns are hidden. UTF-8 with the
  mark for Excel, times ISO with the offset of the service's clock. At most 50,000 rows of Activity and of the log (its
  newest 16 MB, as on the page), 20,000 of a log of Milestone; when something is left out, the last line of the file
  says so and a toast says the same (`X-Left-Out`).
- **Dates and times only through `when()`**, which follows the browser's locale for the order of the parts and
  is **always on a 24-hour clock** (owner's decision, 2026-12-17). A date and time to
  type is `momentField`, never a native `datetime-local` (Chrome writes that by the operating system's
  language); with a calendar it is `momentPopup` (the time of the Archive). `momentField`: one small field per part, in the order of the browser's
  language, hours 0 to 23; a pasted whole moment is taken apart; `change` only when a moment was taken; Escape sends
  `input`; arrows clamp day and year and count through the doubled hour when clocks go back; `date: true`
  leaves the time out (a day of a time profile's calendar). (The kit's
  `ak-date` stays for the time of the daily report and the hours of a work schedule.)

#### 4.5.4 The Overview and the pages of the areas

**The Overview** (`statusPage`, `.ov-*`): 1280 px, centred, following the page width by container
queries (under 900 px figures 2×2, the three cards in one column and the bit rates left out; thinner under 560 and 380 px).
No head line (owner's decision, 2026-12-18). **One band of four figures of one anatomy** (label with icon, number with
unit, thin meter, a state line with icon): cameras online of the enabled, recording servers connected,
fullest storage, device licences. Then **one card "Servers" over the whole width**, then **one line of up to three cards
of equal width**: "Connected now", "Users and roles", "Connectors" (owner, 2026-12-30).
- **Servers**: a table with one row per recording server, all its storages in the one storage cell, a line each (name,
  how long it keeps, bar, how full with the warning icon; recording storages before archives as the service sends them;
  one that is not available says so; under 900 px without how long it keeps, under 560 px without the bar). Incoming and Recorded are the bit rates of
  all its streams and of the recording streams of the cameras recording now (`RecordingStream` names the stream set up
  for recording, also while nothing is recorded). The reason stands under a server that is not connected (`data-follows`,
  so sorting keeps it there). Under the table, after a line, the failover and mobile servers as rows (`otherServerRows`,
  out of what the tree last read; a mobile server with its `Version`, a failover server has none in Milestone), a mobile
  server for administrators with how many use it and what goes out while somebody does.
- **Connected now** (administrators; `connectedCard`): who uses the Smart Client, the Management Client or OpenXClient
  (owner, 2026-12-30) now, no services and no integrations (owner's decision, 2026-12-21), a row each: the name left,
  right the number of connections where there are several, the client and the address. Then, in the same list, a row per
  user of the mobile app or Web Client: "Mobile app", the bit rate that goes out and over how many connections, the
  server's name under the name when users of several are listed; pressed, the mobile server's page. It scrolls when it
  gets long. A mobile server read over http is warned about on top. No list of Milestone: one calm line why, under the
  rows; nobody at all: one calm line; nothing read: no card.
- **Users and roles** (administrators): Users, Roles, User groups and Work schedules as rows with numbers, one quiet row
  with who is on shift, who is deactivated and the next change while there are schedules, and the warnings.
- **Connectors** of XRules (administrators, where there are some; `connectorsCard`, owner, 2026-12-30: a row each with its
  state, those in trouble first, eight at most; out of the list the tree keeps current).

**No "Needs attention" list**: what is wrong is said where it belongs (figure state, server or storage row, warning row;
a source that is down is a banner above). Status colour never stands alone (icon and words); numbers keep the text
colour. Everything pressed has a `data-act` (`go:<page>`, `cams:<state>`) for one listener;
**new figures are written into the elements that are there** (`morph`).

**Certificate Status** (owner, 2026-12-30): a button of the Overview left of "Statistics", for administrators, no page and no
figure. Its dialog (`certificateStatus`) only shows, and its name says so: a row for each address, the worst first, the days left
and the end, orange below 30 days, red when over; plain HTTP is "Not encrypted" in grey. No devices. The reading is
`certificates.rs`, which the XRules condition "A certificate ends" uses too (4.5.15).

**The pages of the areas** (`areas.js`, owner's decision 2026-12-18): each area but the Overview has a page in the
anatomy of the Overview (`.ov-*`, 1280 px), with no head line of counts: a band of up to four figures (as many columns as figures,
`--n`), then cards of rows. What is pressed opens the page it names (`data-act`; `cams:<state>` opens the Cameras page,
`dev:cameras`, so that the area stays; owner's decision, 2026-12-18). A page reads what it needs when it opens, out of routes the service has already, follows
changes as the Overview does (`update()`) and stops everything in `stop()`. Nobody sees a figure or card of what they may not
see: Visuals and System are for administrators only, and Security shows others the users and roles alone.

- **Servers**: recording servers connected, fullest storage, failover servers standing in, mobile servers answering
  (the last two only when there are any); a strip per recording server (`recorderStrip`), the failover and mobile servers
  (`otherServersCard`). `status/system` every 5 s, `servers` as the tree reads it.
- **Rules and events**: rules on of all (with those Milestone cannot read or name), alarm definitions enabled, events by
  kind, time profiles in use; the rules Milestone cannot read (`unreadable`) or name (`why` and `events` of the list), the
  rules by how they start, the time profiles with what uses them (`usersOf` of `rxlists.js`). The lists of the tree
  (`needKind`), shared with it.
- **Visuals**: dashboards (of 200, widgets), shared with roles, in views (the cells of the views of XProtect that name
  one, read once from `viewing/xprotect` with the administrator's own login, and those that name one that is gone); the
  dashboards as cards, the cells by dashboard. No shape: a dashboard fills its place.
- **Devices**: cameras online, hardware enabled (`status/hardware` as the tree read it), other devices enabled (the lists
  `devices/<kind>`, read once when the page opens; a kind Milestone refuses is left out), device groups (with one over
  Milestone's advised size); the cameras by state (no list of the cameras that are not online: there may be hundreds; owner's
  decision, 2026-12-18),
  hardware by recording server, other devices by kind.
- **Security**: users who can sign in (basic and Windows), deactivated by a work schedule now, roles with their members,
  warnings; the work schedules, the warnings with their roles, the roles with the most members, signing in (the external
  identity provider, `loginproviders`; user groups that ask for a reason). Out of `/api/data`.
- **System**: days left of the licence, of the certificate, statistics of their limit, days the log is kept; the licence and
  the management server (`licenses`, `site`, device licences), the daily report and its folder (`reports`). Read once when
  it opens (`settings/certificate`, `statistics/settings`, `log/settings` too).

#### 4.5.5 Viewing mode: layout and pictures

##### 4.5.5.a Surfaces, titles, the side and tree, the Live | Archive switch, corners

- **Black only behind an actual picture** (empty or waiting cells have the surface colour). **A cell without a picture** (offline, connecting,
  nothing recorded) has the surface in the shape 16:9, as a picture fitted into the cell would lie, also on a tile of an alarm view, but not where pictures
  are stretched to the cell; its tools are only the recordings, the size and what takes the camera out: saving the picture, sound, PTZ and presets are
  hidden until there is a picture (owner, 2026-12-24), and a cell that only says why it has none (no right to watch live) has no
  save button either, unless it plays its recordings. **One
  subscription per camera per page**: further cells mirror the first. Colours over a picture (scrims,
  PTZ ring) are fixed black and white on purpose.
- **No title above the pictures** (the tab, the tree row and the document title say it) and **no bar
  "N cameras shown"**: "Save as view…" is in the menu of a camera row (or selection), a group row, "All
  cameras" and a cell in Live (right button; the only place for a grid without a tree row; not in the Archive, owner); it saves a view at Milestone, in a folder chosen in its
  dialog (the private group first). The line under the tree remains only for a view the user may not change. "Saving…" / "Saved" stands
  on the view's row; a cell whose camera the user may not see says so.
- **Every camera in the Viewing tree says how it is**, as in the Configuration tree (icon green online,
  red offline, dimmed not licensed / unknown; a switched-off camera, or one of switched-off hardware, is not listed at all:
  `viewing/cameras` leaves both out, the hardware read with the user's own login, owner's decision 2026-12-18); the word ("Offline") and the recording
  server's reason are in the tip and the `aria-label`, **no word beside the name** (owner's decision); a group row
  says nothing. `view.js` asks every 15 s while the tab is in sight (stopped in `destroy()`):
  `GET status/system` and `GET status/devices?state=problem`; all from the snapshot, filtered by `Me::sees`
  (so the system status is collected while a Viewing mode is open). Rows change in place.
- **Hide offline cameras in the Live tree** (`client.hideOffline`, off at first; owner's wish, 2026-12-20, for systems whose cameras come online
  only for an operation): `hideOffline` of `view.js` sets `hidden` on the rows of offline cameras, and of groups in which every camera is
  offline, after each reading of the states, so no reload is needed and no row is built anew. Offline only: not licensed and unknown stay. In the Archive all are
  there (their recordings are still looked for). It is the tree alone (owner): a view keeps its offline cameras, so does a group opened or dragged, and the smart bar finds them.
- **The side folds away** when dragged under half its least width (240 px) or by arrow keys on its edge;
  a 24 × 50 px tab (`.vw-unfold`) appears when the pointer is within 60 px of the left edge and restores
  the old width. While there are New alarms it stays in sight, 86 px high, with the bell and their number (as the strip,
  below). Kept in `oxc.view.side`; Ctrl+F and Alt+A restore it too.
- **The Live | Archive switch has a third entry "Configuration" for administrators** (`configure` of
  `mountViewing`); others use the corner menu. It is the kit's `notch bc` in the Archive (the tab of the
  control bar), a floating pill without flanks in Live.
- **The chosen cell has its accent frame only in the Archive** (timeline and export go by it). In Live
  the frame shows keyboard focus only; tools come under the mouse.
- **A cut-out (`notch`) lies on the surface, not on a picture**, except **the corner of the round
  button** (owner's decision). While pictures show there is always a tab row on the page colour: the
  button stands at its end, the notch has no flanks (`.vw.has-tabs`), no cell is cut, an enlarged cell
  keeps its tools at the right. Only without a tab ("Pick a camera, a group or a view") does the grid
  reach the top; `.at-corner` (tools of the top right cell left of the button) is set only then.

##### 4.5.5.b Tools of a live cell: PTZ, talk, record, sound, playing recordings

- **A PTZ camera's live cell has a pin icon** (no bookmark: that is kept for bookmarks) among its tools (who may send it to presets): a menu of the presets
  by name, a choice sends the camera there, with or without the PTZ layer; below a line "Save this position…" and
  "Edit presets…" for who may change them. The layer's button opens the same menu. Between the two stand the patrolling
  profiles of the camera: "Start patrolling “x”" (a submenu from two on), and "Stop patrolling “x”" while one runs, for every
  profile when the recording server does not say whether one does. A profile is shown from top to bottom like a storage.
- **Talking**: a live camera whose speaker the user may talk through (`speakers` of `viewing/sound`: the first related speaker that is
  enabled, with Milestone's right Speak) has a talk button beside the sound button, lit while the speaker takes sound. A press begins,
  a press ends; one camera at a time (`talking` in `view.js`). It ends when the camera leaves the grid or is no longer live, when the
  Viewing mode is left, and by itself after 5 minutes; an end with a reason is a toast with the camera's name. Never begun again by
  itself. The browser gives the microphone only to a page served over HTTPS (or on localhost).
- **Recording by hand** (owner): a live camera the user may start a manual recording of (`record` of `viewing/cameras`: Milestone's
  right Start manual recording) has a record button after the talk button, red while a manual recording of the camera is on, whoever
  began it. A press starts ("Start recording"), a press on the red one stops ("Stop recording"; needs the stop right, else the
  refusal is a toast). The service sends no stop of its own: the camera's "Stop a manual recording after" ends it (6.13).
  `viewing/recording` is asked when the cameras shown change, after a press and every 15 s while the tab is in sight
  (`readRecording` of `view.js`). A disabled camera, and a start on one whose recording is off, are refused before anything is sent.
- **Sound** (owner's design, 2026-12-19): a camera with a microphone has a sound button among its tools, off at first; only the
  recordings of a camera that is alone in the grid are heard by themselves (`offerSound`, owner's wish: once, so switching it off lasts until they are left). One
  camera is heard at a time: switching one on ends the other, the same button switches it off. `hear` in `view.js` holds it;
  after every change of the cells (`settleSound`) it goes on with its camera, live or recorded as the cell is, and ends when
  the camera leaves the grid. Where the microphone recorded, a thin line in the colour of the text runs through the middle of the camera's row (`drawSound`, both timelines; `sound` of `archive/timelines`). Recorded sound is heard at 1× forwards only; the button stays on at other speeds. The tools of
  the cell that is heard stay in sight. The microphone is the first **related** one (Client tab of the camera) that is enabled
  and that the user may read; one that is only on the same hardware does not count.
- **One camera plays its recordings in Live** (owner's decision: a button beside the snapshot button, the Archive mode stays as it
  is): `replay` in `view.js`, shown with the Playback permission. The cell gets an archive session of its own (one camera, its own
  clock, from 30 s ago, playing) over the live picture, and at its foot play / pause, the time and `momentTimeline` without a
  mark (8 minutes before to 2 after). The live connection goes on behind it: further cells of the camera stay live, and the
  button is back at once. It goes along with the camera when the grid is built again (tab, layout, drop), but not into the
  tab of XVideo-Wall; Archive ends it. PTZ and presets are not offered meanwhile. Snapshot, zoom and statistics are those of the
  recording. A reason (5.7) is asked at every press. Each such cell is one of the user's archive sessions (6.13).
- Live tiles have no retry button: a waiting tile, or one in a final state, asks again by itself.

##### 4.5.5.c Grid layouts, digital zoom, privacy masks, stream statistics

- A layout is `{cols, rows, cells:[{x,y,w,h}]}` (at most 64 cells), checked by `Grid::check`; cameras
  keep their place by cell order. A layout with fewer cells says how many cameras "do not fit" before it
  is saved. A multi-selection in the tree is its own grid ("Selection"); into an open view cameras are
  dragged one at a time or as a group.
- **Digital zoom** (`zoom.js`), Live and Archive, 1× to 8×, per cell (mirrored ones too): wheel towards
  the pointer, drag to pan while zoomed, two fingers for both; with a mouse or a pen a drag over the whole
  picture draws a rectangle (`.vw-frame`: the accent colour, the rest of the cell dimmed) that is zoomed to
  fill the cell when let go; a click never changes the zoom (it selects, and is half of a double click);
  the picture never leaves the cell; only
  the canvas scales. Back to 1×: the badge (a zoom-out icon and "2.4×", only while zoomed) or Escape (which un-enlarges only
  after that). Double click (or Enter) enlarges and keeps the zoom; a cell has no tool for it (owner, 2026-12-31). The zoom survives reconnect, size change, Live /
  Archive and a drop into another cell; it goes when another camera enters the cell or something else is
  picked. **While the PTZ layer is open wheel and pointer belong to the camera**, and opening it resets
  the zoom. A zoomed tile is asked for at the last step (3840, not the default stream) once the zoom rests (700 ms); an enlarged one asks for the stream its size needs (6.12).
- **Privacy masks** (owner's decisions 2026-12-18; `privacy.js`, 6.12): the service tells a camera's mask before its first
  picture, and the page draws no picture before it; then the mask is painted into the canvas over every picture (solid areas in
  the colour the recording server names, blurred ones as strong as the level of the Privacy tab: 1 lightest, 10 strongest),
  wherever a camera is drawn (Live, Archive, playback in a live cell, the alarm dialog, the tiles of the Configuration and the
  Privacy and Motion painters); mirrored cells and snapshots copy the canvas, so they have it too. A live or Archive cell whose
  camera has a liftable area, for a user with Milestone's right to lift masks, has the eye button among its tools: pressed, the
  liftable areas are no longer painted once the service said yes (for 30 minutes, then they come back, with a toast), pressed
  again they are painted at once; a lift goes along to a new connection of the cell (another stream size) and ends when the
  camera of the cell changes, the mode or view closes, or at sign-out. Permanent areas are always painted, for administrators
  too. The playback in a live cell paints the mask but offers no lift. **Approval by another user** (owner's decision,
  2026-12-18): for who may not lift masks on the camera the eye button is there too and first opens a dialog for the name and
  password of another user who may (`approveLift` of `view.js`, `POST /api/privacy/approve`); once the service took it, the
  lift goes as above, for this session and camera. Asking oneself is refused.
- **Stream statistics** (setting, off by default) lie over all cells (`.vw-figures`; no info button or
  card): FPS ("Stream 30 · Rendered 30"), Video ("1920×1080 @ 5.8 Mbit/s · H.264"), Frames ("Dropped 0 ·
  Queued 2"), GOP; in Archive the picture's time; then server, hardware and address, read once per
  camera (`status/devices/{id}`, four at a time). **Nothing guessed**: no hardware/software decoding
  (WebCodecs does not tell), no delay (two clocks). No presses, clear of tools and name; a small cell
  shows fewer rows (in order of importance); a cell without a picture none. Only changed texts are
  written: 16 cells cost about 7 ms of main thread a second, beside 220 ms for the pictures.

##### 4.5.5.d Archive timeline, control row and time-lapse

- **Archive timeline**: one thin row per camera played, in cell order (8 px rows with names over the
  first 160 px for up to eight cameras; else, or under 700 px width, 4 px rows without names (owner, 2026-12-20: no names there), the row under
  the pointer saying its camera, and "Motion" on a mark). A row is its track up to the present,
  recordings as a bar in a quiet blue, motion over it in red, the whole height (owner's choice, 2026-12-17: a
  recording without motion and one with motion are told apart at a glance; the two short timelines do the same). Scale beneath (a label that would be cut at the right edge, or lie under the time in the middle, is left out; its mark stays); the time in the middle under one line through all rows; an export's
  span tinted over all rows. No legend, no counts; 37 px high with one camera, 127 px with sixteen. **With more than one row that of the selected cell stands out by the others at half strength**, no frame and no other height (owner). **Nothing is selected when the Archive opens or something else is shown, and a press on the selected cell selects none** (owner): no frame round the picture, all rows at full strength; what is done for one camera (bookmark, lock, marks) stays with the last one, at first with the first camera that is played.
  After a drag the middle stays where let go: a word of the service about the clock never takes the band
  out of the hand, and an answer to an earlier seek never sets the clock back. Where there is no
  recording the time stays and the cell says "No recording at this time".
- **The control row of the Archive** (owner's design, 2026-12-20). One middle for the pictures, the time, Play and the Live | Archive switch, which
  always has the row below (the timeline is as wide as the pictures, the names lie over its left end). **Play is always play and pause**; the speed is an arc
  round it (`playdial.js`): a press or a drag, the mouse wheel, + and −, Up / Down on the arc; the number, or the right button, is 1× again; a minus
  before it while it plays backwards. **One jump button a side** (`JUMPS`, `jump` of `view.js`): a press does the jump used last on either side, which it names (`oxc.jump`, 10
  minutes at first); the arrow beside it lists one picture, 10 s, 1 min, 10 min, 1 h, 1 day, the next or previous recording and the next or previous bookmark in the camera or in the view, on the left also "Play backwards" and the
  first recording, on the right the newest. One level, never deeper. A jump that ends where none of the cameras recorded goes on to the next recording, or back to the last 5 s of the one
  before (`pastGap` of `archive.js`, asked 200 ms after the last press); presses in a row count on from where the last one went. **The time in the middle is the date field** (`tl-now`, owner's idea): a press opens the calendar above it (`momentPopup` of `ui.js`: the month of the kit's `ak-date` and a
  `momentField`); a day goes there at once at the same time of day, Enter, Escape or a press elsewhere closes it. Left of Play bookmarks and locks, right what is taken
  out of the system (retrieve, export). **It takes the first layout in which every button is seen** (`fitBar`): one row, closer together (`tight`), the two sides
  in a row below Play (`two`), each in a row of its own (`stack`). Measured, never a fixed width: locks, marks, exports and rights change the buttons. A new button
  in `leftCtl` or `rightCtl` is watched by itself. An icon whose drawing is not in the middle of its box gets it there with `svgAt`.
- **Time-lapse** (owner's design: a dialog; `lapse.js`): its button stands right of Play while the Archive shows one camera the user may export: alone in the view, or enlarged out of its grid. The dialog "Time-lapse" has three states. **Choose**: Span (24 hours, 2 days, Week, 4 weeks, ending now, or From and To; 31 days at most), Mode (Continuous, Event-based), "A picture every" (a select: 5 seconds to 1 day; event-based 1 second to 1 minute, with "At most per event" 5, 10, 20), "Only between" two times of the day (over midnight when the end is before the start), Output fps (a select: 5, 10 or 25, the pictures a second the video plays at, in both modes; 25 at first; the video is an MP4), the reason where one is asked (5.7), the number of pictures with the length they make (the one count; asked of `GET archive/lapse` 300 ms after the last change, an older answer dropped) and **Prepare**, off without pictures. The choices are kept (`oxc.lapse`, not the typed span), forgotten at sign-out. **Preparing**: the service writes it as an export (`lapse`, MP4), the dialog shows how far it is (the exports center's reading of the list, `watch`) and what the service says, "Checking the file…" while the service reads the finished file for its checksum; **Cancel** removes it; a failure is its sentence over the choices as they were. **Ready**: the file plays in a `<video>` from `exports/{id}/video` (the first part when there are several; "This browser cannot play this video. Download it." where it cannot), with its number of pictures and size, **Download** (as the list of exports does it) and **New**. **One time-lapse per user, and none is kept**: closing the dialog, New and Cancel remove it (a download on its way is finished first, 6.13), Prepare removes every earlier one first, and a left one (the browser closed) goes by the lifetime of exports. The time-lapse the open dialog follows is not in the list of exports or in the number on its button (`hold`); one left behind is, so that it can be stopped or deleted there. A press beside the dialog closes it only while nothing was changed or made. Of a camera with a privacy mask it says "… has a privacy mask: no time-lapse is made of it.", Prepare off. The export dialog says under Format, for the ticked cameras with a mask and any format but XProtect, "… has a privacy mask: it is exported in the XProtect format only." ("not exported" without that format). Both know the mask from what the Archive's players were told.

##### 4.5.5.e Bookmarks, evidence locks, recordings from the camera

- **Search of bookmarks** (owner's wish, 2026-12-19): a bookmark with a magnifier left of "Add a bookmark here", shown while the user may read
  the bookmarks of a camera played. Its dialog (`bookmarkList`) lists those of the cameras played, newest first: text (header, description,
  number, camera, user), a camera when there are several, a period (30 days at first; kept until sign-out). One pressed is gone to: its moment, a cell of its camera chosen.
  **Next / Previous bookmark in camera** and **in view** in the lists of the jump buttons does the same (`hopBookmark` of `view.js`, `bookmarkBeside`): of the selected cell's camera (none selected: the last one), or of all cameras on the timeline, by the
  moment, within a year. Always listed: the rights come with the rows, which a slow recording server holds up for seconds; the jump asks
  the service itself (`GET /api/bookmarks/beside`, one question to Milestone as a rule, 6.13) and says when the user may not see them.
- **Bookmarks on the Archive timeline** (owner's decisions 2026-12-17): a round badge in the accent
  colour (`--tl-book`) with a black bookmark in it (`badge` of `archive.js`; owner's choice 2026-12-18) on the camera's row at its moment, a 2 px line along its span above the row. The pointer on it
  shows a card on the page above the timeline (header, time, description, who made it; the timeline cuts off what sticks
  out of it). A press opens it where it is, the band stays (`bookmarkDialog`: header, description, From, To; Delete
  and Save only by the rights). "Add a bookmark here" (B) after the search in the control row, for the selected camera where the role lets the
  user add one: from 10 s before the time shown to 30 s after (as a rule sets one), changed before it is added. Read
  with the rows, for the same part; when they cannot be read the rows are drawn without them.
- **Links to bookmarks**: `#viewing/bookmark/<id>` opens the bookmark's camera in the Archive at its moment,
  `#viewing/bookmark/<id>/xview/<view>` the view, with the camera's cell chosen (`openBookmarkLink` of `view.js`). The view is opened only when it
  holds that camera as Milestone has it, and plays it (a view beyond the cameras played at once does not); else a message
  says so and the camera is shown alone. The link holds ids only, never the camera or the time, and nothing is shown before the service has
  answered (5.2). "Copy link" and, in a view that holds the camera, "Copy link with this view" stand in `bookmarkDialog` where the browser
  has a clipboard (HTTPS).
- **Evidence locks on the Archive timeline** (2026-12-17): a round badge in orange (`--tl-lock`) with a black lock in it on each row of a camera the lock
  holds, at its begin, and a 2 px line along its span under the row; the pointer on it shows its card (header, time, how long
  it is kept, description, who set it), a press opens it (`lockView`, Lift by the right on every camera of the lock,
  pressed twice; **Edit** where the user may lock evidence on every camera of it (`edit` of the reading): the form of a new
  lock, filled, without the camera ticks; a time or day left as it was is sent as it was; what Milestone refuses, a
  shortening too, is said in its words and not guessed before; owner, 2026-12-31). "Lock evidence…" (the lock icon beside the bookmark button) for the selected camera where the role lets the
  user lock its evidence: the span of the export marks (one mark alone: a minute after the start or before the end), else a minute before the time shown to a minute
  after; the other cameras of the grid that may be locked can be ticked too, in the list an export and a retrieval have (`cameraTicks`: one a line, ticks of 16 px, scrolls; owner); kept until it is lifted (ticked at first) or until
  the end of a day. **A button with a lock and their number** (owner's wish, 2026-12-18; an exception to "no numbers") stands in the
  control row while the cameras played have evidence locks, whenever they are (`countLocks` of `view.js`, `locks?all`, read when
  the cameras change and after a lock is set or lifted); a press lists them newest first in a dialog (`lockList` of `locks.js`: header, span,
  cameras, three lines each, how long it is kept and who set it in the tip, in a dialog up to 520 px wide; 200 rows at most, a search from nine on), and one chosen is gone to: its begin, a cell of
  its camera chosen.
- **Recordings from the camera** (owner's decision, 2026-12-18): "Retrieve from camera…" (an arrow into a tray, after "Lock evidence…") for the selected
  camera, shown only where the service says it may (`retrieve.js`; enabled, the right Retrieve remote recordings), greyed with why only while
  every camera shown is offline (owner, 2026-12-20): one that is offline stands greyed with "offline" in the dialog and is not sent; the span as
  for a lock (`firstSpan`), at most 24 hours, changed in the dialog; the other cameras of the grid can be ticked too, as in an export
  (owner's wish), a task each. The toast says it began; the round button of the tasks shows it,
  and the timeline is read again 15 s, 1 min and 3 min later.

##### 4.5.5.f Metadata search and boxes in the Archive

- **Metadata search in the Archive** (`metasearch.js`; owner's decisions 2026-12-20): finds are bars on the timeline (`--tl-find`),
  with **no list of results**. The card over its button begins with a check: which cameras of the view cannot be searched and why; when none can, only
  that. It searches what the timeline shows, said on its button; moving the timeline searches nothing, a part not searched offers "Search here too".
  Where it was searched motion and recordings are muted, hatched where a camera could not be. Kind, sureness (50 % at first; a find without a
  likelihood always fits) and the filters (`metafilters.js`) choose among the finds without a new search. **The form stays lean** (owner, 2026-12-20): a kind shows three filters at most by itself (`MAIN`: people and faces none;
  vehicles licence plate, type and colour; locations the place), every other, clothing colours too, is off until it is added with "Add filter" and has an ✕. **All filters are
  offered from the start** with the values of Milestone's document; a value it does not list, and the kind Locations, once a camera sent it. In the list of "Add filter" those that no find of the kinds chosen had so far are gray and still
  work (`unseen`): Milestone has no list of what a camera sends, and reading all recordings for it takes far too long. Within a filter one of the values is enough, all filters have to fit; a filter counts for the kinds that
  can have it and while its row is shown, and a find whose camera did not say it does not fit. "No helmet" is a value of its own. While a search is shown the jump buttons go from find to find
  and select its camera. Leaving the Archive ends it; the filters stay until somebody else signs in.
- **Boxes in the Archive** (`metaboxes.js`): the Client Setting "Bounding boxes in the Archive" (`client.boxes`, off at first) and its command of the smart bar, no button in the Archive (owner, 2026-12-20); with or without a search. While a search is shown and "Bounding boxes in search results" (`client.searchBoxes`, on at first, with its
  command of the smart bar) is on, what fits the search is boxed with the other setting off, and nothing else. A find gone to has its own box (`box`, of its best picture) at once
  while the picture shown is within 0.4 s of it, before the boxes of that time come and where they lack it (`landed`). The pointer resting 0.3 s on a box shows the part
  in it (15 % round it, 360 px or 4× at most), at once cut from the picture shown (its privacy mask is painted into it), then from the picture as large as it
  was recorded when that comes (`full=1`; none of a camera with a privacy mask: the first stays), with its size in pixels. People, vehicles
  and faces are green with their name and sureness, anything else thin and white; while a search is shown only what it shows is green (`shows`: the whole find decides and names it, as a plate is read once; where nothing was found of an object, the object itself). Drawn on a
  canvas of their own: they follow the zoom, are in no snapshot or export, and never over a privacy mask. What a camera said last holds for 2 s. A camera whose
  recording server fails is asked for by itself, so that the others keep their boxes.

##### 4.5.5.g Object watch

- **Object watch** (`objectwatch.js`): a live cell of a camera has the tool "Object watch" (the sign of Object search in the
  Archive, so that Object Tools look the same in both; the eye is for what watches: the round button, the chip, an alert) beside the snapshot tool while Object Tools is on with a model. It switches the bar of that cell on and
  off (pressed while on; shown as active also while a watch of the camera runs). The bar is the map editor's, at the top left of the picture (in
  a row when the picture is low): Select, Area, Line, Remove (while a thing is chosen) and the switch Boxes (on at first, kept per
  user; owner 2026-12-27: each box has the number of its track ("Person 83 % · #12"; the worker follows what it shows with `track`, apart from the tracks of the lines; a number ends when its object was not seen for a second) and behind it the way the object went in the last 5 seconds, the older the paler (where it stood: the middle of the lower edge of its box, the point a line counts by). Only the drawing is smoothed (`trails`, `glide` of `detect.js`): a box glides to where the object is, and one that a look missed stays, paler, for half a look more; nothing that is counted is smoothed. A box says what its watch made of it: blue while the object is in an area, amber for a second after a line counted it, else green; the worker marks the boxes, `sightings` of `detect.js`); while it stands upright its tips stand to its right (`data-tip-side="right"` on the bar, read by the kit's tips), not over the button above. There is no watch of the whole picture (owner, 2026-12-27): something is always drawn, and a kept thing without a line or an area is dropped when it is read. **"Show detections"** (owner, 2026-12-27; the last button of the bar, `showDetections`) is for trying a model before anything is drawn: the model looks at the whole picture of that one camera, every kind, at the sureness chosen last, which a small card beside the bar changes while it is on ("Sure from", the slider of a thing's card; it is the same value), with its "Speed" under it (Middle at first, kept until sign-out), and the cell draws the boxes whatever the switch Boxes says; no alert, no counter. Its boxes have their numbers and ways as those of Boxes, and no colour of a watch. It is a mode of its own (owner, 2026-12-27): while it is on the bar has its button alone and the picture shows neither the drawn things nor their labels; the watches go on. It costs what a watch costs and is not to be forgotten: a small dialog asks before it starts ("Show detections?", with "Do not forget to switch it off when you are done."; Cancel leaves it off), the chip of the picture says "Showing detections" in the warning colour, the round button of the corner stays in the warning colour with a first line "Showing detections" in its card (a press opens the camera, its button stops it). It is never kept: it ends with its button, with "Stop all", when Object Tools are switched off, at sign-out and at a reload; one camera at a time, and not while 8 watches run. An area is drawn as in Object search (16 corners at most), a line with two clicks; an arrow across it points where a crossing counts as
  "in" (right of the way from the first click to the second). Drawn things stay with the camera, started or not; one not started shows only while
  the bar is on. A thing is chosen by a press on it or its label, its corners are pulled, Delete or Remove takes it away and stops its watch. Its
  card stands beside it, of the rows of a setting (4.5.1; owner's choice of a draft, 2026-12-27): "Name" ("Area 1", "Line 1" at first), "Looks for" (the field of Object search, at first the last choice),
  "Sure from" (the sureness), "Speed" (owner, 2026-12-27: how often the model looks, "Low · 1 a second", "Middle · 5 a second", "High · 10 a second"; Low at first for an area, Middle for a line, which has no Low: the tracker loses an object between two looks a second apart; under it one line, "Low is mostly enough for an area." or "A line counts what moves: High follows quick objects better."; one look serves all watches of a camera, at the highest of their speeds), for an area "Used for" (Alert or Count) and for a count "Alert from" (1 to 99, empty: none), "State" (a badge with one word: Watching, Slow, Paused, No picture, Interrupted, Starting…, Elsewhere, Stopped; what the word does not say as a line under the rows), "Counted" or "Alerts" with
  "Reset" in that row, and one button "Start" / "Stop"; a change holds at once for a running watch. While a watch runs and the cell is in sight: its shape with its
  name and counter ("In 12 · Out 9 · 3 inside", left out below 0; "4 now · most 7"), a flash at a hit, the boxes of what the model sees (never
  over a mask; gone 1.5 s after the last look) and a chip "Watching · Person" or "Watching · 2 watches". A hit is a toast "Person in Gate:
  <camera>", "5 in Yard: <camera>" for a count, with the small picture and "Show" (hits within a
  second: one toast), with the sound of "Sound for a new alarm". Watches run again after a reload or a new sign-in, in one tab of the browser
  only ("The watches run in another window." in the others); 8 at once, 20 things kept. Nothing goes to Milestone.
  Watches that ended without the user's doing (the worker failed, the model could not be fetched, Object Tools off) are
  tried again after 5 s, 30 s, 2 min and 10 min, then stay stopped with the reason; the waits begin anew after 2 minutes
  of running or when the user starts or stops all. While Object Tools are off a watch stays kept as running.

##### 4.5.5.h Object search

- **Object search** (`objectsearch.js`, the settings page `objecttools.js`; the worker does the search): its button stands
  beside Metadata search while Object Tools is on with a model and the Archive shows one camera the user may play, alone or
  enlarged. The card (that of Metadata search) holds one field "What to look for" (owner: as a
  select, no chips; it shows "Person", "Person, Car", from three on "Person +2"; the COCO names for 80 kinds, else "Kind 1" …;
  Person at first) that opens the picker in a popup: a search, several to tick, of the COCO kinds Person, Car, Truck, Bus and
  Bicycle on top and the others by name under a line; Esc closes the list alone. Then "The model is at least this sure", Draw an area / Remove the area,
  the tick "Only every other picture" (off; kept while the Viewing mode lives, as the sureness) with "Faster. Something that
  is in the picture for less than 2 seconds can be missed." (twice the time between key frames, once a search found it),
  the estimate (recorded time of the period as the timeline read it, one picture a key frame, half as many when ticked, the speed of the last search)
  and one button for the time the timeline shows, 7 days at most. A model that cannot be loaded: the card says why and offers
  nothing until it is opened again. The area is drawn on the picture (corners; a press on the first or Enter finishes,
  Backspace takes one back, Esc cancels; the zoom is off meanwhile) and stays while the search and its finds are shown.
  While the Archive shows the searched camera, what the model saw in the looked-at picture nearest to the time shown is boxed
  and named ("Person 87 %", as the boxes of metadata, never over a mask) over the picture, when that picture is no farther than
  half the time between two pictures looked at (a key frame, or two of them; 1 s a key frame while unknown); with "Bounding boxes in search results". Kept for the search shown, 100,000
  pictures at most.
  One search runs in one worker with one model session, so that its pictures make full runs of the model, and reads over
  two connections, two halves of the recorded time at once; a find that goes on over the border of the halves is one find.
  The small pictures of the newest 500 finds are kept.
  While it runs the row shows the share done, the finds, the time left and the looks a second, of the whole search, and
  the timeline what was searched; Stop keeps what was found. A search that fails says why once.
  Finds are those of the timeline's one place, which Metadata search has too: starting one ends the other. Their card is the
  search's own (the worker's small picture, the box with "Bounding boxes in search results"), and Previous find / Next find
  stand in place of the jumps. No list of results.

#### 4.5.6 Client Settings and the round button

**Client Settings** of this browser (`client.js`; `localStorage` `oxc.client`, theme in `oxc.theme`),
offered in the Viewing mode only (owner's decision), every switch at once: Theme; "Install as app" while
the browser offers it; the smart bar key; under "Viewing" Hide offline cameras in the Live tree (off, 4.5.5), Camera name (always, on hover or keyboard
focus; a cell without a picture always shows it, centred under the icon, via `data-name` and
`::before`), Picture (keep aspect ratio, fill the pane), Recording and motion dots (off), Adaptive
streaming (on: `sizeOf` in `view.js`, 6.12), Stream statistics (off), Bounding boxes in the Archive (off, 4.5.5), Bounding boxes in search results (on, 4.5.5), Sound for a new alarm (off; heard once when it is switched on). What concerns the cells is classes on the grid (`dress`), never rebuild a player, but Adaptive streaming and Picture may ask for another stream once the cells rest (`sizeOf`), and
**Configuration tiles do not follow them**; the pictures of the alarm dialog follow dots, picture and name. Zoom limits and the PTZ press to centre reckon with a filled
picture (`fills()`). The smart bar key (`keys`, **Ctrl+K** by default): the button listens for the next
key; Escape or leaving keeps the old one. Refused with a toast: no Ctrl, Alt or Windows key and not F1
to F12; Alt with a digit (also with Shift: tabs and chips use them); Alt+A (the alarms); keys the page, browser or a text
field uses (Ctrl+F, F2, F5, Delete, Escape, Tab, Enter, Space, Backspace, arrows, Home, End, Page Up /
Down, Ctrl+A / C / V / X / Y / Z, Ctrl+W / T / N, F11, F12). It works in both modes.

**The corner holds one round button** (`dial.js`): hover or press shows below it the other mode, "Smart
bar (Ctrl+K)" (the key set), Client Settings (Viewing mode only), Documentation and Sign out, each with
its word as tooltip. Opened by hover it closes 350 ms after the mouse leaves and takes no focus; a press
keeps it open. New corner things go into this menu; what shows a state or progress does not. The tasks Milestone is
working on (owner's wish, 2026-12-18; `tasks.js`) have a round button of their own left of it, in the same cut-out, there
only while there is one: a turning arrow with their number; hover or press shows a card of them below it (name, progress
or state, and under it what it is about when this user started it here; an icon button "Stop…" with a question, only on a task whose `stop` the service says true: one of a type known to stop cleanly (6.4), `POST /api/tasks/{id}/stop`, which refuses the others too: Milestone decides who may). Read every 10 s while the tab is in sight (`GET /api/tasks`, the user's own login); after a 403 not again
until the next sign-in. The watches of Object watch (`objectwatch.js`)
have a round button of their own left of that one, there only while a watch runs or has failed: an eye in outline with their number, in the warning
colour while one needs attention (slow, no picture, a failure, paused, or a number out of order). Its card comes as that of the tasks, stays
while somebody works on it, and is updated in place: a list, one line a watch (owner's choice of drafts, 2026-12-27): the camera's name in the badge of the
state (`on` while it looks, `warn` while it needs attention, neutral else) with the sign of a line or an area in front of it, what was counted (the number that
matters bold: "10 inside", "most 6", "2 alerts"), and the icons "Reset the counters" and "Stop this watch"; the tip of the line says the watch, its kinds
and the state in words ("Gate · Person · Slow: 0.8 of 2 looks a second"), a press on it opens the camera live. A watch is slow under 70 % of the wanted looks or with a
picture over 1000 ms old. At the foot what runs the model, how busy it is, the cameras, "Details" (under every line the looks a second of the wanted, the age of a
picture and what was left out; at the foot the time of a run) and "Stop all". By keyboard
it takes the focus into the first row; Tab past an end and Escape give it back to the button. Escape
closes the menu, then stops a running sequence, then the zoom, then the enlarged camera.

#### 4.5.7 Tabs of the Viewing mode

**Tabs of the Viewing mode** (`tabs.js`, owner's wish):

- Everything picked (tree, link, "Save as view…", a new view) is shown in a tab. The row is at the top
  of the pictures, as high as the round button (`--ctl` + `--inset`), on the page colour, shown from one
  tab on (so it does not jump). A tab: icon of its kind (camera, PTZ camera, folder, grid), name
  (a multi-selection is "Selection"; a cut name in the tip), × on hover and on the open tab, a pin
  instead of × when pinned; nothing else.
- **Every pick opens a tab of its own** (tree, smart bar, link; also middle button on a tree row and
  "Open in new tab"); a thing open in a tab already is shown there. Ctrl or Shift on a camera row grows
  the selection in the open tab ("Selection") unless it is pinned. Pinned tabs first; drag
  reorders within pinned and within the others; overflow scrolls sideways (wheel too), the open tab in
  sight.
- Menu (right button, menu key, Shift+F10): Pin / Unpin, Close tab, Close other tabs, Close all tabs
  (pinned too; the middle button closes an unpinned tab), "Sequence" Every 10 s / 30 s / 60 s (from two
  tabs, starting with the tab of the menu), Stop sequence.
- **The sequence** shows the next tab at the pace, a 2 px accent line filling under the open tab; it
  waits while a dialog or menu is open (`dialog[open]`, `body > [role="menu"]`) or the page is hidden;
  it stops on a press on a tab (then shown), Escape, a pick in the tree or a link, the menu, and below
  two tabs.
- Keys: arrows, Home, End, Delete in the row; Alt+1…9 anywhere in the mode (9 the last; AltGr is
  Ctrl+Alt and not taken; Ctrl+Tab and Ctrl+PageUp/Down are the browser's).
- **Who may play back none of their cameras has no switch between Live and Archive** (`tab` in `view.js`), no key L, and no "Archive"
  or "Go to a time…" in the smart bar; an administrator always has the switch, as it leads to the Configuration too.
- **Live / Archive is one for all tabs**; Archive carries its moment to the next tab. A tab switch
  rebuilds the grid as a pick does, but **a camera live before and after keeps its
  connection** (`render`, whatever size it asked for; the cell asks for another stream once it rests); others are closed. Zoom and enlargement go. A sequence step or tab choice
  changes only the row's marks (`on`, `tabindex`, `aria-selected`, the line); the row is rebuilt only
  when its tabs changed.
- Kept per user in `oxc.view.tabs.<user>` (`{at, tabs:[{what, title, kind, pinned}]}`, `what` as the
  link writes it, `{temp}` for a grid of dropped cameras), restored without what is gone (a tab of an own view of an
  earlier version, `view/<id>`, is gone). Views are resolved once read: a failed read keeps those tabs and retries after 15 s, doubling to 5 minutes;
  only a 403 or 404 forgets them. When the open tab is forgotten the grid shows the new open one. The
  hash names the open tab. Tabs of views are renamed when views are read again; a deleted view closes
  its tab.
- **The tree reads views, dashboards and maps again by itself** (`readLists`), and at once by the smart bar's "Sync views" (`sync`; 4.5.8):
  when the window gets the focus and every 5 minutes in sight, not under an open dialog or menu; never two readings at
  once, and after one a rest of 10 s or 20 times as long as it took, so a big system is asked less often.
  "Sync views" says so when one of the three could not be read. It is drawn anew only when something differs; open tabs stay as they are, also of a view deleted elsewhere. A
  reading begun before a change made here gives way to the one after it (`xreads`). Cameras and their groups are read once.

#### 4.5.8 The smart bar

**The smart bar** (`smartbar.js`, owner's wish after the Smart Client plugin "SmartBar"):

##### 4.5.8.a Opening it, where it goes, commands, sources and ranking

- Its key or corner entry opens, **in both modes**, a native modal `dialog.sb` in the upper middle (12vh,
  940 px wide and 82vh at most, the same with finds, a talk and its two sides so that it does not jump: owner's wish): a field and rows grouped under `.cap` headings (Recent, Commands, Cameras, Camera groups,
  Views, Dashboards, Maps, Alarms, Pages, Recording servers, Hardware, Device groups, Servers, one per kind of "Rules and
  events" (`KINDS` of `rules.js`), XRules, Data points (of a connector with its name under it), Connectors (these three for
  administrators), Users,
  Roles, User groups, Work schedules); a row is icon, name and, in grey, where it is (recording server
  and hardware, the address where names repeat; folders of a group or view). **A camera says how it
  is** as in the trees. Not opened over another dialog; nothing of the page takes its keys meanwhile.
- Cameras, groups, views, maps and alarms go through `nav.view` (cameras, groups, views and maps keeping Live or Archive),
  pages through `nav.go`. A camera with a page has the cog at the row's end and **Shift / Ctrl+Enter**
  for it (Enter held down or confirming an input method's words does nothing); a camera the Viewing mode does not list (switched off) opens its page. **Tab** (or Ctrl +
  press) chooses cameras; Enter shows the chosen in one grid (`cam/<ids>`). **Chips** (Cameras, Groups,
  Views, Alarms, Configuration, Users and roles, Commands; only kinds with something; Alt+1… and Alt+0)
  show one kind (with nothing typed: all of it, recent first, switched-off cameras last). **A row of keys
  at its foot** (Move, Open, Settings, Choose, Only, Close; owner's wish, an exception to "no extra
  text"). Escape forgets the chosen, then the chip, then closes; its key again or a press beside closes.
- Commands: the other mode, Live / Archive and "Go to a time…" (of what the hash shows), Alarms
  (`#viewing/alarms`; "Alarms (Alt+A)" in the Viewing mode), "Sync views" (the tree's views, dashboards and maps read again now; Viewing mode only, owner's wish), Client Settings and each of its Viewing settings as the command that turns it the other way ("Show stream statistics", "Fill the pane", …; `viewingSettings`, `setClient`; Viewing mode only, owner's wish), Light / Dark theme, Full screen,
  Documentation (when built in), Sign out, "New basic user", "New role", "New XRule", "New data point", "New connector" (`S.admin`) and "New rule" (`canKind` of rules.js), each the dialog or wizard of the tree and the pages, and "<recording server> Add hardware" for each (opens its wizard; who may add hardware; these only once something is
  typed or with the chip Commands; owner's wish, 2026-12-19). **Nothing that deletes or changes Milestone by itself.**
- Sources: only what the page shows the user: the Viewing mode's reads (`viewing/cameras`,
  `viewing/xprotect`, `viewing/dashboards`, `viewing/maps`, `alarms?state=open`, kept 15 s to 2 min) and `tree.allNodes()`.
  At each opening `needKind` (`rules.js`, the tree's own reading: once, until something changes or F5) for every kind of
  `KINDS`, so the things of "Rules and events" are found without the tree having been opened, and for administrators
  `needXRules` (`xstore.js`) the same way for the rules, data points and connectors of XRules;
  the finds have no route of their own; the assistant has `assistant/chat`.
- Ranking (`score`): every typed word must match; name equal, starting, a word starting, initials,
  inside, then the grey text, a subsequence last; whole word +10, recent pick +30 minus 2 per place,
  kinds of the shown mode +3, switched-off camera −5. At most **50 rows**, no count. Empty: Recent (10
  per user and browser, `oxc.smartbar.recent.<user>`, no alarms), commands, pages.

##### 4.5.8.b The assistant in the bar: asking, answers, cards of changes

- **The assistant** (`assistant.js`; only where `S.assistant`, 5.10, else the bar has no trace of it): a row "Ask" with the
  typed words, first when its chip is on, nothing is found or the words read like a sentence (three or more, or a `?`),
  else last; the chip **Assistant**, the last one, with which every Enter asks. The talk takes the place of the finds,
  in the same size of the bar:
  question, a grey line per tool call (running, done, failed with why), the answer's words, the things of it, then the entry's
  name, with a sign when it is not this computer.
- **Asked for help** (`examples.js`): "help", "what can you do" and the like (`ASKS`, English, the whole of the words) are
  answered by the page itself, with rows of at most ten questions; a press on one asks it. **Nothing is sent to the model**, then
  or with a later question, and no minute's limit counts it. Some hold the name of a camera (online ones first), camera group or role out
  of what the bar finds for this user (a name of more than 60 characters or of several lines is passed over); roles and
  licences only for administrators, a change only where changes are proposed (`changes` of `assistant/entries`) and
  `can('cameras')`. They are about the video system, not a manual of the product (section 9).
- **How an answer is shown** (`saytext.js`; owner's decision): a small part of Markdown, set as chat programs set it:
  paragraphs (their line breaks kept, so a model that writes none looks as written), bold, italics, `code`, headings (`#`
  to `###`, one quiet look), lists (`-`, `*`, `1.`; one level of nesting), pipe tables with a header row (8 columns and 60
  rows, then "N more"), fenced code (plain monospace), a `> ` paragraph as the marked caveat; a rule line is left out.
  **Never a link, a picture or HTML**: a link is its words, a picture its alt text, a bare address and HTML stay characters.
  What fits none of these is plain text, nothing is dropped. A name that is exactly the name of one row of the same turn
  is a chip (press or Enter) that opens what the row opens; nothing else is linked. While an answer streams, finished
  blocks are set and left alone and the rest is plain text that grows, so the selection and the place stay.
- **The things of an answer**: rows as in the bar, flat or in groups (`page_rows_show`): a group is a line with its count
  that opens with → or a press and closes with ← (with words in the field the arrows move in the words), with its grey
  note inside; and figures (`page_figures_show`): a bar (only where no value is negative and the sum is above 0) over tiles.
- **Two sides**: once a talk has things and the window is at least 900 px wide, the bar shows two sides (`.sb.is-split`):
  left the talk, right (`.sb-side`) the things of the turn read at, the last by default. ↑ ↓ move in those rows and past
  their end to the turn before or after that has things; PageUp / PageDown scroll the text and the things follow; a press on
  a turn shows its things. Otherwise one column, the things under their answer.
- **While a turn runs** and no words are coming, the talk says so: "Thinking", or the running step's words, with three
  moving dots; the sign of the field line pulses. Still under `prefers-reduced-motion`.
- **With more than one entry** (`assistant/entries`, read at each opening) a small chooser (`.sb-who`, the kit's
  `ak-select`, with the sign for another computer) stands in the field line, left of Clear, also before the first
  question; **Alt+P** takes the next one (the foot says so where it has room), and keys in the chooser are its own. The pick is kept per user
  and browser (`oxc.assistant.entry.<user>`), sent as `entry` with each turn, and falls back to the first when it is
  offered no longer; switching inside a talk takes effect with the next question. With one entry there is no chooser. Typing finds as before and offers to ask on. The foot says Ask (and "Always ask" with its Alt digit), in the
  talk Back for Esc and Clear for Alt+Delete. **The talk lasts as long as the bar is open** (owner's wish): question after question goes into it; closing the bar
  forgets it and ends a running answer, as clearing it, signing out or another sign-in do, and a new bar starts with the finds.
  **Esc** in the talk goes to the finds without forgetting; the chip Assistant (its Alt digit) shows the talk again.
  **Clear** is the `trash` icon at the right end of the field line, there only while there is a talk (**Alt+Delete**;
  Tab reaches it when no camera is chosen): it forgets the talk, ends a running answer and shows the finds. Before a
  question is sent the page cuts the tool answers of earlier turns to their first 4000 characters and drops the oldest
  whole turns until the request fits (190 messages, 1.5 MB); 100 turns are shown at most. The talk is never stored. **The page tools** (`act`) show things or change the Client Settings and theme of this browser, and read the
  Viewing tree again; they change nothing at Milestone.
- **A card of changes** (5.10): first among the things of its turn; every word the service's. The title, each item
  (name, "what: before → after", a note), "Cannot be changed (m)" closed, and two buttons: **Accept**, whose words are
  the title ("Rename 16 cameras"), and **Dismiss**, both off while the answer still runs. **Enter in the field never
  presses Accept**: only a press, or Enter / Space while the button has the focus; Tab reaches it (the keys inside a
  card are its own, Esc goes to the field). While it applies "Changing… n of m", then ✓ / ✕ with the sentence per item and
  "Done: 15 changed, 1 failed"; a used or expired card says so. What became of it goes with the next question as a note
  of the page (no call to the model). Then the status, the tree, the device groups and an open page of one of the things
  without unsaved edits are read again (`devadmin.devicesChanged`; while the Viewing mode shows no page is opened). With
  the bar closed or the talk cleared, a toast says how the press ended, refusals too.

#### 4.5.9 XVideo-Wall

**XVideo-Wall** (`wall.js`, owner's decisions 2026-12-16) shows cameras or a view in the Viewing mode of chosen
users. What is shown, to whom, when and for how long is the node "Show on the XVideo-Wall" of an XRules rule (4.5.16).

- What a rule shows is one tab of its own, kind `wall`, never kept in the browser and never in the hash. In Live
  with no dialog open it is shown; in the Archive, with a dialog open or in the Configuration it is only added, with
  a toast ("… is in a tab of its own", "… is waiting in the Viewing mode"). When "For" ends the tab goes and the tab
  shown before comes back; the same node again starts its time anew; "What showed before" takes the tab away at
  once. A sequence waits while the wall's tab shows. Cameras with "Into cell" go into the grid shown last, from that
  cell on; where it has too few cells it becomes one of equal cells with room for all (none is dropped); cameras the
  user may not see are empty cells that say so; "Nothing" is one empty cell without text. The wall's tab takes no
  drops.

#### 4.5.10 Dashboards

**Dashboards** (`dashboard.js`, `viewitems.js`, `api\dashboards.rs`; owner's decisions 2026-12-17 and 2026-12-18):

##### 4.5.10.a The object and its page in the Configuration

- A dashboard is OpenXClient's own object (the table `dashboards`, 2.4): a name, the Milestone roles whose members see it
  (administrators see every one; a member through a Windows group alone is not counted) and its widgets. It is always
  drawn over its whole place, whatever shape that has (owner's decision, 2027-01-02, in place of 16:9 with empty edges): its
  widgets keep their places and shares, not their proportions. The canvas of the editor is 16:9. At
  most 200 dashboards of 40 widgets each.
- **Configuration**: the area Visuals (rail, after Rules: like a rule it is set up once and used in
  the Viewing mode; Devices stand right under Servers, owner's decision 2026-12-20; icon `eye`), for administrators only (`admin_only`
  `viewitems`; others do not see it), with the node Dashboards (a map would be one more node). Dashboards opens the cards
  of all of them (who sees each as chips, or "Administrators only"); a dashboard opens its page: Name, Who sees it
  (the one picker of the roles but the Administrators role, "Choose roles…") and Add widget and Remove widget in one row, the editor (the 16:9 canvas, a grid of
  48 × 48 squares (a dashboard kept on 24 × 24 is read with its places doubled, `on_today_grid`), "Add widget" (a menu) puts the widget into the first free place at its size, else at a smaller one,
  else a toast "There is no free space for … Make some room first."; drag moves, the corner sizes, arrows and Shift +
  arrows do the same, Delete removes; no two widgets lie over each other; settings of the chosen widget beside it), and the
  save bar (Save checks every widget first). New (page action and the node's menu), Rename (F2), Copy, Delete (Delete key,
  a question that names it and says that cells of views that show it then say it is gone). A rename from the tree while the
  page has unsaved changes keeps them: the page reads the dashboard and takes over its name, and its `modified` when the
  rest of what is stored is as the page has it, so that Save meets no conflict (as a map does, `maps.js`).

##### 4.5.10.b In the Viewing mode

- **Viewing mode**: the tree is Views, Cameras, Visuals in this order (owner, 2026-12-24). The one heading Visuals lists the dashboards, alarm views and maps the user sees, in that order, told apart by their icon (owner, 2026-12-24; only when there is one). A press on a dashboard
  opens it in a tab of its own (kind `dashboard`, always Live, takes no drops; kept with the tabs; `#viewing/dashboard/<id>`);
  the smart bar lists them with the views. A row dragged onto a cell of a view of XProtect the user may change puts it
  there: the view is saved at once, and the cell names the dashboard by its id only (6.13). Who may put one in may change the
  view and sees the dashboard (the service refuses otherwise). A cell of one says "This dashboard is not shared with you."
  to a viewer outside its roles and "This dashboard is gone." once it is deleted; so does a cell that holds a whole dashboard
  of an earlier build, which a save keeps as it is. The menu of such a cell has "Take the dashboard out" (after a question)
  for who may change the view, and "Change the dashboard…" (its page in the Configuration) for administrators.
  A viewer who is no administrator is not told the name of what a button triggers or switches ("Triggers a user-defined
  event", "Activates an output") and sees only the inputs and outputs they may read; the button still acts with their login.

##### 4.5.10.c Widgets

- Widgets: Button (text, one of five colours, a question first, a user-defined event triggered or an output activated,
  deactivated or triggered, through their routes with the viewer's own login), Clock and text, Alarms (the open ones, highest
  priority first, a press opens it), State (recording servers or cameras, of `status/system`), Inputs and outputs (1 to 20
  chosen with the one picker, under the headings Inputs and Outputs; a tile each (owner's wish, 2026-12-18): an output a switch,
  an input a round mark, each drawn on or off as it is and in the colour of its state, a ring with a slash when not available, the whole name below (up to three lines) and Active (green), Inactive (grey) or Not available (dimmed, why in the tip) under it, of `status/io` every 15 s, one reading per set of ids;
  what the viewer may not read is left out; its settings say "Read every 15 seconds."), Image (a picture uploaded,
  kept in the dashboard: PNG, JPEG, WebP or GIF, made at most 1600 px and about 600 KB by the page, never an SVG, `picture`;
  or one of another site, loaded again every 5 s to an hour), Data point (one of the service's own, chosen in the one picker, which offers no position, with a label or else the point's name under it; `look` by its kind, in the select "Look" (`xlooks.js`): a number as a large number (left out), a gauge (a thin ring of 240° in the colours of its ranges with a small pointer at the value, the ends of the scale under it) or a bar (name and number in one line, under it a thin line of the ranges with a small mark; both the owner's choice of 2027-01-02, lines 3 px at any size, the value never in the colour of its range; without ranges the line fills up to the value), each with `decimals` 0 to 3, `least` below `most` (0 and 100) and up to 4 `ranges` `{from, colour}`, a value outside stops at the end; on/off as a lamp or a chosen icon with `onColour`, `offColour` (green, grey; also amber, red, blue) and `onWord`, `offWord` (On, Off), the off state dimmed; a text as a text tile. Only the keys of the chosen look are sent; a point of another kind chosen in the editor gets its kind's first look, and a stored look that does not fit says so in the widget. The number, the drawings and the words grow with the widget, by container units, up to a fixed size (a number 32 px, in a bar 20, a word or text 14, a lamp or icon 36, a ring 170 high; owner, 2027-01-02: a maximized dashboard has the text of a half one), an exception to the one size of text below, as it has no `size`; a widget too low shows no label; "This data point is gone." for one that was deleted; a save needs a point). The values are read every 5 s while the widget is in sight, one reading per dashboard (`viewing/dashboards/{id}/points`; the editor, where a widget may not be saved yet, reads the list `points`). Chart (4.5.10.d). No audio stream (owner's decision, 2026-12-18). 40 widgets at
  most. Each kind has a least size (`KINDS` of `dashboard.js`); its text is 13 px whatever its size, but the
  time of a clock and the text of a button, which are Small (13 px), Medium (20) or Large (32) by `size` (owner's decisions,
  2026-12-18). A drag in the editor holds the pointer on the canvas and ends at a release, a cancel or a lost capture. The editor draws every widget as it will show, with live readings, but nothing pressed and no picture loaded again.

##### 4.5.10.d The Chart widget

- It shows 1 to 8 lines: stored data points (numbers, switches and texts; no position) and system statistics, together.
  A data point is a line; a measure of all together is a line, of chosen cameras, recording servers or storages a line
  each. "Look": Line, Steps, Area, Bars; "Time": Last hour, Last day, Last week, Last 30 days, Last year; a label; "Show the legend" (ticked at first;
  `hideLegend`), which leaves the names of the lines off the widget only: the tip at the pointer keeps them. A save
  needs one line. At least 6 × 6 squares.
- Data points are chosen in the one picker; "Add statistics…" opens the menu and the chooser of the Statistics page. A
  line of statistics is named by the measure and, where it is of a kind, of what, in the words of that page.
- The axis is in the measure's unit (bit rates in Mbit/s, used space in GB, recording span in days); the tip says a value
  in the measure's words. Outages or the connection of one thing are a band, on while it is offline or not connected; of
  all together a line of how many are.
- Statistics follow the chart's range, dragged stretch and time bar, and are read as often as their step comes, at most
  every 30 s and at least every 5 minutes. A thing that is switched off or gone has no line. In the Viewing mode a chart
  never calls the administrators' statistics routes.
- A range ends now and names no end to the service. It is read as often as a new step comes, at most every 15 s and at
  least every 5 minutes, while in sight, and a minute after a 429.
- The wheel over a chart zooms in and out around the time at the pointer (no Ctrl: a dashboard does not scroll), from a minute to a
  year and never past now: drawn at once of the values there are (`window` of `chart.js`), read 250 ms after it rests. It may go
  out beyond the chart's own time; coming back to that length from either side ends the zoom, as "Back to live" does.
- A drag reads that stretch finer until "Back to live" or a double click; nothing of it is kept. The editor takes no drag
  and no keys. A drag goes on over a reading that arrives meanwhile.
- With one series and a label there is no legend; else the legend is one line (a widget too low shows none) whose tip lists
  every name. Switches and texts alone have no legend: their rows share the height, each with its name over it (`names` of
  `update`); where a row has less than 30 px the legend stands instead.
- A point that is gone says "This data point is gone." (it passes a save and is left out of the answers); one that is
  not stored and has no values says "“name” is not stored.", for an administrator with the link "Data storage" (not in the editor).

##### 4.5.10.e Pictures of other sites, no web page widget

- **Pictures of other sites** are loaded by the viewer's browser, never by the service (no proxy: that would be a
  call to an address from a request, 0.7), with `referrerpolicy="no-referrer"` and the site's host in a corner. Only `https`;
  never an address of this computer or of the host the page was opened with (checked at the save and again before it is
  drawn). The content security policy allows `img-src` of `https:` and `data:`, no `media-src` beyond the page itself and no `frame-src`.
- **No web page widget** (owner's decision, 2026-12-17): most sites refuse to be framed by another page, a frame inside the
  page needs loosening the content security policy and a sandbox whose edges are easy to get wrong, and a snapshot made on
  the server would run foreign pages on the management server and reach into its network. The documentation says why
  (`viewing/dashboards`).

##### 4.5.10.f Looking back at a dashboard

- A dashboard in a tab of its own with a Chart or Data point widget has the button Look back in its corner; one in a cell
  of a view and the editor have none. The bar stands under the dashboard, which fills what is left above it, and starts at one day
  ending now. The switch Live | Archive stands above the bar while it is open.
- Every chart shows the window of the bar and marks the moment; a press in a chart puts the moment there, a drag or the
  wheel zooms that chart until "Zoom out". Data points show the value at the moment, a dash where nothing is known, and no "since"
  words. Buttons, clocks, alarms, states, inputs and outputs and images stay live and are dimmed.
- A zoom step never moves the moment; a step back or on takes it along. The moment is moved by a drag, a press on the
  track, the arrow keys (Shift: a larger step), Home and End.
- A past window and a stretch dragged in a chart are read once; a window that ends now is read as in live. Data points
  are read 250 ms after the moment rests; while the moment is another than the one they show (a drag), data point
  widgets and the badges of a map are dimmed (`dw-turning`, `mp-turning`).
- Back to live, Escape in the bar or closing the tab forgets the moment and the window.

#### 4.5.11 Alarms in the Viewing mode

**Alarms in the Viewing mode** (`alarms.js`):

- **The cameras always fill the side; the alarms slide up over them as a sheet** (owner's choice, 2026-12-18, option D of
  its drafts; `sideTo` in `view.js`). At the foot of the side a strip (`.vw-strip`, a button) names the newest New alarm
  ("name – source", one line, cut with "…"), its bell in that alarm's priority colour; with no New alarm it is the grey bell
  and "Alarms" alone. **Owner's exception to "no numbers":** the strip carries the number of New alarms the user may see
  (`.vw-count`, hidden at 0), a pill in the colour of the highest priority among them (High red, Medium orange, Low grey),
  always beside the bell, the words in tip and `aria-label` ("Alarms, 3 new, the highest High. The newest: …").
  A press, Enter or Space on the strip, or **Alt+A** anywhere in the Viewing mode (not over a dialog or a menu; AltGr is
  Ctrl+Alt and is left), slides the panel up (`.vw-sheet`, `--t2`, none where less motion is asked for) from under the
  tree's search to the foot, the tree dimmed and inert beneath (a press on it lets the sheet down). Its head (bell, "Alarms",
  the pill) or Alt+A again lets it down, and so does **Escape** while the focus is in the sheet, after a menu, a list's
  selection and a search with text in it had it; the focus goes back to the strip. Opened by a key the focus goes to the
  list, by a press to the head. Open or not is kept in `oxc.view.panel` (`alarms` or nothing).
- **Where Milestone refuses the alarms to this user** (403) there is no strip, no Alt+A and no command of the smart bar for them (`onDenied`), unless an object watch has finds to list; they are asked for again once a minute.
- Panel: search (name, message, source), state filter (Open, New, In progress, On hold, Closed;
  `oxc.alarms.filter`), newest first, **one line per alarm** (owner's decision): state icon (bell New,
  tick In progress, pause On hold, ticked circle Closed) in the priority's colour, name (bold while New),
  time; priority, state and source in tip and `aria-label`. Selection, keys and menu as in the trees
  (Delete does nothing; the menu offers what fits one of the chosen, "Assign to…" (the one picker, "Nobody" on top) and the
  submenu Priority, a bell in the colour of each). A selection change marks rows; the
  list is rebuilt only when its alarms changed. Under the search stand "Acknowledge all" and "Close all…" (owner's wish): for
  everything listed as it is filtered and searched, after a question that says how many.
- **Alarm statistics** (`alarmstats.js`): the chart icon beside the search, the smart bar or `#viewing/alarmstats` opens them in a
  tab of their own (kind `alarmstats`, no cameras, always Live, takes no drops, no place for a wall's cells). A range (kept in
  `oxc.alarms.range`; 366 days at most), the number, CSV, PDF, then columns over the time (hours up to 48 h, days up to 93,
  else months) and bars for cameras, priority and state, all in the accent. A press on a bar lists its alarms in the panel, under
  a chip with its name (press: the panel's own list again), where everything is done to them as to others; a second press lets go.
  Read again every minute while the range moves with the time; what the panel reads anew is taken in at once. An alarm with several cameras counts for each.
- Opening (double press, Enter, Open, the toast, `#viewing/alarm/<id>`) shows the dialog (facts,
  history, comment, the five actions and "Close and next…", small buttons beside the priority and the person it is assigned to; busy until Milestone answered and the list shows it), playing the
  alarm's cameras the user may see **inside the dialog** (four at most, `alarmPictures`: own live views,
  or an own archive session from the moment of the alarm with pause and "From the alarm"). **The dialog never
  touches the operator's grid** (owner's decision); only "Open in the Archive" leaves the dialog for it (owner's wish):
  it closes and the alarm's cameras the user may play back (the first ones, as many as are played at once) open in the
  Archive at the alarm's time, as a link does it (the reason is asked as for a link; no button without such a camera).
  "Close and next…" is the same close with the same question, then the next New alarm below this one in the list as
  filtered and searched; with none the dialog closes and a toast says so. A link that opens the Viewing mode shows the open tab (or what was
  shown last) beside it. During an action the dialog cannot be closed by hand, but another alarm,
  `closeDialogs` and the end of the mode take it down with its pictures. In "At the alarm" a short
  timeline lies under the pictures (`momentTimeline`); "From the alarm" brings its span back. A cell whose picture is more than
  a minute from the time of the clock says "No recording of this moment"; where the clock is taken on without the user by more
  than that (no camera recorded: the service jumps to the next recording) it goes back to where it was and stands.
  A closed alarm can be neither assigned nor given another priority (dialog, menu), as it is not acknowledged, held or closed.
- A new alarm (not the backlog at load) is one toast (kind `alarm`, a bell) "New alarm: <name> – <source>", several "3 new
  alarms" (none for an alarm that has a tile on the alarm view that shows, `quiet`: the wall says it; one it filters out, one without a camera and one that does not fit have their toast), and with the Client Setting "Sound for a new alarm" two short quiet tones at the same moment (once for
  several; once in this browser, whichever of its windows reads the alarm first). Where the browser holds sound back
  (nothing was pressed in the page since it was loaded) nothing is played, then or later, and nothing is said. Read every 5 s while the mode shows and the tab is in sight, once a minute while
  Milestone refuses. An answer overtaken by that of a later reading is dropped (it would undo a change on the screen). A full reading of changes (`more`) reads the open list again and takes it in like
  changes (one toast for new ones, alarms that left go, the closed list re-read while shown).
- **Alerts of Object watch** (`objectalerts.js`; owner: our own, nothing goes to Milestone) are lines of the same list, by time:
  an eye where an alarm has its bell, "Person in Gate" (in an area) or "4 in Yard" (count), bold
  while New; tip "Object watch", camera, watch. They count in the strip with the New alarms (the colour of the pill stays that
  of the alarms). An alert is New or Closed: Acknowledge, Close, "Acknowledge all" and "Close all…" close it, with no reason
  and no comment; assign, priority and hold are not offered. Open and New list the new ones, Closed the closed ones; a list
  of the statistics and alarm views have none. They are listed also while Milestone's alarms cannot be read. Opening one shows
  a dialog: the camera inside it as for an alarm, the small picture of the hit with its box (held until the page is loaded
  again, then a sentence), Camera, Watch, Seen, Time, How sure, State, "Open in the Archive", "Close" and "Close and next"
  (no question, so no "…"). The last 200 are kept per user and browser. The panel adds no toast and no sound for them.

#### 4.5.12 Rules and events

**Rules and events** (`rules.js`, `rulewiz.js`, `alarmdefs.js`, `fields.js`):

##### 4.5.12.a Tree node, lists and strips of rules, files of rules

- A Configuration tree node between Servers and Devices with seven kinds (user-defined, analytics and
  generic events in the folder "Events"; alarm definitions have a siren, never a warning sign); a kind is read when first
  opened and after every change (F5 again). Controls come from Milestone's definitions, never a list of
  ours, except the words of a few keys; **a choice is shown in words** (`choiceWords`). Controls follow
  `may.rules`, `may.alarmDefinitions`, `may.userEvents`, `may.trigger` and `may.management` (time and
  notification profiles, analytics and generic events).
- The list of rules shows each rule as one strip: When (event and sources, or the schedule), If (conditions,
  "Always"), Then (an icon per kind of action and their words), Until (time, event or the end of the
  interval); chips Event, Time interval, Recurring and Off only for what the list has; two lines under 760 px.
  **Group by** (owner's decision, 2026-12-18; a pill button with a menu, between the search icon and ⋯, the choice with a tick, kept
  in `oxc.rules.group`) puts the strips under headings that fold (`details`, a press or Enter / Space on the heading; folded state not
  kept), out of what `GET /api/rules` hands over, nothing read for it: None; How it starts (On an event, In a time interval,
  Recurring); Event group (the words of the event tree, learned from look-aheads; an identifier in words until then; a plug-in's
  group by id is "An event group of a plug-in" until a look-ahead named it); Event (as the strip names it); Source (each source
  of the start event, `nameOf`, "Unknown source" with why as the tip; "External" is no source); Action (the kinds of
  `ACTION_KINDS`, start and stop, a plug-in's action under "Plug-ins": the list has no words of it, unknown under Other);
  Condition (Always, "Within / Outside the time profile “x”", the others in the words of `COND_WORDS`); State (On, Off, and
  "Milestone cannot read or name it" by `namingTrouble` or `unreadable`). A rule stands under each group it has, as a strip of
  its own with its menu; groups in natural order, Always, On and Off first, Other and what a rule lacks ("No source", "Not
  started by an event", "No action") last; rules by name; no counts. The chips and the search filter before grouping. The list
  has no choosing of its own (Ctrl / Shift choose in the tree, which Export follows), so a rule shown twice holds no state of its own.
  The list of alarm definitions is grouped by event group on the right, the chosen one on the left; it shows its trigger event
  and sources first, then Active, Alarm, Time limit and Close, then its related cameras. A press chooses, a
  double press, Enter or Open opens the page.
- A row in the list of any kind has the menu of its tree row (right button, menu key, Shift+F10; `rowMenu`); the strips of
  rules under a time profile have none.
- **A file of rules** (GitHub issue 15): the list of rules has a ⋯ button at the end of its row (after the search icon) with
  Export and, where `may.rules` is not false, Import…; a rule's menu has Export, and several rules chosen in the tree with Ctrl or
  Shift have "Export N rules…" (the ⋯ menu then exports those too). Export downloads "rules <date>.json" at once. Import… opens the
  browser's file choice (JSON, at most 2 MB); the service looks at the file first and a dialog lists every rule with what would
  become of it (New, Replaces, Needs a choice, Unchanged, Not imported with why), each with a tick (owner's decision, 2026-12-18):
  ticked at first and to be changed for New, Replaces and Needs a choice, neither for the others; the `.ak-ask` "Every rule is
  imported switched off. A rule that replaces another switches that one off first." and "Import N rules" (N the ticked rules, off
  at 0). Above the rules, while a ticked rule needs it, "What this system lacks": a row per thing the file names that this system
  does not have (the name the file gives it, or "Unknown camera" and the like; under it its kind and the ticked rules that use it)
  and a button with what takes its place, chosen with the one picker of its kind (`pickLinks`, one choice); the one of the same name
  on this system stands there at first as "<name> (same name)", else "Choose…". A thing of a kind listed under a camera or a video
  wall (presets, patrolling profiles, monitors) is not chosen there. Only the ticked rules are sent, with what was chosen; a rule
  whose thing has nothing in its place is not imported and says so. When every rule sent went in, a toast says "Imported N rules,
  switched off"; else a dialog lists each with its outcome (Created, Changed, Made anew, Unchanged, Not imported, Failed, Not done).
  A row of these lists never shrinks to fit the list (it showed only the middle of its lines: the reason and a cut id, without the name).

##### 4.5.12.b The card of a rule, the wizard, fields and events

- **A rule is shown as a card** like the strip of the list, with room for long names: the blocks When (the
  event by its words, an ONVIF one as the event tree names it with its topic as a grey line, else the event
  group; its sources as chips; or the schedule, or "In a time interval"), If (each condition on a line, or
  "Always"), Then (each action with its icon, words, texts and targets) and Until (none, after a time, an
  event or the end of the interval, then its stop actions). A list of more than eight links shows six and
  "and N more" (the rest in the tip; the owner's exception to counts). Side by side on a wide page, stacked
  with the heads at the left under 900 px. On the rule page each block is a button (Enter, Space) that opens
  the wizard at its step; Save writes the whole rule. A delay is said as time ("After 5 seconds", nothing at
  0; a negative one, as the default rule on motion has for its recording, "From 3 seconds before"); other numbers and switches are left to the wizard; an event the definitions do not offer is named as
  the service says (`events`, 6.17).
- The wizard asks Milestone after each choice what follows (look-ahead); what Milestone stops asking
  while an earlier field is empty is kept aside and comes back. New, or a part, opens one wizard however
  often pressed; a field a step no longer asks holds no step up. "Switch the rule on" starts ticked
  (owner's decision); Finish shows the card (blocks only read: the steps stand above; the name heads it for a new
  rule) and one line of what the actions do, each thing once ("When it runs and when it stops, this rule changes
  what is recorded."), naming a plug-in action as one. A rule without a stop says "No actions when it ends", in the
  step Stop and on the card (the Management Client's "No actions performed on rule end"). Under the text of a log entry
  (`CreateLogEntry`, start and stop) "Add to the text" puts a name where the cursor is (`LOG_VARS`: `$DeviceName$`,
  `$EventName$`, `$TriggerTime$`, `$RuleName$`, as the Management Client's "Add system information" 2026 R2 writes them;
  [U] the one of "Recording server name", so it is not offered).
- What no longer exists (6.17; the page knows it by the type `unknown` and the service's `why`, `isGone`) is not
  ticked by the picker. A field with a list says "…, … (2 that no longer exist are removed on save)"; a single link
  holds up its step ("“Preset” names what no longer exists: choose another."), and a list with nothing else in it is
  asked for as in a new rule. There is no tab for `unknown` (owner's choice).
- The sources of a plug-in event (the look-ahead's definition carries `kinds`, 6.17): "Plug-in items" lists only the
  items of those kinds and "Plug-in kinds" only those kinds, under a line that names them ("Only <kind> items of
  <plug-in> can be the source of this event."). There is no "show all": an item of another kind cannot raise the event.
  One already chosen stays listed, marked in red as "Cannot be the source of this event", to be taken out. A
  definition without `kinds` lists everything.
- The event of a rule and of an alarm definition is chosen in one tree, a folder per event group
  (plug-in groups too), the groups in natural order like their events (owner, 2026-12-28); a folder's events are one look-ahead of that group, read when it is opened or
  when a search reaches it, one group at a time and once while the wizard or page lives; a group without
  events is not shown (owner's wish, 2026-12-28; `noEmpty` of `picker`: the groups are read one after another
  from the opening on, and an empty one leaves the tree when its answer is there); an ONVIF event
  ("VideoSource/ABR (Average bitrate degradation) Falling") stands under the heading of its topic without
  the last part ("Video source / …", `topicOf` in `picker.js`) and is named by the camera's words in the
  brackets with Rising / Falling, the whole name in search and tip; "Add events" on the Events tab of a camera, a device and a hardware
  names and groups its events the same way (owner, 2026-12-24). Everything in a picker's folder is
  sorted naturally. The actions are a tree to tick, by kind.
- The Conditions step shows Always first (on while no other condition holds; switching it on switches the
  others off, which are dimmed meanwhile), then the blocks Time and Failover: a card per condition with its
  icon, name and switch, its fields under it only while it is on (the label of a single link or chips
  field is left out, the card names it). The Schedule step of a recurring rule is the cards Repeats and In
  a day. A condition not in the table goes under Time with a plain icon.
- **The page of a rule says the rule as stored**: the look-ahead runs on a copy, only its definitions
  (and plug-in stop actions) are taken, and it redraws the card only. Where it stops before stored
  start keys (a Management Client rule with an empty event group) a line under the card names those
  parts with Milestone's reason or the empty key (their blocks framed and described by it), and a part's wizard starts from stored values. It
  counts only stored keys that apply (conditions that are on, the event of an event rule, the schedule
  of a recurring rule, keys of chosen actions) and never quotes the generic "parameters missing". Where it
  stops at an empty event group (a plug-in's event, a deleted user-defined event: the conditions and actions
  are then only not reached), only the event block is framed and the line says "Milestone does not offer the
  event of this rule: the rule names no event group. To change the rule here, choose another event first."

##### 4.5.12.c Time profiles, notification profiles, names instead of ids, item pages

- The lists of time profiles, notification profiles and events say who uses each thing: time profiles as a list by
  kind (Calendar, Day length) with the chosen one on the left and the list on the right (what there is of it, then the rules that use it as
  strips with the profile framed, then its alarm definitions); notification profiles as cards (subject with its
  placeholders marked in words, pictures / video clip / text only, recipients, chips of who uses it or "Not used");
  events as rows with chips of rules and alarm definitions, Trigger at the end for user-defined events, built-in ones
  under "Built in". Where the service does not say who uses a thing, nothing is said.
- **Nothing shows an id.** A link is named by the service (`names`); what Milestone cannot name is "Unknown
  camera", "Unknown item", "Unknown source", "Unknown event", with the service's sentence why (`why`) as the
  tip of its chip or line (`tipOf`); the built-in ids are named by the page (`SPECIAL`). A value that is an id
  outside a link (`shown`, a select whose value is no option, chips of a `separator`) goes through
  `valueWords`: the zero id is "None" (Milestone's "not set", such as the `category` of an alarm definition),
  a known one its name, else "Unknown". Sources an alarm definition stores without an event its group offers
  are shown read only.
- **The page of a Calendar time profile** shows, under General, its appointments under the day they
  start on (days gone by dimmed) and its series, each one line of words; "Add appointment" and "Add
  series" are page actions, a row opens its change dialog and has a ⋯ menu (Change…, Remove…). The
  dialog of a change says in `.ak-ask` that the entry is added anew and then the old one removed, and
  every dialog names the rules and alarm definitions that use the profile ("… follows the change at
  once"). Times are shown and typed as the management server's wall clock (6.17), days with
  `momentField({date: true})`, times of a series with `ak-date`. A Sunclock profile's four fields are
  rows of the sheet.
- An item page shows its name (as listed) and no actions from the start, also when the reading fails;
  a late answer after another page opened writes nothing. A delete leads to the list only from the
  deleted one's page. When Milestone cannot read its rules the list says so (`error`), never "No rules".
  Link names learned while signed in go at sign-out (`forgetThings`).

#### 4.5.13 Maps

##### 4.5.13.a Large maps, floor plans, layers and search of a plan

- **Thousands of cameras**: only what is in or near sight (`inSight`, 240 pixels round it) has a marker, a cone or a bubble in the page (`placeMarkers`, `drawCones`, `layout`); the chosen item and the one with the keyboard always have theirs. A marker is looked up in `boxes` and may be missing. A cone is drawn again only when what it is drawn from changed. The limits of a map stand in `api\maps.rs` alone; the editor gets them as `limits` with the list and with a map. Measured in Edge with a graphics card, 1600 × 900, per step of a drag (2026-12-20): a geographic map 10 ms with 1000 cameras and 11 ms with 5000; a floor plan 10 ms with 1000, 17 ms with 2000, 0.4 to 0.7 s with 5000 when 3000 of them are in sight.
- A plan (`floorplan.js`) keeps positions as fractions of its picture (0 to 1) and the cone range as a fraction of its width; a geographic map keeps `x` = longitude, `y` = latitude and the range in metres (the same code draws both; only the ground differs: a picture, a drawing in `drawing.js` or MapLibre in `geomap.js`; a picture is zoomed up to 4 times, a drawing up to 32; a new ground opens at the default view). The layers and the scale of a drawing are part of the map and saved with it; in the Viewing mode each browser may show other layers, by the picture token, so that a new drawing begins anew. The scale is only known once an administrator measured a length (the unit of the file is a proposal, it is often wrong); then there is a scale bar, and the hint of a chosen camera says how far its cone reaches (no number field, section 9). The search box finds the texts of the layers that show once something is typed (`typed`).

##### 4.5.13.b Groups of markers, places of cameras and devices, Smart Map positions

- On a geographic map cameras, links and other items within 56 pixels of each other (one joins a group when it is that near to one member) are gathered into a bubble with their number (`mapmath.clusterPoints`, never from zoom 17 on, never the chosen item); a press on a bubble fits its members; the bubbles are made anew only when their members or their mark change, and after the markers are drawn again the one that had the keyboard has it back.
- The editor has "Add cameras…" (a picker, the cameras are put at the middle of the plan or of what the map shows) as the keyboard's way to place a camera.
- **The place of a camera on a geographic map is Milestone's `gisPoint`** (owner's decision, 2026-12-19): a new geographic map has every enabled camera with a place from the start (as many as a map holds, the rest is said); a camera added later that has one goes there with its view cone, wherever it was dropped, and the whole map comes into view; a save gives Milestone the place of every camera that is new or was moved and the changed parts of every cone that is new or was changed (`camerasToTell`), without a question also where it has another one (owner's word: Save is the question), through `PUT cameras/<id>` (Activity "Camera changed"). A camera without a cone on our map leaves Milestone's as it is; one that gets a cone in the editor starts with Milestone's, where it has one. A cone there is metres long, so from far it is smaller than its marker: its handles are there only where it reaches out of the marker (`coneInReach`), else the hint says to zoom in, as the words of the tick do (owner, 2026-12-20). Microphones, speakers, inputs and outputs (`PLACED`) do as cameras do, through `PUT devices/<kind>/<id>`, but a new map begins with cameras alone; servers, events and plug-in items stand in our map only.
- **The saved positions of a geographic map are the locations of Smart Map**, the same list on every one: a save first asks whether somebody else changed the map meanwhile (then nothing is made), makes a location of each new position (links go to them by its id; one just like it is taken), then saves the map, then writes the changed and the removed ones. What was not shown (more than 5000, or an answer that failed) is never written or deleted; the question before removing one names Smart Map. Above 15 the list behind the button is a dialog with a search. A floor plan keeps its own.
- A map follows a place changed elsewhere: the service puts every camera and device where Milestone has it, with the cone Milestone has if it has one on the map, when a geographic map is read (`maps::where_they_stand`), so an open map shows it when it is opened again; the place in the map counts only where Milestone has none or does not answer. A floor plan has nothing to do with it; several failed requests to the tile server are said once on the map ("The tile server did not answer. Check it under Tile Servers.") and the sentence goes when a tile comes; MapLibre reports no 404 of a tile, so while tiles are asked for `viewing/mapbase` is read again at most once a minute and the map restyled when the entry is another. MapLibre is the ground only: markers, bubbles, cones and panels are our own elements over it, and every address it asks for is the service's (`api/viewing/maptiles`, `mapassets`), built from `viewing/mapbase` (ids, never addresses).

##### 4.5.13.c Tile servers, base map, camera kinds, saved positions, search list, default view

- The **base map** is the user's choice, never the theme's: a button in the left bar, there only when there is more than one, lists the active entry and those with "Users can choose it as base map"; the choice is kept in the browser for every geographic map. "Layer" is kept for what lies over the base map.
- **Camera kinds and icons** (maps plan, 18): a camera is `default` or `ptz` (PTZ dome), each with its drawing; the view cone may have any angle up to 360 for both, and 360 draws a full circle. A link picks its icon from a row of buttons in its panel (a radio group like the area colours): link, building, floor up, floor down, floors, stairs, pin, home, back; none is link. **Other items** are round badges with a neutral ring, green and thicker for an active input or output; a press in the Viewing mode opens the menu of their actions, where there is one.
- **Saved positions** have a button in the left bar (only when there is one) and are found by the search box; what a link opens is chosen in a dialog with a search (`pickDialog`: Back and home, this map with its saved positions, other maps), the positions of another map in a field of their own once it is chosen. A jump on a map (a saved position, a find, a bubble, a link to a place of the same map, "Show everything") puts the place it left on a list of 20, and a Back button in the left bar, there only then, goes back one by one (`leave`, `go`).
- **The search list is the list of what is on the map**: opened without a text it has everything, a line each, grouped by kind, the icon and the name only (the icon has the state of a camera and a link whose map is gone); there is no second list. A press in it, also on its scroll bar, leaves it open. New items go to the free places nearest the middle of what is in sight, several dropped cameras to those round the drop, in rows inside the plan or the visible map (`mapmath.placesInRows`); one camera that is dropped lies exactly where it was let go.
- A plan has a **default view** (`view` of its items: a middle and a zoom; none is the whole plan), set in the editor from what is in sight: it opens with it, keeps it when its room changes, and a link with a place of its own goes before it. There are no zoom buttons but the one back to that view (off while the plan has it; "Show everything" on a geographic map): the wheel zooms a plan towards the pointer and a drag of the empty ground moves it, as on a geographic map; the keys + and - zoom both.
- The markers of a geographic map are hidden until it is drawn. The picture is set and removed with the `modified` of the map, as a save is. Removing an item (button and Delete key), the picture or a tile server asks first (`confirmDialog`). A map saved by an earlier version still loads (the service and `copyOf` read dome as PTZ, fixed and panoramic as default, map and gate as link, floor as floors). A link to a map the viewer may not see shows the lock.

##### 4.5.13.d Data points and moving items on a map

- **Data points** (`points` of the items, at most 50, `{id, point, x, y}`) are added by the plus ("Data point…"), stand as one pill with the value (On or Off, a text cut) and the name, before the value an icon if one is chosen (`icon`, none by default); an on/off one may instead be a lamp or an icon (`look` `lamp` or `icon` with `onColour`, `offColour`, for `icon` also `icon`, chosen in its panel as Badge, Lamp or Icon; no words), a round marker in the colour of its state with the name beside it as other items have; "Show the name" unticked (`hideName: true`) leaves the name off the pill or marker only (the label for screen readers, the card, the panel and the search keep it); they move and are removed like the other items, are gathered into bubbles with them and found by the search box; a deleted one says "This data point is gone.". In the Viewing mode a press or a rest shows name, value and when it was read, nothing more. Their values are read every 5 s while the map shows one and is in sight (`viewing/maps/{id}/points`, in the editor the list `points`).
- **Moving items** (`movers` of the items, geographic maps only, at most 50) are added by the plus ("Moving item…"), which offers only position data points: a round badge with an icon (Pin, Person, Vehicle, Drone, Camera) and the name, standing where the data point says, so never dragged and never gathered into a bubble. Its panel has the data point, the icon, an optional camera, the side of the name, "Show the name" and "Remove from the map". A new position makes the marker glide for a second; a first one, a jump over 300 pixels on the screen and a pan or zoom set it at once, as does reduced motion. Without a value there is no marker (the editor's search list says "no position yet"; the viewer's leaves the item out), a value that is not current mutes it. A press opens the live picture as a camera marker does when it has a camera, else a card with name, position and when it was read. The Viewing mode reads them every second while the map has one and is in sight (`viewing/maps/{id}/points?moving`), the editor with its list every 5 s. A map with nothing else to show brings the first positions into view, unless it was moved meanwhile. No direction; tails and looking back: 4.5.13.f.

##### 4.5.13.e Camera markers, item names, view cones, areas, the Back trail

- **The camera marker** (maps plan, 15): a round badge in the theme's surface colour with the kind's drawing in the text colour, no number (a cluster bubble keeps its count); its ring is the state (ok solid, warning a thicker ring with a second ring, down thicker still with a dashed second ring, so colour is not the only sign; no further sign stands on the marker, by the owner's word). **The name of every item** is the same pill (`.mp-lbl`, `nameEl`), on the right of its marker unless its panel sets `label` to top, left or bottom; a name that would be cut at the edge, or lie on a marker or another name, goes to the other side (where no side was chosen, to any free one), one above or below slides back in, and one with no free side shows only while its item is rested on (`fitLabels`). **The view cone is set by its handles only**, no number fields: the middle of the arc is the range, its end the angle (from 350 on it closes to 360), the dot beyond the direction. The view cone is neutral (the text colour: white on dark, black on light), 10 % opaque, with an outline in the opposite colour under a thin line of its own so that it shows on any picture or basemap; a cone of a camera that is down is dimmer and dashed. All of it is CSS on the theme's variables (`.mp-cam`, `.mp-cone`), nothing hard-coded.
- The column on the right (panel of the chosen item, the hint) shrinks the plan instead of lying over it (class `side`; a geographic map is under it); a plan is fitted whole into the room that is left, centred, and scrolls only when zoomed in (class `pan`); the card over a camera is only its live picture, up to 660 px wide and 60 % of the stage, without name or state (those stand in a small card where there is no picture: a camera that is down, the editor); a press opens the large live picture (`openLive`) at once; the card is put beside the marker where it hides the least of the cone, its still area in the surface colour with the camera drawing until a picture is there. The search box finds cameras, links and (on a geographic map) other maps live, and places only on Enter (`viewing/mapsearch`). `mapmath.js` has no import so that it runs under `node` alone. The page names of the maps never trust a name for a camera: names reach it through `h()` as text.
- **Areas** (decision in 9): stored as `areas` of the item JSON, drawn translucent (fill 20 %, chosen 22 % with a thicker, full outline; outline 1.75 px at 85 %) in a colour of the palette (`mapmath.AREA_COLOURS`, set as the CSS variable `--ac`, never a text of the map) with the name inside, under the cameras and links; the shapes take no pointer (a click is tested in the page with `mapmath.inArea`, the one on top is the last drawn), so a map still pans over an area, except the chosen area's shape in the editor, which moves by dragging. Editor: the plus offers "Draw an area" with Polygon (click corners, a click on the first corner, a double-click or Enter ends, Backspace takes the last corner back), Rectangle and Circle (drag; a map does not pan while one of these is on), Esc cancels the drawing and then the tool; the chosen area has handles (corners, a dot between two corners adds one, a double-click on a corner removes it, a circle's edge), the panel of name and colour (the same side panel as a camera's), arrow keys move it, Delete removes it. Viewing mode: the panel lists the cameras inside with their state and "Open as live grid" (a tab of its own through `openCameras` of `mapview.js`; more than 16 are refused with "A grid shows at most 16 cameras.", not cut; the cameras the user may not read are not on the map they get, so not in the list); with none inside it says "No cameras in this area.". Areas are also found by the search box. A map in a tab keeps its Back trail in the shown object (at most 8, the first one always kept: Home leads there) and loses it with the Viewing mode.

##### 4.5.13.f Tails of moving items and looking back at a map

- A moving item has a Tail in its panel: No tail, 1, 5, 15 minutes or 1 hour (`tail`, 0 when not said; a new one starts
  with 5). It is a line in the text colour under the markers that fades towards its old end and ends under the marker,
  also while the marker glides. An item without a position has none.
- The tracks are read when the map opens (`viewing/maps/{id}/tracks`) and again at Back to live, and live readings add
  to them. A point that is not stored gets a tail from then on. Live readings more than 15 s apart (a hidden tab, a
  refusal) do not join: the tracks are read again. What is older than the longest tail falls off, also before a break.
- A map in a tab of its own with a data point or a moving item has the button Look back among its tools and the time bar
  under it (as 4.5.10.f); one in a cell of a view and the editor have none.
- While the bar is open, badges show the value at the moment, with a dash and a muted look where nothing is known. Moving
  items stand where they were, without gliding; one of which nothing is known then has no marker.
- Every moving item draws the track of the window, whatever its tail, strong up to the moment and faint after it. A
  window longer than a day shows the day that ends at the moment; one that begins more than 30 days ago is cut to what
  is kept.
- In a window of at most a day, a moment moved within the track already read takes no reading for the positions along
  it, so that a drag of the handle plays the movement; a longer window reads the track anew for each moment. Tracks and
  values are read 250 ms after the moment rests; then the item stands where the reading of that moment says, which is
  exact where the track holds only some of its positions.
- Cameras, devices and the rest of the map stay live.

#### 4.5.14 Alarm view

**Alarm view** (`alarmwall.js`, `alarmviews.js`, `api\alarmviews.rs`; contract in 2.5; owner's decisions in 9):

- **Configuration**: under Visuals beside Dashboards and Maps, administrators only: the list as cards, a page per view that is a
  form (Name, Who sees it, Order, New alarms, Largest grid, Alarm definitions: All or Chosen ones by the one picker), the save
  bar; New, Rename (F2), Delete (Delete key, a question). There is no copy.
- **Viewing**: the heading Visuals lists the alarm views the user sees. A press opens a tab of its own
  (kind `alarmview`, always Live, takes no drops, kept with the tabs, `#viewing/alarmview/<id>`); the smart bar lists them. The
  wall reads the view every 30 s: new settings apply at once, and a view that is gone or no longer shared is said in a toast and
  its tab closed.
- **Alarms** come from the alarm centre of the Viewing mode (`alarms.watch`): the wall never reads the alarm list itself (20 and
  30 a minute). A tile is an open alarm of the view's definitions with a camera the user sees; the others with no camera are
  not on the wall, and no line counts the open ones (owner, 2026-12-24); a line over the wall says only that not all alarms
  were read ("Only the newest alarms are here"). A reading that failed is said (a bar, or the empty wall) and never looks like "No open alarms".
- **Grid**: 1, 2×2 (2 to 4), 3×3 (to 9), 4×4 (to 16), 5×5 (to 25), never beyond the view's largest; the tiles lie edge to edge as the cells of a view do (a thin line between them, no padding round the wall, no rounding of their own; owner, 2026-12-24); what does not fit is said in a
  bar with "Open the list". **Order** `free`: nobody's (New or not assigned), mine, others', on hold, inside each High first then
  newest; `priority`: priority, then that; `newest`: time alone.
- **Calm** (`placing`): while a tile is selected, the pointer is on the wall, an action is being sent or a dialog or menu is open,
  and 5 s after, no tile changes its place among the others: a new alarm takes a free square, and without one the grid grows by itself up to
  the view's largest (no bar to press: owner, 2026-12-24), the square of a closed one is free at once (owner, 2026-12-24). All of it is `arrange` (pure).
- **Tile**: the picture fills it; priority as a word in its colour and the name, with who has it below them, lie over its top left on a dark fade (owner's
  wish: no coloured edge, no line of its own). **All there is to press is one bar at the top right** (owner's choice of three drafts, 2026-12-24; the foot of
  the picture stays free, because the switch of the modes floats over it): the time of the alarm with its age ("22:07:45 · 8 min"), the alarm's next camera
  ("1 / N", `turned`, forgotten with the tile), PTZ control and Presets, the actions; on a narrow tile the bar goes below the name. **The picture** is a still of the moment, kept (of a failure only "you may not" and
  "nothing recorded" are kept, anything else is asked again every minute). It is live, without a badge (owner, 2026-12-24) and without a limit of our own, for the
  selected tile, for every alarm the user has, In progress or On hold, and for a tile that has no still, until one comes (owner, 2026-12-24). Words say why
  there is no picture only where the camera has no live picture either. **A live picture is zoomed as in a cell of the Viewing mode** (`zoomer`: wheel, drag, rectangle, Esc; its badge at the foot left; a still is never zoomed),
  the name of the shown camera at the foot left, of a still too, always or on hover as the Client Setting "Camera name" says,
  and **the camera of the selected tile is moved** by the layer and the presets of a cell (`ptzLayer`, `presetMenu`; shown by `move` and `preset` of the camera;
  the layer ends with the selection or another camera, and its keys are the camera's). The buttons are round icons (tooltip and `aria-label`), the next step in the
  accent. Somebody else's is dimmed and offers Take over (asks first) and More. Nobody's offers Accept, Clear and More: Hold (button, H, "Hold with a comment…") is there once the alarm is the user's (owner, 2026-12-24). At 5×5 the buttons are on the selected tile only.
- **Actions** are the alarm centre's own (`send`, the close with its question, the assign picker). Offered are what the state
  allows; whether the user may, Milestone decides (as in the panel), and Give back of an alarm that is not the user's is offered to
  administrators only, as the service takes it.
- **Keys**: arrows move the selection, Enter opens the alarm's dialog (double press too), `A` accept, `H` hold, `R` resume, `G`
  give back, `C` clear, Escape shows the whole picture of a zoomed tile and then deselects, the menu key opens More; only with the focus on the wall or nowhere, never over a dialog,
  a menu or a field.

#### 4.5.15 XRules (the service's side)

**XRules** is a rule engine of nodes and wires, for administrators. The model, its checks and what a rule
remembers are `xrules.rs` (its comments say what each node does); running it is `xengine.rs` (2.2, 2.6). Data
points are values the service keeps (`points.rs`): a number, on or off (`switch`), a text, or an object of a built-in type (a position).

##### 4.5.15.a Saving, "Time" nodes, events and the clock

- A rule is saved whole; saving forgets what it remembered and what waited, but for when its "Time" nodes last
  struck: one that is new, changed or in a rule that was off counts as struck in this minute, so saving never fires
  at once. Ids are kept as lower-case hyphenated text.
- A "Time" node runs every 1 to 1440 minutes (`every`), every 3 to 59 seconds (`seconds`) or at a time of day (`at`),
  exactly one of the three. Seconds count from each save of the rule (also its switching on) and each start of the
  service, then from each strike; a clock set back moves the count with it; nothing is made up for. Nothing of them is
  kept in the settings. Where seconds reach an action with no condition, "Once in" or "Quiet for" between, the node
  on the canvas says "Nothing holds its action back" (`unpaced` in `xcheck.js`); it is a hint, Save takes the rule.
- "Time" nodes go by the local clock: a time of day strikes twice where the clocks go back over it, and not at all
  in the hour that is skipped (deliberate). The minute of the last strike of any is kept in the settings
  (`xrulesStruck`): a start within it counts all of them as struck.
- **One event** (an event, message, packet, strike, press or point change, however many nodes it fires) newly fills at
  most one input of an "All within" or "In order", and does not begin the round after the one it completed. "All
  within": an input seen already is refreshed, and the event may still fill one other; where two could take it, the
  first by slot does. "In order": the input expected next wins whichever arrives first; what the event set back before
  it got there is taken back, and its other arrivals are ignored, not "out of order". An event that comes out of a
  "Wait" is still the one it began as.
- A clock set back by more than 5 s moves what a rule remembers ("Once in", waits, the limit of a minute, inputs)
  back with it.
- A rule that is on is refused when what it raises comes back to it over other rules that are on ("trigger each
  other"). Known limit: what an output sets off at Milestone is not followed; the only brake on such a loop is the
  60 runs a minute, and none where the actions come only after a "Wait" or "Quiet for". So are two data points of the same register or topic, and the same broker behind two connectors.

##### 4.5.15.b Nodes: Data point, certificates, Quiet for, sounds, Record a camera, Button

- The action "Data point" (`point`) has an `op`: `up`, `down`, `set` with `value` for a number; `on`, `off`,
  `toggle` for a switch; `set` with `text` for a text, which takes the places below. In place of `value` or
  `text`, `set` may name a picked value in `from`, for a point of any kind: a number takes a finite number
  with a decimal point, a switch `on`/`true`/`1` or `off`/`false`/`0` (case ignored), a text the value;
  otherwise, and where the value is missing, the action fails with a sentence. "Compare" has an `is`: `above`, `below`, `equal`,
  `atleast`, `atmost` with `value`; `on`, `off`; `exactly` with `text` (the whole text, case counts). It names a
  data point (`point`) or a picked value (`pick`): a picked value takes the number relations (not a number or
  missing: false), `exactly` and `missing`, is judged for the run that carries it, and the canvas shows no state
  for it. A rule that is on is refused when `pick` or `from` names a value none of its hook nodes picks. A text is
  at most 200 characters on one line, its ends trimmed. A node keeps only what its `op` or `is` goes by. On a data point that holds an object (a position) the only `op` is `set`, with `fields`: one input per field in the type's order, each exactly one of `{"from": <picked value>}`, `{"point": <id of a number data point>}` and `{"value": <number>}`, with no `value`, `text` or `from` of the node. An input `{}` is kept in a rule that is off; switching it on says `"<node>" needs an input for each field.` A run writes all fields or none: a picked value that is missing or no number, a data point that is gone, not `good` or no number, and a value outside the limits fail the action with a sentence that names the field. "Compare" and "Data point changes" refuse such a point, and a `{point:Name}` that names one is taken by the save and refuses the action at the run, both with `“<name>” is a position. It is shown on a geographic map as a moving item.` A save
  is refused when they do not fit the kind of a point that exists; should a stored rule not fit all the same,
  the action fails in the run log and "Compare" is not known.
- **"A certificate ends"** (`certificates`, `within` 1 to 365 days, 30 when left out; owner) is a condition of "Only
  if". True when an address of Certificate Status, or OpenXClient's own certificate (read from its file where the page is served encrypted; its line has no address), has a certificate that ends
  within the days, is over or could not be read; one without encryption never counts. A condition waits for nothing:
  the hub reads the certificates with the service account (`follow_certificates`, `certificates::read`), only while a
  rule that is on has the node: at once when the first one is on, then hourly, again after 10 s while not connected;
  with the last one off the reading is dropped. Before the first reading it is not known, and the run says so. Passing
  it hands the run two values: `certificates`, a line `<names> (<address>): ends in 12 days | ended 3 days ago | could
  not be read` each, over ones first, and `certificateDays`, the least days (0 or less: over; `unknown`: none could be
  read). Of several such conditions of one "Only if" the largest `within` gives them; they replace values of the same
  name. The list has several lines and may be longer than a picked value that arrives, so a data point's text does not
  take more than one short line of it. A condition of a later "Only if" can ask about both.
- **"Quiet for"** (`quiet`, `for` 1 to 86400 s) is a debounce: it holds one event, a new one takes its place and starts
  the time over, and the last goes on with its picked values. It uses what "Wait" uses (`Waits`, the 100 of a rule, its
  live status); `Run::replaced` tells the hub which waits are gone. An event that gave way writes no row.
- **"Play a sound"** (`playsound`: `sound`, the id of a stored sound, and `speakers`, 1 to 16 ids without a double;
  `xsounds.rs`) plays the sound on the speakers with the service account. A rule that is on is not saved while its sound
  no longer exists, and a sound a rule names is not deleted. The action answers once every recording server took the
  sound or refused; the sound plays on after it. All took it: "Bell on 2 speakers". A speaker that is disabled, cannot be
  read or is busy is **skipped, never waited for** (owner's decision), the others play, and the action fails with the
  first reason ("1 of 2 speakers: …"). A fifth sound at once fails with "Too many sounds are playing at once". Its words
  on the canvas: "Play Bell on Gate speaker", "… on 3 speakers". Activity: "Sound played" (`<sound> on <speakers>`),
  entered as a device write is.
- **Sounds** (`xsounds.js`, `xrules/sounds`, in the tree beside Data points and Connectors): a table with play (one at a
  time, ended in `stop()`), rename and the red bin. "Add sound…" opens the chooser of the computer first, then asks for
  the name; the browser decodes the file (any format it plays), the page mixes it to one channel of 8000 samples a second
  and uploads the samples. A file over 50 MB, one the browser cannot read and one longer than the limit are refused with
  a sentence before anything is sent. With 50 sounds "Add sound…" is disabled and its tip says why. The select of the
  node offers "Add sound…" too.
- **"Record a camera"** (`record`: `camera`, `on`, `for` 1 to 86400 s only with `on`; `xrecord.rs`) is Milestone's
  manual recording (6.5). With `for` the service sends the stop itself: the end is kept in the settings
  (`xrulesRecordings`) before the start is sent, so a restart, a save or switching the rule off leaves no camera
  recording; a stop that fails is sent again every 15 s; after 40 tries one failed Activity entry and one log line,
  then every 5 minutes, given up 24 hours after the end was due. Starts and stops of one camera take turns. A later
  run moves the end only later (where stops were failing, to its own end); a start without `for` takes it away; a
  stop ends all. A manual recording that no rule began for a while is found with
  `IsManualRecording` before the start and left alone (the action is ok and says so). The answer names the camera's own limit when that
  is shorter. A disabled camera, and a start on one whose recording is off, are refused before anything is sent.
- **`button`, "Button"** (starts a rule, as an event; no parameters but the node's label, nothing required): pressed by
  an administrator on the page. A press is a real run of the stored rule, not a test: the rule is on, the run is counted
  by the limit of a minute (one that limit drops without a row is refused to who pressed), it waits, stops and writes its
  row as any run. `{event}` is "Button", `{source}` the node's label, else "Button"; `{eventId}`, `{sourceId}` and
  `{sourceType}` are empty. It does not show among the events that come in. A test by hand takes it as any start node.

##### 4.5.15.c Runs, actions, tests and the run log

- One row of the run log per run that reached an action ("Ran: 3 actions ok", "Ran, 1 of 3 failed: <first
  sentence>") or was stopped ("Once in", "Only if", "In order", a full "Wait"; more than 60 runs in a minute: "Paused for a minute: …"). A
  run that only waits for more, or is put into a "Wait" or "Quiet for", writes none; a test by hand always writes one. Of the
  stopped runs a rule writes at most one row in 10 s for each node; the next one says how many were left out.
  Tests and actions run by hand are not counted by the limit of a minute, nor stopped by it. Nor is a run that comes
  out of a "Wait" or "Quiet for" (owner, 2026-12-30: the "off" after a wait is not lost with the flood that armed it). A
  run that leaves its event at a "Wait" is counted as one that reaches an action is, once for both, and one too many
  leaves nothing there (`Live::settle`): a "Wait" acts later once for each event. A "Quiet for" holds one event at a
  time and is free.
- The run log keeps the newest 200 rows of each rule (`LOG_KEPT_OF_A_RULE`), and 40,000 of all together (`LOG_KEPT`:
  200 rules of 200; only rows of deleted rules fill it beyond that, the oldest go first).
- A row's `detail` is `passed`, `stops`, `actions`, `values` where the run carried picked ones, and `cause`, what
  started it: `{kind, at}` (`at`: the time of what started it, ms), `kind` `event`, `hook`, `button`, `point`, `mqtt`, `health`, `time`
  (the clock) or `test` (a test or "Run now"). An event adds `id` (its own), `event` (the id of its type), `sourceKind`
  and `source` (the id of its source): ids only, the page names them as it names those of the feed. A `hook` has
  `source` (the node's label, else the rule's name) and `id`, a `button` run `source` (the label) and a `point` run `source` (the name it is shown by). Each
  word is cut to 100 characters; nothing of a request and no picked value. After "All within" and "In order" it is the
  event that completed them, after a "Wait" the one that waited. A row without `cause` shows none.
- Runs of one rule are carried out one after another in the order they came (by hand too), runs of 32 rules at once.
  At most 64 of a rule wait ("Not carried out: 64 runs of this rule wait already"), and one that waited over 60 s is
  not carried out ("Not carried out: it waited longer than 60 s").
- Actions run one after another with the service account, never with a user's login. Before each one the rule must
  still be on and unchanged, or it is not carried out (what was asked for by hand is). The name of what an action
  acts on is read in 3 s of its own; the write has 15 s. "Nothing was sent" is said only when nothing was.
- A test without acting runs on a copy of what the rule remembers: it changes nothing, carries nothing out, and
  puts nothing into a "Wait" (its row says where it would wait). A test with acting is as an event is. A rule that
  is off finishes the waits of such a test; its "Time" nodes do not strike. An action of one node can be run by itself.
- Clearing the run log takes away every row, of all rules, also the rows that wait to be written; a run that is being
  carried out writes its row afterwards. Open pages are told.
- An XVideo-Wall entry of an earlier version becomes a rule with the same id at the start: "Event" wired to
  "XVideo-Wall"; one that the check does not take as complete is tidied and switched off.

##### 4.5.15.d HTTP nodes, places in texts and secrets

Two kinds speak HTTP (`xhttp.rs`; owner's wish: to start something when somebody sends something, and to send):

- **`http`, "Send HTTP request"** (an action): `method` `GET` or `POST`, `url` (http or https, 2000 characters,
  the server written out), up to 10 `headers` `{name, value}` (not `Host`, `Content-Length`, `Transfer-Encoding`,
  `Connection`, `Content-Type`, nor the header of the sign-in), for a POST a `body` (8 KB) and `content`
  (`json`, `text`, `form`, `xml`), `auth` (`none`, `basic`, `digest`, `bearer`, `apikey`) with `user` or `name`
  (the header of the key), `anyCertificate`, `secret` (`query` is refused). In the address, the header values and the body `{rule}`,
  `{time}`, `{event}`, `{source}`, `{eventId}`, `{sourceId}`, `{sourceType}`, `{point:Name}` (the value of the
  data point of exactly that name; empty when there is none) and `{<name>}` of every value the rule picks
  are filled, once, each escaped for
  where it stands (`xhttp::escaped`: percent-encoded in an address and a form, `%XX` for what is no printable ASCII
  in a header, escaped in JSON and XML; a value of dots only never leaves its folder of an address). Event and
  source names are asked of Milestone only where there is a place for them. Sent once, 10 s for the whole, no
  redirect; a digest challenge is answered once (MD5 or SHA-256, their `-sess` forms too; SHA-256 where the server
  offers both, also in one header line; `algorithm` said back as it came). Of the answer 64 KB are read and thrown
  away, for 1 s at most after its head: the status stands whether the rest came or not. The row of the run
  log says "Sent, answered 200", "The server answered 404" or a sentence without the address; "The server gave no
  valid answer. The request may have arrived all the same" for a connection closed without an answer or an answer
  that is no HTTP. No Activity entry (nothing at Milestone changes).
- **`hook`, "HTTP request arrives"** (starts a rule, as an event): `key` (32 hex digits made by the service at
  the save; a page cannot choose it, and `"new"` asks for another), `auth` (those above and `query`) with `user`
  or `name`, `secret`. The feed shows it as `{"event":"http","sourceKind":"hook","sourceId":"<label or rule>"}`, with an `id`
  of its own that the row of the run names too. A request for a rule saved or switched off between the look-up of its
  address and its arrival runs nothing (it is answered 204 all the same).
  **`picks`**: up to 8 `{name, from, path}`. `name`: a letter, then letters, digits, `_`, at most 24, unique in
  the node, none of the seven places above nor `point`. `from`: `json` (`path` into the body, `sensors.temp`,
  `items[0].id`: 200 characters, 16 steps), `field` (a query parameter, else a field of a form body; `path` its
  name, 100; the name of the key of `auth: query` is refused), `text` (the whole body, trimmed; `path` empty). A value is one
  line of at most 200 characters (control characters, bidi controls, zero-width characters, U+FFFE and U+FFFF
  become spaces, longer is cut); a JSON string, number or
  true/false, anything else is missing, as is a body that is not UTF-8. A row without name and path is dropped.
  A body is read for a GET as for a POST (413, 408; nothing runs). After "All within" and "In order" the values
  are those of the event that completed it. In a JSON body a place belongs inside quotes: unquoted, whoever
  sends the value shapes the structure. Only the picked values go on with the
  run and with what waits; the body and the query are kept nowhere. A test by hand has every value missing. The
  row of the run log has `detail.values`: `["name = value"]`, a value cut to 60 characters, `missing`, 400
  characters in all. Picked values are never written to the log of the service or to Activity (a bookmark's entry
  keeps their places as written, and those of data points). One exception: a text data point changed by hand
  writes its earlier text into Activity, which may be a picked value.
- **Places** also fill the headline of "Bookmark" (one line, cut to 100; empty afterwards: not carried out) and
  the `text` of "Data point" `set`. An `http` action, a bookmark or such a text that names a picked value the run
  does not have (also one started by another event, or by hand) is not carried out and says
  "“<name>” is missing in what arrived"; a value that is there and empty is not missing, and `{point:Name}` of no
  point is empty. A body that is not sent (GET) does not count.
- **A `secret`** is `{"value":"…"}` from a page that sets one and `{"set":true}` in every answer. It is stored as
  `{"sealed":"…"}` (`win::protect`). A save without a value keeps the stored one of the node with that id;
  changing the server of the address or the way to sign in of an `http` node, or accepting any certificate, asks
  for it again. A copy of a rule
  has none, and new addresses.

##### 4.5.15.e Connectors: fields, off, state and their own data points

**Connectors** (`connectors.rs`, `api\connectors.rs`; owner's decision, 2026-12-29): a connection rules use, made once
and named by the nodes with its id (`connector`, `""` while none is chosen).

- `{id, name, enabled, modified, kind, …}`, the fields of the kind beside the others; `modbus` has `host` (a name or an
  IP address, no port) and `port` (502); `mqtt` those two (1883, 8883 with `tls`), `tls`, `anyCertificate` (only with
  `tls`), `user` (empty: no sign-in), `secret` (as that of an HTTP node) and `statusTopic`. `name`: 1 to 60 characters, unique without regard to case. The kind is chosen
  when made. At most 32 of a kind.
- `snmp` (a device, SNMP 1 or 2c, 4.5.15.m, 5.19) has `host`, `port` (UDP, 161), `version` (`"1"` or `"2c"`, `2c` when
  none is said), `secret` (the community: kept and shown as a password, 1 to 64 characters, required; asked for again,
  400, when host or port change) and `trapPort` (the UDP port its traps are taken at, 1 to 65535; `null` or left out when
  made: none; left out of a change: as it is).
- A rule that is on is refused at save when it names one that is gone or of another kind; one that is off is allowed
  (the node says so). One that any rule names, or whose data point any rule uses, on or off, is not deleted; its data points go with it, and the
  answer and Activity name the dashboards and maps that showed them.
- The password of a broker is asked for again (400) when host, port or user change, `tls` goes off or `anyCertificate` on;
  that of a mail server when host, port or user change, encryption is taken away (`security` to `none`) or `anyCertificate` goes on.
- `email` (a mail server, `xmail.rs`, 5.16) has `host`, `port` (587 with `security` `starttls`, 465 with `tls`, 25 with `none`; `starttls` when none
  is said), `anyCertificate` (not with `none`), `user`, `secret`, `from` (an email address), `fromName` (100 characters on one line) and
  `perHour` (1 to 1000, 60). It has no data points but "Connected" and "Last error" (400 elsewhere). Its `test` connects, signs in and quits,
  and unlike the others counts for its state (a mail server may otherwise not be used for days). `POST /api/connectors/{id}/mail` `{to}` sends a
  test email: it counts for the hourly limit, Activity says "Test email sent", also when it failed; 409 for another kind or one that is off.
- **Off**: its nodes are not read, an action fails before anything is sent, both with "The connector “<name>” is off".
  A change of host or port, or a switch, makes its nodes forget what they read; a new name alone does not. An MQTT connection stays unless its broker or sign-in changed.
- **State** is what the last real exchange said, by unit, for the units its data points read (a Modbus device nothing is read from: whether it takes a connection, as unit 0; so has a broker) (one that fails goes before
  one that works); an exception answer counts as reached. In memory, forgotten by a change. A test does not count.
- **Two data points of its own** (`points.rs` `Source`, `What`), made with it or at the start for one that has none:
  - "Connected" (a switch). On after a real answer (of a device also a no; a CONNACK that takes the sign-in); off after three failures
    in a row (`FAILED_TIMES`), after a refused sign-in at once. Of a broker that
    drops each connection right after the CONNACK the third in a row counts no more: it goes off and stays off, and the
    trouble goes on, until a connection has held for 30 s (`Pace::healthy`). A silent unit does not count while another unit of the gateway
    answers; not reaching the gateway always does. What a unit of a device said counts for every connector that is on with
    values of that host, port and unit. Switched off by hand it is off, without an event; on again or edited it is
    not current until the next result.
  - "Last error" (a text): `Read “<data point>”: <why>`, also `Write`, `Listen` (the topic), `Send` (the node); of connecting the sentence alone. It is empty again, without an event, when nothing
    of the connector fails any more (owner, 2026-12-30): a failed write or send counts until that node works, or its rule is changed or deleted; `errors` keeps what was. The same trouble that goes on is told once (`trouble`, `went_well`, by node or topic), so
    a rule it starts, which fails the same way, ends.
  - The 20 newest of each connector are in `errors` of `GET /api/connectors`, in memory. No value, payload or password is in any of it.

##### 4.5.15.f Data points with a source and MQTT topic values

**Data points with a source** (`points.rs`): a point without `source` is internal: rules and people write it. One with
`source` `{connector, what}` (`connected`, `error`, `value`) is written by the service only (409 for a change or deletion by `/api/points`; refused as the point of a "Data
point" action, but for a `value` that is `writable` or has `to`) and shown everywhere as `<connector> / <name>` (`shown`; in the dialogs of nodes and where one is chosen with the kind of the connector, `Meter (Modbus) / Power`, `pointWords`), also in `{point:…}`.

- `state`: `waiting` (never read), `good`, `old` (its value is not current, `since` then). "Compare" does not know one that is
  not `good`: "Only if" stops there and says so. A place takes the last value of an old one; one never read refuses the action.
- Every change is an event of the hub (`Happened`: `Value`, `Lost`, `Back`). Nothing is told of a point with a source until it was good
  once since the start, the last edit or switching on of its connector. Setting the same value is no change, but a new trouble in the words of the one before is one of "Last error".
- **`changed`, "Data point changes"** (starts a rule, as an event): `point`, `on` (`value`, `on` and `off` of a switch, `lost` and `back` of a point
  with a source; else refused at save), `name` (of the value it gives, `value`; of `lost` the last one). `{event}` is "Data point changed",
  `{source}` the shown name. A test by hand carries the present value. A rule that writes the point it waits for is refused, and over several rules it counts in
  the check for rules that trigger each other.

**A value of an MQTT topic is a data point of the broker's connector** (`xmqtt.rs` `Topic`), with `mqtt`: `topic` (one, without `+` and `#`), `qos`
(0 or 1), `path` (a JSON path as a pick's; empty: the whole message) and `stale` (minutes without a value after which it is `old`; 0: never, at most
10080). Its kind is chosen when it is made; a message becomes the value as a picked one does. It counts in the 500 of the Modbus ones. One that holds a position has `paths`, one JSON path per field (latitude, longitude), in place of `path`, and no `to`: it is only read. A message sets it only with every field there, a number and within its limits; else nothing changes. A Modbus or OPC UA point holds no object. A point never changes to or from an object kind ("A data point does not change to or from a position. Make a new one."): what shows it is made for what it holds.
What a kind has no use for is reset (`fit`): `factor` (a number is what the message says times it; not 0, 1), `on` and `off` (the words for on and off, at most 40
characters, case ignored; one that is set stands in place of the usual ones, so `0` can be on) and, for every kind, `to` (the topic a change is sent to; empty: only read).

- Heard while the connector is on, whether a rule uses it or not; its topic is subscribed with those of the nodes. A new or changed one whose topic is covered
  by a subscription that is there has that one sent again, so that a kept message comes. So have all of them when the connector
  was switched, or changed in more than its name, on a connection that stays.
- **Writing**: the "Data point" action on one with `to` (else refused at save), over the held connection as "Send MQTT message", with the point's QoS and not retained: a number divided by
  `factor`, the word for on or off (`on`, `off` when empty), the text; the value alone, also where `path` is set. The point is not set by us: the device says on `topic` what became of it. `up`, `down` and
  `toggle` go on from the value heard last, so two quick ones may send the same, and are refused while it is not `good`. The row says "Sent: 21.5" or "Sent and confirmed: on".
  Activity: "MQTT written", entered as "Modbus written" is. "Send to" offers (`sendTopics`) the command topics the last "Find topics" heard that share a level, the usual one (`…/state` → `…/set`, `stat/…` → `cmnd/…`, Shelly `…/command`, else `…/set`) and the same topic.
  For the check of rules that never end it sends to `to`; a `to` or a topic changed later is not checked against the rules there are. A point that a rule changes stays writable (409, `writes_point`), of Modbus too.
- A number beyond ±1e12 is refused ("The number is too large"), as a message of another kind; so is one a Modbus register gives
  with its factor.
- **A kept (retained) message fills it, but its value is no event**; that an `old` one is current again is. One that comes again because another point asked for its topic is passed over by a point that
  got a value since its own topic was asked for (`Following::filled`): it may be older. Known limit: with a broker that loses each connection right away a value is current and `old` in turns, with an event each time.
- A message of another kind is a trouble of the point ("The message is not a number") and leaves value and state. So is a JSON message without the path, but only until
  the first value came: many devices send only what changed.
- When "Connected" goes off all of them are `old`; a short break changes nothing. Each is good again with its next message.
- A rule that sends to the topic (without places) of a point it waits for is refused, and it counts in the check for rules that trigger each other. Checked when a
  rule is saved, not when a point is.

##### 4.5.15.g MQTT and email nodes and their connections

Two kinds speak MQTT 3.1.1 (`xmqtt.rs`, 5.14):

- **`mqtt`, "MQTT message arrives"** (starts a rule, as an event): `connector`, `topic` (1 to 300 characters, `+` and `#`,
  not `$share`), `qos` (0 or 1), `picks` (as a hook's, `from` `json`, `text` or `topic`: a level by its number from 1,
  the whole topic without one). At most 200 in rules that are on. **A kept (retained) message starts nothing**: it comes
  at every connect. A run has `{event}` "MQTT message" and `{source}` the node's label, else the rule's name; the feed
  shows it (`sourceKind` `mqtt`), once for each node.
- **`mqttSend`, "Send MQTT message"** (an action): `connector`, `topic` and `body` (8 KB) with places, `qos`, `retain`,
  `content` (`text` or `json`: how values are escaped). In a topic `+`, `#`, `/` and control characters of a value become
  `_`; a place that is empty there fails. Sent once: "Sent", with `qos` 1 "Sent and confirmed" after the PUBACK. No
  Activity entry, as for an HTTP request.
- **One connection a connector, held open** while the connector is on, also when no rule uses it, so that "Connected" is known (`follow_broker`);
  clean session, keep alive 30 s, client id `openxclient-` and 8 hex of the connector's id. What rules are on is looked at
  every second: topics are subscribed and unsubscribed on the open connection; one that another covers is not
  subscribed beside it (a broker may send a message once a subscription), so topics that overlap only in part may start a
  rule twice. A topic that is subscribed and comes to be covered stays so until the broker took the wider one; a filter the
  broker refused covers nothing, so what it would cover is asked for by itself, and is asked for again only after a
  reconnect or when the connector or the wanted topics change. It is made anew after 1, 2, 5, 10, then 30 s, after a refused sign-in 60 s. Without it a message is not
  sent and not kept; "Test" uses a connection of its own. After the connector was changed, and before the connection is
  ended, its messages start nothing and nothing is sent over it (refused with a sentence).
- `statusTopic`: `online` after connecting, `offline` before an ordered end and as last will, both retained.
- 10 s for connecting, a write and a sending; a ping after 20 s without sending or without receiving, broken 10 s later without
  a byte (sending does not prolong that).
- A `mqttSend` with a topic without places that an `mqtt` node of the same connector hears counts in the check for rules
  that trigger each other, as an event does.

One kind sends email (`xmail.rs`, 5.16):

- **`email`, "Send email"** (an action): `connector`, `to` (at most 20 addresses, dropped twice without regard to case), `subject` (200 characters,
  one line), `body` (8 KB), `cameras` (at most 4: camera ids, or `event` for the camera of the event). A rule that is on needs a connector of kind
  `email`; it lacks something without connector, recipient or subject. Places are filled in subject and body only, never in a recipient, as
  written (`Escape::Plain`); a filled subject has no control characters, is cut to 200 and refused when empty.
- **The camera of the event** is the source of the event when it is a camera; of a microphone, speaker, metadata device, input or output, and of
  "Metadata arrives", the first camera it is related to (6.12). Where there is none the email says so in place of the picture ("The event
  came from no camera", by hand "This was a test, no event came"). One that is also chosen by name is there once.
- **Pictures** are one live JPEG each, fetched at the same time within 8 s (`live.rs` `still`). A camera with a privacy mask, a disabled one and one
  without a picture have the sentence in place of the picture; the email goes out all the same.
- **The limit** is the connector's `perHour` over a sliding hour and all rules, in memory, counted when a sending begins and before the pictures
  are fetched; over it the action fails and the connector's errors say so. One that did not reach the server, or was stopped because the
  connector was switched off or changed while the pictures were fetched, gives its place back.
- **Emails come after the other actions of a run** (`emails_last`), so that an output does not wait for a mail server that hangs. A later run of
  the same rule does wait.
- **A recipient the server refuses** does not keep the email from the others: the row says "Sent to 1 recipient. Refused by the mail server:
  recipient 2 of 2 (550 …)", by place and without the address, and the connector's errors have it. Only when all are refused the action fails.
- Sent once, never a second time by itself. The row says "Sent to 2 recipients, 3 pictures" or "Sent to 1 recipient, 1 of 2 pictures: <first why>",
  else why not; "The mail server did not confirm in time. It may have been sent all the same" once the message was on its way. No Activity
  entry. "Connected" and "Last error" follow each sending.

##### 4.5.15.h Modbus TCP values: reading, writing, frames

**A value of a Modbus TCP device is a data point of its connector** (`source.what` `value`, `points.rs` `add_read_point`; `xmodbus.rs`, 5.13), with
`modbus` (`Register`): `unit` (0 to 255, 1), `table` (`coil`, `input` (discrete input), `holding`, `inputRegister`), `address`
(0 to 65535 as sent on the wire, zero-based), of registers `type` (`uint16`, `int16`, `uint32`, `int32`, `float32`), `order` of
the two words of a 32-bit value (`high` first, or `low`) and `factor` (finite, not 0; the number read is multiplied with
it), `every` (1 to 3600 s, 5) and `writable` (of a coil or a holding register). Bits are a switch, registers a number; one becomes the other when its table is changed, unless a rule uses it (409). At most 500
(`CONNECTOR_POINTS_AT_MOST`), "Connected" and "Last error" not counted. When what is read is changed it is `waiting` again.

- **A device nothing is read from** is tried (`knock`): a connection is made and closed, nothing is sent, every 30 s (`KNOCK_EVERY`), after a failure as a reading. So
  "Connected", "Last error" and the state are known without a data point.
- **Neighbours are read in one request** (`with_neighbours`): values of the same connector, unit and table whose addresses follow each other without a gap, at most 125 registers or 2000
  bits, those due within half their time along with the one that is due. Never over a gap: a device may not have what lies there. Where a device does not take it, but
  answers for the first value alone, each is asked for by itself for 10 minutes (`APART_FOR`); so are values that failed and those of a unit that did.
- **Reading** (`xengine\modbus.rs` `follow_device`): every value of a connector that is on, whether a rule uses it or not. The requests to one
  device (`host:port`) go one after another, the one due longest first, `every` counted from the start of the
  last reading. After a failure the next try comes after 5 s at most; after 3 in a row the value is `old`. No answer (no connection,
  time-out, closed, none that is Modbus) counts for **all values of that host, port and unit**, which then wait 30 s
  between tries, one try for all; an exception answer ("no such address", a float register holding NaN) for that value only, which
  waits 30 s (or `every` if longer). No answer is counted for the value too: one that alone gets none three times in a row,
  while others of its unit answer, is `old` and tried every 30 s.
- **Writing**: the "Data point" action on a `writable` one (else refused at save). What it asks (`op`, `value`, `from`, a picked value as the number it is, not
  held to what a data point takes) is divided by `factor`, rounded to a whole one for the integer types, and must fit the type, else
  nothing is sent ("70000 does not fit uint16"; of a picked value its name, never its value). `up`, `down` and `toggle` read the
  register and write it with the device to themselves in between, so two of them count twice; a failed reading fails the
  action with its reason and writes nothing. One register by
  function 6, two by 16, a coil by 5. Sent once. While "Connected" of the connector is off, nothing is sent and the action fails at once with "Not connected to the device: <why>"; a state that is not known yet refuses nothing. So it is for a message to a broker ("Not connected to the broker: <why>"). The point is not set by us: it is read again within a second. The row
  says "Written: 21.5" (of an integer type what was written after rounding, of `float32` the number asked for) or
  "Switched on". A test without its actions writes nothing; "Run now" and a test with them write.
- Modbus connectors to the same device (host and port; a name in small letters, an address written one way) share one connection.
- Frames: a request waits 3 s for the look-up, 3 s for the connection, 3 s for the answer and 5 s for its turn
  at the device. One connection for each device, shared, closed after 60 s unused and after anything but an
  answer (an exception answer keeps it), at most 32 at once.

##### 4.5.15.i "Metadata arrives"

One kind follows metadata (`xmeta.rs`; the protocol is 6.12):

- **`metadata`, "Metadata arrives"** (starts a rule, as an event): `device` (the id of a metadata device) with `deviceName`,
  `what` `object` (each `Object` of a frame) or `event` (each `NotificationMessage` whose topic is `topic`), up to 4
  conditions `where` `{path, is, value}`, up to 8 `picks` `{name, path}` (names as those of a `hook`) and `fires`. The first
  item of a packet that meets every condition is the match, and the values are taken from it.
- A **path** goes from the item down, by local names whatever the prefix: `Appearance/Class/Type`,
  `Appearance/Class/Type/@Likelihood`, `Message/Message/Data/SimpleItem[Name="text"]/@Value`, `@ObjectId`; 300 characters,
  16 steps. It gives every match; a condition holds when any of them does, a value is the first. `is`: `is`, `not`,
  `contains` (case ignored), `above`, `below`, `there`.
- **`fires`**: `begins` (a match after 5 s without one, by the time of the packets), `change` (the values differ from
  those of the last match; the first match after a start or a save is none), `always`. The page starts with `begins` for
  objects and `always` for events: a likelihood differs in nearly every packet, so "change" would start all the time.
  What a device says of how things stand (`PropertyOperation="Initialized"`) starts nothing.
- **Following** (`xengine\metadata.rs`): live, with the service account, only nodes of rules that are on; one connection for each device,
  however many nodes, at most 32 devices (a save over it is refused). A packet is parsed once for all of them; one over
  512 KB is not looked into. Nothing for 30 s (a status comes every 4 s) is a lost connection; it is
  taken up again by itself. The node says "Following", or why not. The feed of events does not show packets.

##### 4.5.15.j The service's requests

The service side (`api\xrules.rs`, administrators only but for the hook; a rule is the JSON of `xrules::Rule`):

| Request | Answer |
| --- | --- |
| `GET /api/xrules` | `{"rules":[…]}` by name |
| `POST /api/xrules` (a rule without `id` and `modified`) | the stored rule |
| `PUT /api/xrules/{id}` (the whole rule with the `modified` it was read with) | the stored rule; 409 when changed meanwhile, 404 "This rule no longer exists" |
| `DELETE /api/xrules/{id}` | `{"ok":true}` |
| `GET /api/xrules/log?rule=&before=&take=` (100 rows, 200 at most) | `{"rows":[…]}` newest first, each an `xengine::LogRow` |
| `DELETE /api/xrules/log` | `{"ok":true}`: every row of the run log is deleted. 30 a minute, with the changes of rules |
| `POST /api/xrules/{id}/press` `{"node"}` | `{"ok":true}`: the "Button" node of the rule **as saved** is pressed; the run arrives as a row. 404 "This node no longer exists" for a node of another kind, 400 for a rule that is off or paused by the limit. 30 a minute, with tests and runs by hand |
| `POST /api/xrules/{id}/test` `{"node","act"}`, `…/run` `{"node"}` | `{"ok":true}`; what came of it arrives as a row. 404 "This node no longer exists" for a node of another kind |
| `GET /api/connectors` | `{"connectors":[{…, "rules":["name"], "state":{"ok","said","time"} or null, "errors":[{"time","last","times","doing","of","said"}]}]}` by name; `state` is null while it is off or not used since the start or a change |
| `POST /api/connectors/{id}/points` `{name, unit, modbus}` or, of an MQTT one, `{name, kind, unit, mqtt}`, `PUT` and `DELETE /api/connectors/{id}/points/{point}` (`PUT` with `modified`) | the data point as `GET /api/points` has it; `{"ok":true}`, with `shown` where dashboards or maps showed it. 409 when changed meanwhile, a name is taken, 500 are there or a rule uses it; 400 for what the other kind of connector reads. 240 a minute, with those of `many`: a table is edited cell by cell |
| `POST /api/connectors/{id}/points/many` with one of `{add: […]}`, `{change: [{id, modified, …}]}`, `{remove: [id]}`, 1 to 500 | `{"ok":true}` with `points` as they are now, or `shown`: all of them or none, the sentence names the point it is about; one Activity entry ("Data points created", "changed", "deleted") with the count |
| `POST /api/connectors/{id}/points/read` `{modbus}` or `{kind, mqtt}` | `{"ok","said"}`: that register read once, or one message of the topic waited for 8 s over a connection of its own (the value, or why not), then with `message`, its first 2000 characters; nothing kept, no Activity entry. 30 a minute |
| `POST /api/connectors/{id}/topics` `{filter?}` (`#` when left out) | `{"ok", "values":[{topic, path, kind, said}], "more"}`, or `ok` false with `said`: what came in 5 s over a connection of its own, of JSON every value in it, 2000 at most (`more`), 200 of a message; nothing kept, no Activity entry. 400 for a Modbus connector. Counted with `read` |
| `POST /api/connectors`, `PUT …/{id}` (with `modified`), `DELETE …/{id}` | the stored one, `{"ok":true}`; 409 for a name that is taken, one changed meanwhile, the 33rd, and the deletion of one a rule uses. 30 a minute |
| `POST /api/connectors/{id}/test` | `{"ok","said"}`: connected to the stored address, at a broker with the sign-in, and closed again; no Activity entry. 30 a minute |
| `POST /api/xrules/metadata/sends` `{device, minutes}` (3 days at most) | `{sends:[{what, name, packets, last}], from, to, packets}`: what a metadata device recorded, by class and topic; `from` is how far back 15 s or 50 000 packets reached. 30 a minute, with `try` |
| `POST /api/xrules/metadata/find` `{device, minutes, before?, what?, name?, text?}` | `{packets:[{time, size, xml, cut}], older, from}`: 50, newest first, 10 s; `older` is where to go on. 120 a minute |
| `POST /api/xrules/metadata/try` `{node, minutes}` (a day at most) | `{starts, times:[{time, values}], matches, packets, from, to}`: what the node would have done with what was recorded. These three write nothing, and read with the user's own token and right to play; one waits up to 5 s for the user's other readings (two at once), as a reading runs to its end also when the browser is gone |
| `GET /api/xrules/live` | a WebSocket |
| `GET`, `POST /api/hook/{key}` (no session, 5.3) | 204, the rule runs after; 404 "There is no such address" for an unknown key and a rule that is off; 401 with `WWW-Authenticate`; 405 for other methods; 429 |
| `GET /api/tiles/{key}/{look}/{z}/{x}/{y}.png` (no session, 5.3; `HEAD` too) | a PNG or the raster tile as stored, 304 for its tag; 404 "There is nothing at this address." for an unknown key, switched off and another look; 400 bad coordinates; 429; 503 while the block is drawn longer than 30 s |
| `PUT /api/viewitems/tileservers/local/external` `{"on"}` or `{"newKey":true}` (administrators) | as `GET viewitems/tileservers/local`, with `external: {on, key}` (`key` null while off); 400 "Upload a map file first." |

##### 4.5.15.k The socket and the page

The page sends `{"watch":"<rule id>"|null}` and `{"feed":true|false}`; anything else is ignored, a message over 1 KiB
ends the socket. The service sends `{"row":…}` for every new row (all rules); `{"status":{"rule","nodes","actions","paused","now"}}`
(`paused`: until when it carries nothing out after 60 runs in a minute, or null; the page says it with the reason beside the switch, in place of the last run; `now`: the service's time in ms, by which the page counts down to the `until` of a node) of the watched rule after `watch`, at each change and every 2 s; `{"event":…}` (an `xengine::Seen`) while the feed is
wanted, or `{"feedFull":true}` once when 32 pages have it; `{"points":{"<id>":value}}` (a number, of a switch 1 or 0; of a text point its text, a string; of a position the array of its fields; of a point of a connector `{"value"}`, `{"text"}` or `{"fields"}` with `state` and `since`)
at the start and at most once a second while values change; `{"rules":true}` when a rule was saved or removed, also by this page; `{"cleared":true}` when the run log was cleared. A page that does not
take what it is sent, or falls behind the hub, is closed. Deleting a data point a rule uses is refused (409).

**The page.** A status of a rule carries the service's `now`: the countdowns under the nodes go by that, not by the clock of the
computer. The answer of a save, or somebody else's save of the open rule, leaves a running drag or wire pull going. The rules page
takes the connectors again only when id, name, kind or enabled of one changed (the connectors' own page, the tree and the Overview
take every change); the open dialog of "Compare a data point" and "Change a data point" keeps what is typed, the focus and an open
list while the chosen point's kind stays. While the connectors cannot be read again, their state icons are grey and the tip says why.
**Values that are not current**: a reading shared by `share` (`dashboard.js`) that fails 3 rounds in a row (a 429 does not count)
shows as old (`pt-old`, the reason in the tip; over live video the pills say since when) until a round works: data points on
dashboards, maps, live pictures and the overlay editor, and the Alarms, State and Inputs and outputs widgets.

##### 4.5.15.l System health

One kind watches the system itself (`xhealth.rs` judges, `xengine\\health.rs` follows):

- **`health`, "System health"** (starts a rule, as an event): `what` `recorder`, `camera`, `storage`, `retention` or
  `recordings`; `sources` as the "Event" node has them (`{type, id}`, at most 200; empty: all), `cameras` and
  `cameraGroups` for `camera`, `retention` and `recordings`, `recordingServers` for `recorder` and `storage`;
  `on` `begins`, `ends` or `both` (as a node has it without one). A node keeps only the numbers its `what` goes by:
  `for` minutes (1 to 1440, 5 when left out; not of the two about recordings), `below` (`storage`, free percent, 1 to 50,
  10), `days` (`retention`, 1 to 3650, may be left out), `hours` (`recordings`, 1 to 720, 24).
- **What counts.** `recorder`: a recording server shown down (after three failed calls in a row, at once for one that
  never answered), for `for` minutes on top; a disabled one never. `camera`: `CamState::problem` without a break for
  `for` minutes (offline or not licensed); disabled and unknown ones not, so nothing of the cameras of a recording server
  that does not answer. `storage`: a recording storage or archive that is not available or has less than `below` percent
  free, for `for` minutes; one item each, "<storage> on <recording server>". `recordings`: a camera that is on, of a
  recording server that answers, whose newest recording was older than `hours` when it was read; one that never recorded
  counts once the service has read it for `hours`. `retention`: the time from the oldest recording to the reading is
  shorter than expected **and** the oldest moved forward since the reading before **and** what went away was younger than expected at this reading (recordings that go after their time, with nothing recorded after them for a while, are long enough). Expected: `days`; else nine tenths of
  what the camera's recording storage keeps, with archives of its last archive (the longest `retainMinutes` of the
  storage and its archives; while the archives could not be read, of the recording storage). It goes on counting while it
  is short, also when the oldest stands still, and ends when it is long enough. [U] that the oldest recording
  `SequencesGetAround` answers includes archives: if not, cameras with archives count wrongly, and `days` is the way out.
  More than 399 days are not seen (the oldest is looked for 400 days back, 6.13.4).
- **Unknown holds**: what counted stays counted while nobody can say (a recording server down or never asked); a pending
  problem begins its minutes anew. What is disabled, gone or no longer watched counts no more and ends.
- **When a run starts**: everything of a node that newly counts at one judgement is one run, everything that no longer
  does one run. What has a problem when a node first knows it (start of the service, save or switching on of the rule,
  another connection to Milestone, an item that is new or new again) is taken as known: no run, also none at its end.
- **What a run carries**: the picked values `state` (`problem` or `ok`), `count`, `names` (by name, comma separated, at
  most 20 and then "and N more", 1000 characters) and `first`; `{event}` is a sentence ("Camera has a problem",
  "40 cameras are fine again"), `{source}` is `names`; `cause.kind` is `health`. There is no camera of the event (an
  email cannot take its picture). A test by hand carries what counts now (of a rule that is off nothing: count 0).
- **Following** only while a rule that is on has such a node: the system status is collected (2.6.5) and judged every
  5 s. While a node is about recordings, every camera such a node watches is asked for its oldest (`retention`) and
  newest (`recordings`) recording, about once an hour, paced as the statistics pace theirs (2.6.7: spread evenly over
  the hour, at most two cameras a second, 5000 at most, a recording server that fails is left for the round). **A round
  is judged when it is through**, so what begins together is one run: the first judgement of recordings comes with the
  first round (up to an hour for many cameras), a change is seen within two rounds, and `retention` needs two rounds to
  know anything. The status of a node is "Watching", "Watching · 2 have a problem", "Watching · the recordings are read
  for the first time", or why not (the system status cannot be read, the camera groups cannot be read). Nothing is
  written to Milestone, and there is no Activity entry of its own. A restart forgets what was known and read.

##### 4.5.15.m SNMP values and traps

A connector `snmp` (`connectors.rs`, 5.19) and what goes by it: the protocol in `xsnmp.rs` (versions 1 and 2c, BER, no
crate), the following in `xengine\snmp.rs`.

- **A value** (data point, `source.what` `value`, field `snmp`): `oid` (numbers with dots, a leading dot dropped; 2 to
  64 numbers, 255 characters, the first 0 to 2, the second under 40 where the first is 0 or 1), `every` (1 to 3600 s,
  30), `factor` (a number read is multiplied by it; finite, not 0; 1; 1 for a text), `writable` (false). The kind is
  **number** or **text**, chosen when it is made (409 to change while a rule uses it).
- **What a value is taken as.** Number: INTEGER, Counter32, Gauge32, TimeTicks (hundredths, as sent), Counter64, and an
  OCTET STRING that is a written number. Text: an OCTET STRING as it is where it is UTF-8 without control characters
  (line breaks and tabs become spaces, zeros at the end are left out), else as hexadecimal pairs; an OID and an
  IpAddress dotted; cut to what a text data point holds. What does not fit the kind, `noSuchObject`, `noSuchInstance`,
  `endOfMibView` and an error status fail the reading of that value, with a sentence.
- **Reading.** One task a connector that is on. Values that are due together (due within half their `every`) go into one
  GET of at most 20; a device that answers an error status to such a request is asked for each by itself for 10 minutes
  (`tooBig` too). A request is tried once more; 3 s for the look-up and 3 s for each answer; requests to one
  `host:port` go one after another, and one waits at most 10 s for its turn. After a silent reading the next try is
  after 5 s, after three in a row every 30 s, and the values are old. A device nothing is read from is asked for
  `sysUpTime.0` every 30 s, so that "Connected" is known.
- **Writing** is the "Data point" action on a `writable` value, sent once and never again. A number goes with the type the
  value had when it was last read (never read since the start, an edit of the point or of the connector: read first),
  divided by `factor` and, as INTEGER or Gauge32, rounded; into an OCTET STRING it goes written out, with its decimals. A
  text goes as OCTET STRING. Counter and TimeTicks values are not written. `up` and `down` read and then write with the
  device held in between. The value is read again at once. No answer: "The device did not answer in time. It may have
  been written all the same".
- **By hand**, keeping nothing: "Test" asks `sysUpTime.0` once (it does not count for the state). "Read now"
  (`POST /api/connectors/{id}/points/read`, `{oid}` or a whole `{kind, snmp}`) answers the value with its type in words.
  "Find values" (`POST /api/connectors/{id}/nodes` `{oid?}`, the route of "Find nodes", from `mib-2` without one, `xsnmp::WALK_FROM`) walks under the OID, by
  GETBULK of 20 (version 1: GETNEXT), and answers `{ok, rows: [{oid, type, value}], cut}` with `value` as text of at most
  100 characters: at most 500 rows and 10 s, and it stops where the OIDs no longer grow.
- **`snmpTrap`, "A trap arrives"** (starts a rule, as an event): `connector` (`""` while none is chosen), `oid` (empty:
  every trap; else the trap's OID is it or lies under it), `picks` (at most 8, `{name, oid}`, the name as that of a hook's
  picked value: the first variable of the trap whose OID is it or lies under gives its value as text). `{event}` is the
  OID of the trap, `{source}` the name of the connector; `cause.kind` and the feed's event and source kind are
  `snmpTrap`. A trap of version 1 has the OID of RFC 3584 (the six generic ones are those of `snmpTraps` in SNMPv2-MIB, one of an
  enterprise `<enterprise>.0.<specific>`). Informs are not answered and start nothing. A test by hand picks nothing.
- **The host of a connector** is looked up beside the taking of traps (every 60 s, 3 s at most), so a slow name holds no
  trap back; a look-up that fails leaves the addresses that were known. A request for values that gets no answer is one
  failure of the connector, however many values it asked for.
- **Listening** (5.19): one UDP socket for each different `trapPort` of the connectors that are on, only while a rule
  that is on has such a node of a connector with that port. The node says "Listening on port 162", "The connector takes no
  traps: it has no port for them", "The host of the connector could not be looked up", "Port 162 cannot be opened: another
  program uses it (Windows’ own SNMP Trap service holds 162 where it runs). It is tried again every 30 s" (or "… Windows
  did not allow it …"), which is also "Last error" of the connector. A host is looked up anew each minute.

#### 4.5.16 The XRules page

**XRules** (under "Rules and events", administrators only; `xrules.js`, `xstore.js`, `xdialog.js`, `xnode.js`, `xhelp.js`, `xbottom.js`,
`xpoints.js`, `xstorage.js`, `xwords.js`, `xcheck.js`, `xsecret.js`, the canvas `xcanvas.js` with `xadd.js`, styles `xr-` in `app.css`) is where rules of 4.5.15 are built
and watched.

##### 4.5.16.a The tree, the page and the canvas

- The rules are items of the tree (owner): the folder "XRules" holds "Data points", "Data storage", "Connectors", "Sounds" and then the rules in natural order,
  one that is off as a switched-off rule of Milestone; no mark for a failed run. "Data points" holds the data points in
  natural order (icon of a switch for on or off, else of a data point). Menus: "New rule" on the folder; on a rule
  Switch on or off, Duplicate and Delete…; "New data point" on "Data points"; on a data point, as on its row of the
  table, Set value… (a number), Rename…, Duplicate and Delete…. "New rule" is in the cut-out at the bottom on the start
  too (which shows no log: one heading, "No rules yet" with the button "New rule", or "No rule chosen"), and the toolbar of a rule has "Delete…" (of one never saved: discard it); "New data point" is in the cut-out beside the data points. Keys: `xrules` (the
  start), `xrules/<id>`, `xrules/new`, `xrules/add` (the menu's "New rule") and `xrules/copy/<id>` (a copy of that rule),
  which both become `xrules/new`,
  `xrules/points`, `xrules/points/<id>` (that row marked and scrolled into view), `xrules/storage` (4.5.16.k), `xrules/connectors` (their table), `xrules/connectors/<id>` (the page of one), `xrules/sounds` (their table); the page stays from one to another, so
  its socket and the events that came in stay too.
- The page: above, the chosen rule's toolbar (name, On and Off, one quiet line "3 nodes · last run 15.03. 07:45:
  Ran: 1 action ok", cut with the whole as tip, then Test, Save, Delete…) and the canvas as wide as the page,
  with its tools (Add a node, Undo, Redo and, while the zoom is not 100 %, the zoom as "80%", which sets 100 % again
  about the centre of the view) in a bar floating at its top left, from top to bottom, in the look of a map's (`.xr-tools`
  with `.mp-tb`).
- **The view of the canvas** (owner's wish: pan, wheel zoom, a button back): pressing the empty background and dragging
  moves it (a press that moves less than 4 px only deselects), the wheel and a trackpad's pinch zoom about the pointer
  in steps of 10 % from 40 to 200 %; the page does not scroll with it. The canvas has no scroll bars: the stage is moved
  and scaled by one transform, the dots of the background with it, and every place is reckoned in canvas units
  (`toWorld`). At least 80 px of the rule stay in sight. The view is of the open page alone, not stored in the rule, no
  undo step and nothing unsaved; a rule is opened at 100 % at the top middle (one too wide for it
  at the left, clear of the tools also when live values widen its nodes), and the view stays while that rule does.
  Below: the log, one table of the events that come in and the runs of the rules. The height between the two is dragged or set with the arrow
  keys and kept in the browser (`oxc.xrules.split`). The data points and the connectors have the whole height, with nothing below.
- The canvas shows no frame for having the focus.
- The canvas (owner's choice of drafts, "logic on the wire", "compact"; top to bottom by the owner's word): a rule runs
  from events and time nodes at the top to actions at the bottom; an output is at the bottom middle, inputs are on top,
  wires leave and enter upright. Every node is one line. Events, time nodes and actions are pills 30 px high with their
  icon and the name; what they are set to stands after it only while the node is
  pointed at or chosen, a live value (and "Press" of a button) always. "Once in", "Wait", "Quiet for" and "Only if" are chips on the
  wire and a join is one with its inputs along its top, both small pills of 22 px, numbered from the left for
  "In order"; their live value follows a dot. A node is as wide as what it shows, 10 px free at its right, its content
  centred (a join has a least width for its inputs). A node is placed and wired by its width at rest and grows to the right.
  A node that lacks something has a dashed orange edge, a warning sign and says it always. Wires are thin and grey, in
  the accent colour for the chosen node and a shown run; a state's wire is blue. Ports are small and hollow, filled
  while pointed at or wired to; a free input shows on the pointed or chosen node and while a wire is made. A node that
  just ran has a green ring for a moment. A schedule or a comparison that one
  "Only if" takes, and nothing else, is not drawn: the chip says it
  ("only if …"), and while the chip is chosen it stands to the right of it with a cross, above "+ condition" (below is
  where the wire goes on). A state taken by several or by none is a chip of its own, to the right of what it feeds, with
  a thin blue wire into the right side of the "Only if"; only then is there a legend. Deleting an "Only if" deletes the
  conditions said in it. A node is centred on one point right of and below its stored place whatever its shape, so
  nodes with equal `x` stand on one upright wire. A node added after another goes below it, or beside what is there; one
  put into a wire lands on it, and what follows moves down where there is no room. A stored rule is drawn with its
  nodes where they are, whichever way it runs; nothing is moved on opening.

##### 4.5.16.b Adding nodes, wires, node buttons and menu

- **Adding a node** (owner's choice of a draft, "search first"): "Add a node" of the tools, `A` with no chosen node that
  puts something out, and "Add…" of an empty canvas open one dialog (`xadd.js`): a search that has the focus, chips of
  the families and the kinds by family, each with its icon, name and one line, in one column. The search matches the name, the description and a few other words per kind; a name that
  begins with what is typed stands first in its family and is marked. ↑ ↓ mark, Enter and one press add, Escape empties
  the search and then closes; hovering only marks. The same dialog opens with only what fits, under a title that says
  where: from the "+" below an output of a node, from a wire let go on empty canvas and with `A` on a chosen node that
  puts something out ("Add after “…”"; the node comes below, or where the wire was let go, wired), and from "+" on a wire
  ("Add into this wire"). "+ condition" keeps a small menu. `A` works on the canvas, and with the focus on the page's
  body while a rule is open and no dialog is.
- The "+" below an output is on a short stub, shows while the node is pointed at or chosen, stands aside where a wire
  already leaves, and is not shown while a wire is made or the rule has 40 nodes. It and the "+" on a wire are one look:
  the plus icon alone, 18 px in the accent colour, no circle round it (owner); the one on a wire stands on a small round
  ground of the surface colour with a hairline, because its cross runs into the line (owner).
- **A wire is removed** by choosing it (a press on it) and Delete, or from its menu (right-click on the wire or on its
  "+": "Add a node…" where something fits in between, "Delete"): a short wire is mostly under its "+".
- **The icon of a node is its settings button** (owner's choice of a draft, "the icon is the button"): first in every
  pill, chip and condition. A circle of 20 px with a 12 px glyph in a pill of 30, a dot of 16 px with a 10 px glyph in one
  of 22 (conditions too), as far from the top, the bottom and the left edge (4 px, 2 px), hit in a circle of 28 and 22 px.
  It is the family's colour on a faint tint with a ring, the ring clearer while the node is pointed at; under the pointer
  it is filled with the colour and shows a pencil. A press that moves less than 4 px chooses the node and opens its
  dialog; one that moves further drags the node as the body does (a condition beside its chip is not dragged). While a
  wire is made it is no target of its own. A shown run changes nothing about it.
- A right press on a node (the menu key on the chosen one) chooses it and opens its menu: "Settings…", for a node
  that starts a stored rule the entry of "Test", and "Delete", which does what the Delete key does.
- A "Button" node has "Press" on its face and in its dialog: off, with why, until the rule is saved and on. No question is
  asked; the run shows in the log, a refusal as a toast (in the dialog at its buttons).

##### 4.5.16.c The settings dialog of a node

- **The settings of a node are a dialog** (owner, 2026-12-29; `xdialog.js`, the form of `xnode.js`). A single press
  on a node only chooses it; a press on its icon, a double press, Enter on the chosen one and "Settings…" of its menu
  open it. A node just added opens by itself
  where `describe` says it lacks something (`missing`); one that is complete as added (Wait, Any of, Button) does not.
  The dialog is 560 px wide and no higher than the window (the body scrolls); its title is the kind's icon and name and
  the node's own name. It works on a copy of the node (`draftOf`): **Apply** puts it into the rule's draft as one step
  to undo and closes, **Cancel**, Escape and ✕ drop it and ask "Discard the changes of this node?" only where
  something differs (`differs`; `formDialog`'s `discard`). Apply is never held back by a marked value. Ctrl+S in it
  applies and saves the rule. What is stored is the rule, by Save on the page; leaving the page asks also for what is
  only in the dialog. A change of the rule by somebody else, or its deletion, closes the dialog with "The rule was
  changed meanwhile": nothing is applied onto a replaced draft. The dialog is not opened while the rule is saved.
- **The form** is one grid: every row has its label in a column of one width and its controls from one edge to the
  other (`.xr-rows`). Where a kind has groups they are parts with a caption ("HTTP request arrives": Node, Address,
  Sign-in, Values; "Send an HTTP request": Node, Request, Body, Sign-in). What there are several of (headers, picked values) is a table with a head row, one line each, an icon alone
  to take it out and "Add …" below. A number with a unit holds it in the field. Hints are quiet. What belongs to one field
  (a hint, an error, its places) is given to its `row`, so it stands 4 px below the field; places for several fields are
  chips at the foot of their part; orange and red are for what is wrong or missing. "Only if" and "Any of" have nothing to set: they
  list what is wired into them, each with its words ("Only if" its conditions only).
  "A certificate ends" (a state chip, shield) has one field, Within, in days; its words are "A certificate ends within
  30 days", and `pickNames` (`xwords.js`) offers `certificates` and `certificateDays` once the rule has one.
- **The node's own buttons** stand at the left of the dialog's foot (Run now of an action,
  Press of a button, Test of what starts a rule), off with the reason as tip and beside them: "Apply and save first"
  while the dialog differs from the node, else the page's ("Save the rule first.", "Switch the rule on first."). What
  came of one is a quiet line there: the outcome of the run's line of the log, or the failure.
- **Help on demand** (owner, 2026-12-29: the second exception to "no in-app help"): a "?" in the title of a node's
  dialog, only for a kind with an entry in `HELP` of `xhelp.js`, shows it at the right in a column of its own (the
  dialog then 940 px, form and help scroll each on its own); open or not is kept in the browser (`oxc.xrules.help`,
  forgotten at sign-out). The texts are one table by kind, plain data, with every number in one object `N` that
  `node tools\xrules-check.mjs` compares with the constants of the service, each "Read more" a heading of
  `site\src\content\docs\guide\xrules.md`. The example call of "HTTP request arrives" is built from the form as it
  is (the address only of a stored node) with placeholders, never a secret. No help anywhere else in XRules.
- **A field that takes places in braces** has the button `{ }` at its right end (`filled` of `xnode.js`): `pickPlace` offers the
  seven of the run, the picked values and the data points in the one picker, and what is chosen goes in at the cursor. No list of places below a field.
- **A value the service would refuse is marked where it stands** (`xcheck.js`, `problems`: one place for dialog and
  canvas, only a help, the service judges; a rule changed in Rust is changed there): below its field in the service's
  words (`ak-field`'s `error`, `.ak-fh.bad` under a choice), at once for what the form is drawn with, else when the
  field is left or the typing rests 0.7 s. The node on the canvas is drawn as one with something missing, its warning
  mark with the first sentence as tip. A place in braces that nothing in the rule gives is marked too, though the
  service takes it. An empty field says nothing: the node says what is still to choose. Save is never held back; a
  number is put into the node also where it is out of range, so the service refuses it instead of keeping the one typed
  before.

##### 4.5.16.d Draft and save, Undo, Test, names, live lines

- A rule is edited as a draft. Save (Ctrl+S) stores it whole; choosing another item or leaving the page asks. The switch On and
  Off of a stored rule writes at once, onto the rule as stored. What the service refuses is shown as its sentence.
  A change by somebody else never replaces an edit: a banner offers to load it, the newest stored version ("Load it").
  On or Off onto a newer version than the draft came from moves only the switch, not the draft's `modified` (`switched`),
  so Save is still refused. A rule that somebody deleted is made again by Save without its stored secrets and hook
  addresses (`unstored`): the banner says so and the canvas marks what is missing. A refusal of an unfinished rule that is
  on says that it can be saved switched off (`unfinished`); of On with unsaved changes, to save first.
  A node whose wires Save would refuse (`wiringLacks`) is marked as one with something missing; its dialog does not open
  for that.
  "New rule" makes an empty rule that is switched on (owner's rules); A node added with none chosen goes to the top middle of what is in sight. A new rule as "New rule" made it is left without a question; "Delete…" asks also where it was never saved. A read
  of the list that failed changes nothing on the page.
- Undo: what one Apply changed is one step. The history stays over
  the first Save and is forgotten by Discard and "Load it". A password, token or key alone is no step, and no step brings a typed one
  back (`xsecret.js`); one that is typed and cancelled is nowhere. A node id is not handed out twice while a rule is edited.
- Test and "Run now" act on the stored rule, so they wait for Save. A test with its actions and "Run now" ask first;
  a test without them says it changes nothing.
- Names: the page resolves what a node has chosen from the lists it has (`named` and `learnNames` of `xnode.js`, ids
  compared without regard to case), for the canvas and the menus, and draws again as a list arrives. The
  `label` the page stored when it was chosen stands in while a list is not there or the thing is gone; the service
  looks no names up.
- What a picker, a menu or a question of the dialog or the toolbar answers after the dialog is gone or another rule
  was opened changes nothing (`end` of `nodeForm`, `closeDialogs` when the page moves or stops).
- Live: the socket is told which rule is watched; each status becomes lines under the nodes (`liveStatus`), counted
  down every second between the messages; a new row of that rule flashes the nodes it passed. A run shown from the log
  lights its way, with each stop's sentence and each action's result, until "Back to live"; its row stands out, and a
  run older than the rule's `modified` says that the way shown may not match. "Only this rule" without a stored rule
  shows no runs.
- Names of events are read once per sign-in with the look-ahead `rules/draft`, group by group (there is no list of
  event types); names of sources with `rules/things`. An id without a name is never shown as the main words. The
  picker of the sources keeps to the plug-in kinds of the event, as on the rules page (`pluginKinds`).

##### 4.5.16.e The log of a rule

- **The log** (`xbottom.js`, owner: "the same as our other logs"; only below a rule, the start page has none: owner, 2026-12-30) is built as the logs of 4.5.3: a bar (search, All /
  Events / Runs, "Only this rule", "Follow", and at the right end the red pill "Delete…" and the icon button for the columns) over an `ak-table` with `tableComfort`
  (kept in `oxc.xrules.log.*`; Time and Canvas always stay), every cell one line, newest first. Columns: **Time**;
  **Kind**, an icon with "Event" or "Run" as its name and tip, at a run that of the node that started it (`ICONS` of
  the canvas; blue, red where an action failed, quiet where it was stopped), at an event that of its source's kind,
  quiet; **What**, the event or the rule, "test" as a badge; **Source / started by**, the event's source or the run's
  cause (4.5.15), so no run is without it; **Outcome** of a run, a failed one in red; **Canvas**, "Show" on a run of a
  rule that exists, which opens that rule if need be and shows the run. Pointing at or choosing a run whose event is
  listed (the run's `cause.id` is the event row's `id`) marks both with an accent line, and so from the event.
  Search looks in event, source and its kind, rule name, outcome and cause. "Only this rule" (on the page of a rule):
  its runs and the events that started one; a rule never saved has none. Events coming in are asked for while the page
  is open (`{"feed":true}`), at most 500 kept; nothing of them is stored. The newest 100 runs are read, and at most 500 are kept (owner, 2026-12-30: no reading of older ones). With "Follow"
  off new events and runs are held back and counted. The table is written again only when its rows change, not while
  the pointer is held on it, and keeps what is in sight and the focus where they are.
- "Delete…" of the log goes by the chosen kind: with "Events" it reads "Delete" and empties the events the page holds, without a question; with "Runs"
  it asks "Delete the run log?" first: the runs of all rules are deleted for everybody, also while "Only this rule" is
  on; with "All" it asks and does both. It is off while there is nothing to clear.
- A press on a row (Enter) opens `recordDialog`. Of an event: time, event, source and its kind, how many were left out
  before it, and the ids of event and source, small (owner: this dialog shows ids); "Use in a rule" adds an "Event"
  node for that event and source to the open rule (a request that arrived at a `hook` node shows as "HTTP request", with Close only).
  Of a run: time, rule, what started it, outcome, picked values, why it stopped and what each action said, with "Show
  on the canvas" (or "Open this rule" for another one).

##### 4.5.16.f The HTTP and "Metadata arrives" nodes

- The two HTTP nodes: the form shows the address of a `hook` of the stored rule with one icon that copies it (where
  the browser allows it), else that it is made when the rule is saved; a new address is had by deleting the node and
  adding it again. A password, token or key is a field that stays empty and
  says whether one is set. The values a `hook` picks are rows (name, from, path); the choices "Compares",
  "Takes" and "Set from a picked value" appear only when the rule picks a value (or the node uses one), and
  under a field that takes places a line lists them. The canvas shows of an address the server only (`hostOf`), never its path or query.
- **"Metadata arrives"**: "Pick from recordings…" (`xmeta.js`) opens a dialog over the node's one: left what the device sent, then the
  packets, right the chosen one as a tree whose values are pressed ("Take as a value", "Only when it is …"), below what was taken. It works on
  a copy that "Use" puts into the form. What was found goes at once when something else is chosen, so no value is taken of the kind
  before; presses in quick succession are one question. A value of another kind of item asks before it replaces what was chosen. A `SimpleItem` is
  always addressed by its `Name`, nothing by its position. The pick icon of a condition or a value opens the same dialog for that
  row alone (`fillRow`): a press fills it (a condition keeps its relation, a value its name) and closes the dialog. "Try it" says how often the node as it stands in the form would have started.

##### 4.5.16.g Connectors: table, tree, kinds and values

- **Connectors** (`xconnectors.js`): a table as that of the data points, with kind, address, the state as a short word ("Connected", "Not connected", of an email "Failed", "Off"; the service's sentence is its tip), the rules that use it, the
  switch and Test, the pencil and the bin, which stay at the right edge while the table scrolls; a long name is cut and a narrow page drops the column Kind; the list is read again every 5 s (`watchConnectors`, while the tree is on the screen) and drawn anew only when something
  differs. A new one is tested by itself. One without a result yet says "Connecting". Its menu, also in the tree, begins with "New data point…". The select of a node ends with "New connector…", which makes one over the
  node's dialog and chooses it.
- **The tree shows how a connector is** (owner, 2026-12-30): its icon is green while connected and red while not, with the reason as its tip; plain before the first
  result, dimmed when off. A folded branch above it is marked as over a camera that is offline.
- **A new kind of connector** is an entry in each of these, not an `if` beside the others (owner, 2026-12-30: Modbus and MQTT are the base of the next). In the service
  a variant of `connectors::Kind` and of `points::Reads` (every `match` over them is without a rest, so the compiler names the places), its field in
  `PointAsked` and its word in `create` of `api\connectors.rs`. On the page `SOURCES` (`xrows.js`: cells, checks, next row), `TABLES_OF` (`xpointtable.js`: columns, what is set for several),
  `PARTS` (`xconnpoint.js`: the form), `KIND_PARTS` and `KINDS` (`xconnectors.js`: the connection), `FIELDS` (`xsecret.js`: what is sent of it), `KIND` (`xstore.js`: its word). A kind without values of its own (`Email`) has none in
  `Reads`, `PointAsked`, `SOURCES` and `PARTS`; its table is `fixed`. Where the field of a point is not called as the kind
  (`opcUa`, `opcua`), the entry of `SOURCES` says it (`block`).
- **Email**: a connector of this kind has only "Connected" and "Last error" as data points (no new, found or copied rows), says "Not used yet" (in the list and in its row "Connected") until
  there is a result, has no search and no tick box on its page, and has "Send test email…" in its menu and on its page. "Send an email" takes at most 4 pictures; a camera of the node is an id or
  "event" (the switch "Event camera"); the note about privacy masks shows only while a picture is chosen.
- An OPC UA connector has Address (`opc.tcp://…`), Security (None, Sign, Sign and encrypt; a new one has the last), "Allow
  untrusted certificate" while Security is not None, User and Password.
- A new connector asks for its kind (Modbus TCP, MQTT, OPC UA, Email); from a node it is that of the node. The port of a broker follows the
  switch "Encryption (TLS)", that of a mail server the choice "Encryption", while it is a usual one.
- **A value of a connector** (`xconnpoint.js`; of a broker: what it holds, topic, JSON path, QoS, "Old after", and "Read now" shows the message that came; of an OPC UA server: what it holds, node id, factor, "Rules may write it"): "New data point…" in the menu of the connector and "Edit…" in that of a row; the
  form shows type, word order (32-bit types only) and factor for registers only, "Rules may write it" for a coil and a holding register;
  "Read now" reads what the form says and writes the value or the sentence at the buttons. In an action such a point stands with its name ("Set Power to 20").

##### 4.5.16.h Data points, a connector's page and its table of points

- **Data points** have a kind (Number, On or off, Text, Position), asked when one is made; of one of our own it never changes. A **Position** has the fields Latitude and Longitude, both empty: no position yet; "Edit…" (the others have "Rename…") changes the name and the fields. In the action "Change a data point" it has one field for each, written as a number, `{name}` of a picked value or `{point:Name}` of a number data point, with `{ }` offering only those. "Compare a data point", "Data point changes" and the places of texts do not offer it. Their table is an
  `ak-table` sorted by a press on a head (natural order by name until chosen, kept in `oxc.sort.xrules.points`); its search,
  by name, stands in the page actions beside "New data point" and is emptied when the page is left or a point is opened from
  the tree. A value that changes keeps its row where it is until the table is drawn or sorted anew. The table says the kind
  and the value in its words; a switch is a switch and a text a field there, each writing at once (`Set value…` is for
  numbers); only a number has a unit. In a node the choices follow the kind of the chosen point (count up, down or set
  to; switch on, off or over; set a text; compare a number, is on or off, is exactly a text), and choosing a point of
  another kind starts them anew. Where the point is not known, the fields of the node say the kind (`nodeKind`).
- **The page of a connector** (`xconnector.js`, `xrules/connectors/<id>`, `…/<point id>` with that row marked): one row with what it is, the
  tabs "Data points" and "Errors" (with their count), the search, Test, the icon button Edit and "Delete…"; it is switched on and off in the dialog "Edit" ("Enabled", last) and in the table of connectors. No state there (owner): "Connected" and the tree say it. Its points are its kids in the tree; "Data points" of the folder holds the internal ones only.
- **Its data points are a table edited in place** (`xpointtable.js`, reckoned in `xrows.js`; owner, 2026-12-30: a form for each of a hundred points is no way to
  work), in the look of the log tables, sorted by kind (`oxc.sort.xrules.cpoints.<kind>`), searched from the row above. "Connected" and "Last error" stay on top
  (`data-pinned` of `sortable`), dimmed, with an icon where others have their tick: green or red as in the tree (`connectorTone`), and a triangle, red when there is an error, never edited, chosen or deleted. A press, Enter or F2 opens a cell; Enter saves, Escape gives the old value back, Tab goes
  on; a switch saves at once; a wrong or refused value stays in its cell with the sentence. The saves of a row go one after another with the `modified` of the last answer; live values never touch an
  open cell. The columns have fixed widths (`TABLES_OF`): nothing moves when a value changes or a cell is opened. What can be edited (`xr-can`) is bright, the rest quiet, the value bold; the row under the pointer or with the focus shows the outlines of its fields (owner: never all of them); what is too long is cut, with the whole as its tip. The tick and the name stay at the left while the table scrolls sideways; the buttons below it do not scroll. "Add row" and "Add 10 rows" copy the last row shown (name and topic counted up, the next free address) and are stored at once; for the first point of a broker it opens "Find topics", which has a button of its own beside it: 5 s at the broker (`#`, or what is typed), every value
  that came with its path, several rounds add up, what is there already is locked, the ticked ones become points with the kind their value had. A position is made with its form, which has "Latitude path" and "Longitude path"; its "JSON path" cell shows both (`lat, lon`), read only, "Holds" of the row is fixed and it has no "Send to". An OPC UA connector has "Find nodes" in its place: the nodes of the server level by level (a folder is read when opened, at most 500 nodes of one, and the list says when there are more), a variable that has nodes under it stands as a value and as a folder, one that no data point can hold is locked, the ticked ones become points named as the server names them, not written by rules. Its columns are Node, Holds, Factor and Write; a copied row whose node id cannot be counted up is not written. "Holds" is a cell as others are. Menu of a row: Edit… (the form), Duplicate, Delete…; of several: Set table, type, factor and interval, or holds, factor, the words for on and off, QoS and old after, and Delete…; while rows are ticked the same stand as buttons in place of "Add row", at the lower edge whatever is scrolled. No paste from a spreadsheet (owner).
- A value that is not current is dimmed (`markOld`) with "No current value since …", on a widget "since …" beside the name; one never read is "Not read yet".

##### 4.5.16.i The "System health" node

- **"System health"** (starts a rule; `healthRows`, `xnode.js`): "What" chooses one of the five (`HEALTH`, `xwords.js`; a new node watches cameras), then the
  sources in the one picker (recording servers, or cameras and camera groups; none chosen is "All recording servers" / "All cameras"; sent as `{type, id}`),
  the numbers of that choice (a unit in the field; `days` may be empty, with a hint) and "Starts the rule when". It has no name field. Another choice keeps
  what both have and empties the sources when their sort changes (`healthPatch`), so only the fields of the chosen one are sent.
- The canvas says the choice and whom it watches (`healthWhom`: the name of a single source, else the count). `state`, `count`, `names` and `first` are
  offered as picked values (`pickNames`). The node has "Test", and under it the service's sentence ("Watching") with the time since.
- The most of its numbers and sources (`HEALTH_MOST`, `xcheck.js`) are the service's (`xhealth.rs`), compared by `tools\xrules-check.mjs`.

##### 4.5.16.j SNMP in the page

- An SNMP connector has Host, Port (161), Version (2c or 1), Community (a secret field as the password of a broker, asked again when host or port
  change) and "Take traps at port" (empty: none), with the one sentence that versions 1 and 2c have no real sign-in and no encryption.
- Its table of values is that of Modbus with OID, Holds (number or text), Factor, Every and Write. "Find values" (`findValues`, `xfind.js`; `walkItems`
  and `walkRows` of `xrows.js`) walks from "Start OID" (empty: the usual start); what was found and ticked stays over further walks; a new point is
  named by its OID, and is a number where the type the device gives is one. A copied row counts the last number of the OID up, but for `.0`; a copy
  of the same OID is not writable. "Read now" sends the OID alone.
- "A trap arrives" has the connector, "Trap OID" (empty: every trap) and up to 8 picked values as rows of name and OID; the picked values are offered
  wherever those of "MQTT message arrives" are. The most of an OID and a community (`SNMP`, `xcheck.js`) are the service's (`xsnmp.rs`), compared by
  `tools\xrules-check.mjs`.

##### 4.5.16.k Data storage

- The tree node "Data storage" (key `xrules/storage`) stands after "Data points" and has no kids. Its menu and the
  smart bar ("Add data points to the storage") have "Add data points…"; the cut-out has the search and that button.
- Above the table: how full the store is, as text and a bar, since when and for how long values are kept, and "Limits…",
  a dialog of the size (GB) and the time (days). A limit below what is stored shows the service's sentence and asks
  before it is sent again with `confirm`.
- The table: data point (leads to it), Kind, Keep, Stored (values), Oldest value, "Remove…". Keep is a select in the row
  and is stored at once; these writes go one after another, each with the `rev` of the last answer. A switch or a text is
  stored at every change: its Keep shows "On change" and cannot be changed. After a refusal the
  state is read again. "Add data points…" is the one picker with several ticked, those stored already left out.
- "Remove…" asks whether what was stored stays until the limits remove it or is deleted now.
- A stored data point carries the mark "Values are stored" in the table of data points and in a connector's table of
  points; it leads to this page, nothing is set there.

#### 4.5.17 Data point overlays

**The value of a data point over the picture of cameras** (`overlays.js`, `overlaylive.js`, `api\overlays.rs`; contract in
2.5; owner's decisions in 9):

- **Configuration**: under Visuals, administrators only, made as an alarm view is (cards, a page that is a form, the save bar,
  New, Rename, Delete). One overlay is one data point (not a position), one or more cameras, one of the eight corners and edges (pressed on a
  drawn picture, which shows the pill with its value now), "Always" or "On hover", and the look: that of a map
  (`mapLookFields`), a lamp or an icon with words of its own for on and off.
- **Viewing**: a dark pill for each value: the sign, the value, the data point's own name without its connector. A number
  in a coloured range has sign and value in that colour; with the look `bar` a thin bar stands under the value, **inside the
  line of the pill, which keeps its height** (as on a map badge; no gauge on either, owner's decision). Every press goes
  through to the picture.
- **Live and recorded**: over the pictures of the Viewing mode, not on an alarm view, in snapshots or in exports. Over a
  live picture the pill says the value now; an old one is muted and says "since". Over a recording (the Archive, and a live
  cell that plays its recordings) it says the value that held at the playback time and follows it; where nothing is known,
  or the data point is not stored, a muted dash stands in place of the value. The history is read a stretch ahead for all
  cells at once (one minute before to nine after; faster playing reads longer stretches, in coarser steps past 15 minutes,
  at most 6 hours), never for each picture, at most once a second; an error waits 15 s, a refusal for too many requests a
  minute. Who may play a camera back but not watch it live sees no overlay over it.
- **Nothing of a cell is covered** (owner's wish). The pills stand under the marks and tools at the top (`TOP`), those at the top right at the edge until the
  tools of the cell show and then under them (owner: the one thing that moves with the pointer); at the bottom those
  at the left stand over the camera name (`FOOT`), those in the middle and at the right at the edge, where the name ends
  before them (owner), and those at the left too where no name shows (a card, a wait); they stand over the button of the zoom and the chip of the object watch, and are away while the picture is drawn on
  (the bar of the object watch) or steered (PTZ); those left and right in the middle also while words stand in place
  of the picture. In a live cell that plays its recordings the pills at the bottom stand above the short timeline, those at
  the left above the name too. The heights in `overlaylive.js` and `app.css` (`.dpo`) are one set: change both. **A new thing on a cell looks
  after the pills**, or they after it.
- **Room**: several in one place stand under each other, those that always show nearest the edge, so that what comes with the
  pointer moves nothing. In a narrow cell (`NARROW`) the stacks of a band join at the side; what finds no room is counted ("+2")
  on the last pill, and the name is cut before the value.

#### 4.5.18 Forums

**Where the people of a system write to each other** (`forums.js`, `forumview.js`, `editor.js`, `forumnews.js`,
`api\forums.rs`, `forums.rs`; contract in 2.5, rights in 5.17, owner's decisions in 9). Not chat, no e-mail, no files but
pictures.

- **Configuration**: under Visuals, administrators only, made as an alarm view is (folders by group in the tree, cards, a
  page with the cards Forum, Tags, Who can write, Who can read and the save bar; New, Rename, Delete, whose question says
  how many threads and posts go; a Save that shortens "Threads are kept" asks first with the number of threads that go,
  when it is not zero).
- **Viewing**: the row "Forums" under Visuals (all forums), the forums below it in folders by group; only those the user
  reads, the icon coloured and the title bold while something is new. A tab of kind `forum`: `forum/all`, `forum/<id>`,
  `forum/<id>/<thread>`, a link also `…/<post>`, where the post is marked for a moment. A forum is also found in the smart
  bar. A folder row only folds.
- **List**: search (title and posts), a select of tags, "Mark as read", "New thread" for who may write; pinned threads
  above; more are read while scrolling. A row's menu is that of the thread. "New thread" is rows (label at the left): Title, Forum, and Tags where the forum has any, then the editor. A search or tag that changed reads from the start; the same one as far as was read
before. A "Show more" that failed can be pressed again.
- **Thread**: title, tags, pin, "Follow" / "Following", the menu "…"; 50 posts with "Show earlier / later posts"; it
  follows what others do without touching what is typed (without the socket it reads the shown posts again, so edits, ticks
and deletions show). A thread that could not be read is asked for again. Menu of a thread (writers): Pin, Pin until…, Unpin, Close / Open
  again, Tags…, Move…, Delete…; "Rename…" for its author who may write and for administrators. Menu of a post: Quote,
  Edit… (own), Delete… (writers, not the first); Quote and Edit not in a closed thread.
- **A reply being typed** stays while the page lives, whatever the tab shows; closing its tab asks "Discard your reply?",
  signing out too, leaving the browser's page is asked by the browser, and the rebuild for changed rights waits for it.
  A thread gone, closed or no longer writable while one is typed keeps the editor under the message, without "Reply", to
  copy from; "Back" drops it. A reply on its way is sent once: its editor cannot be typed in, also in the thread opened
  again meanwhile, and empties when it arrived.
- **A quote** keeps the links the quoter was shown, says the kind for the others and names a mentioned person without
  calling them.
- **Editor**: the browser types (`contenteditable`), `blocksOf` keeps what is on a list and takes the text of anything
  else; **the page draws blocks with `h()`, never HTML**. Headline, Bold, Italic, four colours, list, numbered and to-do
  list, Picture…, "@", "#", and at the right end the help, a dialog with an example of each (`help` in `editor.js`: what the
  editor learns is said there too); Ctrl+Enter sends, Ctrl+Space ticks an entry being typed. Paste and drop give plain text or a
  picture (copied text wins over a picture that comes with it; nothing can be dragged inside the editor). A picture is made
  smaller (1600 pixels) and drawn anew before it is sent, so nothing of the file but the picture goes; where it becomes a
  JPEG, what was clear is white; the service takes 4096 pixels a side at most, and the pictures of a text that is read are
  fetched when they come near. A press on a picture of a post shows it in real size, or as large as the window lets it be. While one is uploaded nothing is sent ("A picture is still being uploaded."). A post
  changed by somebody else while it is edited: "Save again", or, when its text changed and the edit holds a link that was
  not opened for the author, "copy your text and edit again". The stored form is that of 2.5.
- **"@" is for people, "#" for things.** "@" opens a list at the caret where a word begins; typing filters it, Enter or
  Tab takes. "#" there, or its button, opens the one picker ("Link to"): All and a tab per group of kinds that has something;
  closed without a choice, the "#" stays as text. "@" offers users and roles that read the forum and tells them; "#" links a thing and tells nobody.
- **Browser Back**: into, within and out of a forum each step is an entry of the history (`writeHash` in `view.js`, `setMode`
  in `app.js`); the rest of the Viewing mode replaces its address.
- **A press on a link**: a dashboard, alarm view or map opens in the Viewing mode; a camera opens Live, "Settings" or a
  menu of both, as the user may; anything else its page of the Configuration (not for a viewing-only session). A link not
  to be opened shows its kind, a gone one (administrators) the kept name crossed out. The card "Threads about this" stands
  on the page of a camera and of hardware while there is one.
- **Told**: a mention is a note at the top right for 10 seconds ("Show" jumps to the post), unless its thread is in sight.
  The bell beside the round button, in both modes, there only while something is unread or to do (or its card is open): above the number of unread, below
  in the colour of the text the number of open to-dos of the user; it opens on the to-dos when only these are there. "News"
  (mentions, replies in followed threads, ticks of to-dos in own posts) and "My to-dos" (open entries that mention the user
  or a role of theirs in threads that are not closed, ticked there or in the post), "Mark all as read". An
  entry that mentions nobody is for those mentioned in the line above its list (`link_rows`; empty lines are passed over). An entry ticked to
  and fro is one unread note. Nobody is told of what they did. Who starts a
  thread or replies follows it until they switch it off. An edit tells only who is newly mentioned.
- **Seen**: a thread is new while its latest post is above what the user has seen; what was there at their first look
  counts as seen. Opening a thread, while the page is seen, reads it and its notes.
- **In the browser no text of a post is kept**: drafts and filters are gone with the page. The titles of open tabs and the
  open groups of the tree are remembered like those of every other tab (2.9).

#### 4.5.19 Backup

**System > OpenXClient > Backup** (`backup.js`, `api\backup.rs`; the file, what is in it and the restore in 5.15), administrators only:

- **Three cards**: "Back up now" (a password typed twice, 12 characters or more; the switch "Local map file" only when
  there is one; the made file is downloaded by itself once), "Automatic" (the switch, the time, the folder, the password,
  which switching on asks for first; the files of the folder to download, restore or delete) and "Restore" (a file chosen
  or one of the list, its password, then the summary). One hint a card, under its password field; what a backup holds and
  the rest is said in the public docs.
- **The summary** sets what the backup holds beside what is here (`PARTS` of `backup.js`: **a new table of 5.15 that a
  person counts gets its row**), warns of a backup of another Milestone system and of secrets that are not in it, and for
  another installation offers "Switch XRules and connectors on".
- **One job at a time**: while one runs the page reads `settings/backup` every second. After "Restore" it waits until the
  service has stopped and answers again, then loads anew; after two minutes, or at once where it does not run as a
  Windows service, it says to start the service.
- An upload counts as unsaved (Back and closing the tab ask); what was typed as a password goes with the page.

### 4.6 Tests

- Test names are full sentences in snake_case that state the rule:
  `the_guard_stands_before_every_route`.
- No test talks to a real Milestone. Stand-ins: `recorders::tests::stand_in(|head, body| (status, body))`
  with `temp_store(name)`, `stand_in_milestone` in `milestone.rs`, `fake_milestone()` with four logins
  plus `served()`, `ask()`, `log_in()` in `api.rs`, `Fake` in `live.rs` (one port for HTTP and the
  image protocol), `events_stand_in` in `wall.rs` (Milestone's events socket).
- **Every route is a tool of the assistant or says why not**:
  `every_route_is_a_tool_of_the_assistant_or_says_why_not` holds the tables of `src\assistant\tools\` against
  `routes()`; `what_is_never_a_tool_of_the_assistant` keeps sign-in, connection, certificate, the assistant's own
  settings, licence writes, files and sockets out.
- A new route gets a test that it is behind the guard and, when it writes, that it is audited and that
  secrets do not come out (2.7). `no_route_answers_who_is_not_signed_in_or_comes_from_another_page`
  reads the routes out of `routes()` itself (one `.route("…", …)` per line: keep that form) and asks
  each.

End of the guide.
