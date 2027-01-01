> Part of the guide `AGENTS.md`: section 5, the security model. Read the register `AGENTS.md` first.

## 5. Security model

### 5.1 Signing in

#### 5.1.1 First setup, whose login is taken, viewing only and dual authorization

- **First setup** (once): management server address and a **service account** that must be in the
  Administrators role. Allowed only from the computer of the service: the peer must be loopback
  **and** the `Host` localhost or loopback, **and** the request carries no forwarding header
  (`X-Forwarded-For`, `Forwarded`, `X-Real-IP`, `Via`, `X-Forwarded-Host`): behind something that
  passes requests on, everybody would come from this computer. Until the setup is done, **any user of
  that computer can claim the installation**. The account is stored sealed (2.4).
  The **terms of use** come first: the page shows them before the setup, and `POST setup` without their version is
  refused (400; another version: 409). `/api/session` carries their text only until the setup is done. A management server
  given as `http://` is taken with a WARN line and a `warning` in the answer of setup and connection.
- **Everyone else signs in with their own Milestone login**, a basic user or a Windows account (local or of a
  domain). The service asks Milestone for a token with it, reads who it is and its roles, and decides `admin` (member of Administrators, per
  `effectivePermissions` `isAdministrator`). Without Management Server "Read" the session is **viewing only** (below).
- **Viewing only** (`api\viewonly.rs`, `Me::viewing_only`): Milestone answers the read of the roles at the sign-in with 401 or
  403. Whoever may read no camera gets in too and sees none (owner's decision).
  Any other failure of that read signs nobody in. Such a session reaches only the routes of the list `OPEN`; the guard
  refuses everything else with 403 `VIEWING_ONLY`, also what Milestone itself would answer (it names every recording server and
  hardware to everybody, 6.5). **A new route is closed to them until it is written into the list**; it goes in only when it is
  the Viewing mode's and goes with the user's own login or is filtered by `Me::sees` (5.2). A test walks through every route.
  `status/system` tells them only whether the states of cameras are known and how many of theirs have which, and `status/devices` names no recording server,
  hardware or address. No assistant (`may_use`), no current tasks, `may` is `null`. The page (`S.viewingOnly`) has no
  Configuration and never reads for it. Who loses the right while signed in becomes viewing only when `admin` is asked again
  (403 only, audited "Rights changed"); who gets it signs in again; who becomes an administrator is one within five minutes.
- **Dual authorization of a role is honoured by refusing** (`Milestone::asks_second_person`, owner's decision): Milestone gives out the token
  and serves the API without a second person [M] 2026 R2, and leaves it to its clients to ask. Who is no administrator and a member of a role
  with `dualAuthorizationRequired` gets 403 `SECOND_PERSON`, audited; asked with the service account at each sign-in, and without an answer
  nobody is signed in. One such role is enough, whatever the others say (how Milestone's clients weigh several: [U]). Not told: a role held
  through a Windows group; sessions that are there stay. The role's switches for Smart Client, Web Client and Mobile and a missing
  Management Server "Connect" are not enforced by the API either [M], nor by us: none of them names this client.

#### 5.1.2 Windows account or basic user: what the typed name means

- **The typed name says which of the two it is** (`whose_login`): with a backslash (`DOMAIN\name`,
  `.\name` for an account of the management server) a Windows account, `name@domain` too, unless Milestone has a
  basic user of just that name (looked up with the service account after the attempt is counted; when it
  cannot be read: Windows), everything else a basic user, and so is `[BASIC]\name`. Milestone takes an "@" in a
  basic user's name and refuses a backslash [M]. **Never try the one way after the other failed**: it would be
  two guesses and could lock a Windows account. All spellings of one name share one count of wrong passwords
  (`bare_name`).
- A Windows user is `DOMAIN\name` everywhere, as Milestone's token names them, whatever was typed
  (`signed_in_as`): one user to sessions, limits, kept lists, views, exports and the browser's storage, and another
  one than the basic user `name`. User groups and "Ask for a reason" go by the SID. A wrong password and an unknown
  account are one sentence; a locked, disabled or expired account has its own only where the web server says
  so (6.1). An account without a role in Milestone gets 403 and is no wrong attempt.
- The typed login is used, never the account of the process; signing in without a password is not built. Over
  `http://` it works as for a basic user, with the same warning (Windows sends the answer to a challenge, not the password).
  The handshake goes to the management server of the settings only. The service account may be a Windows
  account as well and is kept as `DOMAIN\name` (`kept_as`).
- Administrators through a Windows group are untested at sign-in [U].

#### 5.1.3 Sessions, the password in memory, guessing limits and `admin` asked again

- The user's **password is kept in memory only**, to renew the Milestone token; never stored, logged or
  sent back.
- Sessions: cookie `__Host-oxc_session` over HTTPS (`Path=/`, `Secure`, no `Domain`), `oxc_session`
  with `--http`; `HttpOnly`, `SameSite=Strict`. 12 hours sliding, 24 hours at most; with "Remember me"
  30 days sliding (`Max-Age`), 90 days at most; 10 sessions per user. A session that is over is dropped
  by the timer, not only when its cookie comes again. **Every `Cookie` header of a request is read**
  (`cookie` in `api.rs`): over HTTP/2 a browser sends one per cookie. Another management server under
  Connection ends every session, and a sign-in still under way at the one before gets none (409).
- Guessing: an attempt is **counted before Milestone is asked**, by name and address (5 a minute), by
  address (20) and for all (100), then 429. What one count refuses is taken off the narrower ones and
  never reaches the wider ones (one address cannot fill the count of all). Only Milestone's answer that
  the password is wrong stays counted: a right password is taken off whatever fails after it
  (`Attempt`), and only off the count it was put into. The computer of the service (loopback) is
  counted by name only, **unless the request carries one of the five forwarding headers**: then it is
  counted by address and for all like anybody. A proxy that adds none of these headers cannot be told
  apart: whoever puts one in front must have it send `X-Forwarded-For` (or another), else all its
  visitors share the lenient count of the console. Refusals are written ten times a minute per address,
  the rest as a count; at most 4 sign-ins ask Milestone at once; a user name has at most 256
  characters; every wrong password costs 700 ms. Sign-in gives up after 20 s with a sentence (502).
  **The login of who approves a lift of a privacy mask** (`privacy/approve`, 6.12) goes through the same counts, limits and
  pause (`approver_may_lift`), answered with 403 instead of 401, and never makes a session.
  `/api/session` tells who is not signed in only whether the setup is done, not the server's address.
- `admin` is decided at sign-in and **asked again** (`isAdministrator` for the user) every five minutes
  while the session is used, in the background; a change takes effect at once, is audited ("Rights
  changed") and the session goes on. **A 401 or 403 to the question, or `isAdministrator: false`, is
  "no administrator".** Only no answer (timeout, 5xx, no connection) keeps the last answer, for 15
  minutes at most (`ADMIN_KEPT_FOR`). A refusal of an administrators-only route asks again at once. A
  live, archive or PTZ socket asks at each rights check (`Me::still_signed_in`, every 20 s) and ends
  when its session is over or signed out. The live socket of XRules (`/api/xrules/live`, 4 a user) asks at the same pace and
  also ends when its user is no administrator any more. A socket with recordings (archive, metadata search) ends when a camera that
  could be played back at its start no longer can (`still_played` of `api\viewing.rs`): for who was an administrator
  at the start and is none any more that is every camera of it.

- **Through an external identity provider**: 5.8.

### 5.2 Whose login does what

#### 5.2.1 Configuration, shared data, background work, XRules and status

| Work | Login |
| --- | --- |
| Reads and writes a signed-in user asks for (devices, hardware, roles and the overall security of all roles, servers, licences, rules and events, alarms, Milestone logs) | the user's own (`Me.client`): Milestone decides what is allowed |
| Map tiles and the parts of a vector style (`viewing/maptiles`, `viewing/mapassets`; every signed-in user, of the active entry only) | no login of Milestone: the service calls the tile provider of the settings with the key of the entry (5.9) |
| Tree, status and live view data shared by everyone | service account, then filtered to what the user may see (`Me::sees`) |
| The assistant's tools (5.10), `/api/find` and `/api/streams` | the user's own login, as the page: `find` reads each kind as its page does (recording servers, cameras and hardware filtered by `Me::sees`, dashboards and maps by the user's roles), `streams` reads only cameras `Me::sees` holds |
| Background worker, reports, task clean-up, device licence figures, alarm states / priorities / definitions / close reasons (6.16), event types, their names and the plug-in kinds their sources can be, the event groups of alarm definitions and the events of a group (6.17; `rules::shared`) | service account (the user's own login while the service is not connected; what is kept is kept under the login that read it) |
| XRules and XVideo-Wall: the events socket of the management server (6.18) | service account; what the pages then show is read with each user's own login |
| XRules "Metadata arrives": the live metadata of the devices that rules that are on name (6.12); what the page shows to pick from is read with the user's own login and their right to play it | service account |
| What a rule of XRules does at Milestone (user-defined event, output, bookmark, manual recording; only administrators make rules) | service account; each in Activity as "XRules: <rule>" (4.4) |
| The pictures of a "Send email" action of XRules: they leave the house by email, to whom the rule says (only administrators make rules; 5.16) | service account; none of a camera with a privacy mask |
| Configuration changes on the events socket (`changes.rs`, 6.18) | service account |
| Names of plug-in items and kinds (`plugin_things`, 6.17) | the user's own, kept per login |
| Smart Map for our maps (`viewitems/smartmap`, 6.19): the placed cameras, microphones, speakers, inputs and outputs, the tile servers of the Smart Client profiles, making, changing and deleting locations; administrators only. Where the cameras and devices of a geographic map stand now, and the locations of Smart Map (`maps.rs`), for everyone who sees the map | the user's own login; cameras, inputs and outputs filtered by `Me::sees` |
| Members of the roles an alarm may be assigned to (6.16) | service account; which roles these are is asked with the user's own login |
| The status of the mobile servers and who uses them (`status/mobile`, 6.10) | service account, signed in to each mobile server as `Basic` or, a Windows account, `ActiveDirectory`; administrators only |
| The oldest recording of each camera, for the recording span of the statistics (administrators only) | service account and its recorder token |
| The check of a device before it is added (`recorders/{id}/check/…`, 5.11) | the user's own login says whether the recording server is theirs to add hardware to; the device gets the typed login, never one of Milestone |
| States of inputs and outputs (`status/io`, a dashboard widget) | service account and its recorder token, kept 10 s for everybody; then filtered to the inputs and outputs the user's own login may read (`Me::sees`) |

#### 5.2.2 Bookmarks, playback, live, sound, metadata, searches and PTZ

| Work | Login |
| --- | --- |
| Bookmarks: read, add, change, delete | the user's own token of `Login` (`Me::vms_token`) on the management server's `ServerCommandService`; the four rights of the camera asked first. One bookmark by its id (a link, a change, a deletion) is refused in the same words when it is gone, when Milestone refuses it and when the user may not see it (`NOT_YOURS`): no camera, time or existence is told |
| Evidence locks: read, set, change, lift | the same token and service; the three rights of each camera asked first |
| Recordings retrieved from a camera's own storage | the user's own login; Read and Retrieve remote recordings of the camera asked first (`Visible.retrieve`); the task record cleaned up with the service account |
| Recorder token for live view | SOAP login of the service, as one connection serves every viewer of a camera; the user's right is checked first and again every 20 s |
| Archive, playback in a live cell, timeline and sequences, export | the user's own recorder token (`Me::vms_token`, `recorders::OwnToken`), so the recording server refuses what the user may not play; our own check stays |
| Export in the XProtect format (`xprotect.rs`) | the user's own access token of the identity server, handed to the sub service (2.10): Milestone's library reads what that user may; never the service account. The *Export* permission of every camera is checked as for any export |
| Sound of a microphone, live and recorded (`sound.rs`) | the user's own recorder token; View live or Playback of the camera, and Read with Listen or Playback of the microphone itself (`may_hear`), are asked first and again every 20 s; when Milestone does not answer about the microphone, the recording server decides by the token. Which microphone is related to a camera: service account; its name: the user's own login. In an export: the user's *Export* permission on the microphone (`may_export_sound`), at the start and again at every download |
| Manual recording of a live camera (the record button, `api\viewing.rs`) | the user's own recorder token; View live and Start (or Stop) manual recording of the camera are asked first. Which recording server records the camera: service account. A user who may only view may record with those rights. Each press is in Activity |
| Talking through a speaker (`speak.rs`) | the user's own recorder token; View live of the camera, and Read with Speak of the speaker itself (`may_speak`), are asked first and again every 20 s; when Milestone does not answer about the speaker, the recording server decides by the token. Which speaker is related to a camera: service account; its name: the user's own login. A user who may only view may talk, as with PTZ. 2 talks a user, 5 minutes each, messages of at most 1600 bytes, 32 waiting |
| Recorded metadata of a metadata device (`metadata.rs`) | the user's own recorder token; Read and Playback of the device (and Read sequences for the line of the times) are asked first; when Milestone does not answer about them, the recording server decides by the token |
| Metadata search, the picture of a find, boxes over the pictures (`metasearch.rs`) | the user's own recorder token; Playback of the camera, and Read and Playback of its metadata device, are asked first; the session and Playback of the camera again while it runs. Which metadata device is related to a camera: service account; whether it is enabled, and where it recorded: the user's own login and token. A camera with a privacy mask gives no picture of a find. Boxes are given whole, as who may play the metadata may read it all; the page draws none over a mask, and no name of what is whole behind one. Finds carry what a camera said of people and vehicles (age, gender, licence plates): nothing of it is kept, logged or written to Activity |
| Object search (`objectsearch.rs`): the recorded key frames of a camera | the user's own recorder token; Playback of the camera is asked first and at every ping, the reason where one is owed (5.7); refused while Object Tools is off; the mask before the first picture, always painted (no lift in a search); 4 connections a user and 16 in all, 60 starts a minute a user (a search of the page is two), each asked and checked like the others |
| PTZ, where a camera stands | the user's own VMS token (6.13) |
| PTZ presets: list, make, change, default, delete | the user's own login; the right is asked first (`Visible.preset`, `preset_edit`, `preset_lock`) |
| Patrolling profiles: list, make, change, delete; start and stop | the user's own login, and their own VMS token for start, stop and what runs; `Visible.preset` to start and stop, `preset_edit` to change (Milestone has one right for presets and patrolling profiles) |

#### 5.2.3 The service never breaks its own login

**The service never breaks its own login.** Refused before anything is sent, with a sentence that says why and what to do instead, and an entry in Activity (`ok=false`): deleting the basic user that is the login of the service (also deleting the user one is signed in with), a new password for it (the password is changed in Management Client, then entered under General; its description may be changed), taking it out of a role that is not user-defined (Administrators). "New password at the next sign-in" and deactivating are refused for it and for who asks too. Recognised in one place, `service_login` / `ServiceLogin::is` (`api.rs`): by the name of the connection (a basic user's name, also as a role lists it, `[BASIC]\name`) or by the SID of the service's own token, whichever fits; without a token (the service is not connected) by the name only. A password or the flag for a basic user whose name Milestone does not give is refused: it may be that login. Not covered: a service login that is an administrator only through a Windows group (removing that group from the role), and whatever is done in Management Client.

### 5.3 Origin rules (CSRF)

- Reads are refused when `Sec-Fetch-Site` says `cross-site` or `same-site`.
- Every write (and every WebSocket) needs `same_origin` (`Origin` equal to the service's own address; a request
  without `Origin` only when `Sec-Fetch-Site` is absent or says `same-origin`; `Referer` is never read); otherwise 403 "This request did not come from the page of this service".
- No CORS headers are ever sent. Pages cannot be framed.
- **Two routes are outside all of this**, because who calls them has no session and no origin: the hook of XRules and,
  below, the tiles for Smart Client. **The hook** (`/api/hook/{key}`, one segment; 4.5.15) is called by a
  foreign program has no session and no origin. `admit` lets it through before the origin and session checks. It
  reads no cookie, sends no CORS header, takes `GET` and `POST` only (`HEAD` is refused: it must fire nothing), and
  does one thing: fires the rule that has this address. What guards it: the key (128 random bits from the system's
  generator, compared in constant time), and, where the node asks, Basic, Digest (`qop=auth`, MD5 and SHA-256, the
  service's own nonces: 5 minutes, 1000 kept, bound to the address, each count taken once), a Bearer token or an API
  key in a header or in the address. Wrong sign-ins are counted as sign-in attempts are (5.1), in counts of their
  own so that a device with an old password locks nobody out of the page, and the count of all of them is kept for
  each hook, so that one hook's guesser closes no other. 120 requests a minute from one address (1000 addresses
  counted apart, the rest together) and 120 to one hook, where the node has a sign-in only those that passed it
  (a replayed Digest header does not). An unknown key, a rule that is off and a draft are one 404. A body is at most 64 KB; of it and of
  the query only the values the node picks go on (4.5.15: hostile text, bounded, one line, escaped per place like
  any other value, never in the service's log; in Activity only as the earlier text of a text point changed by hand,
  4.5.15); and the caller learns nothing of what the rule does. The log shows the first four characters of the
  key and nothing of the query, also for an address spelled otherwise (doubled slashes, `%XX`, upper case:
  `secret_address`, the same for the tiles below). Without a sign-in of the node, and over `http` with any sign-in but Digest, whoever
  can read the traffic can call it.
- **The tiles for Smart Client** (`/api/tiles/{key}/{look}/{z}/{x}/{file}`, `api\smarttiles.rs`) are the second:
  Milestone's Smart Client asks an "OpenStreetMap server" for tiles and cannot sign in. `admit` lets `GET` and `HEAD`
  under the prefix through before the origin and session checks; the route reads no cookie and sends no CORS header.
  What guards it: **off at first**; a key of 128 random bits from the system's generator, compared in constant time,
  with one 404 for an unknown key and a switch that is off; an administrator switches it on and can make another
  address. It gives **only the one uploaded map file** (Local), never a tile of a provider and nothing else of the
  service. 6000 requests a minute from one address; 16 raster readings and 2 to 4 drawings at once. The log shows the first
  four characters of the key and nothing of the query; Activity and the assistant's model never get the key. Whoever
  has the address can load the map, and over `http` whoever can read the traffic has it.
- An external sign-in (5.8) needs no exception: the browser comes back to the static page, which posts `code` and `state` from
  its own origin; the `SameSite=Strict` cookie goes along with that post.

### 5.4 Administrators only

`windows/accounts` lists the users and groups of the service's computer and of the domain it is joined to, names and descriptions only, with the rights of the service account. The server asked is the domain controller Windows names for that domain, never a name from the request (`where` is `computer` or `domain`, anything else 400). A call to a domain controller cannot be ended, so one listing runs at a time: one that hangs keeps one thread.

Everything that is OpenXClient's own (not Milestone's) is for administrators only, **reads included**.
Decided by path in `admin_only(method, path)`, whatever the method: `settings` (server report and
certificate included), `statistics`, `log`, `folders`, `milestone/recorders`, `windows`, `audit`, `reports`,
`groups`, `workschedules`, `loginproviders` (Milestone's, but whom it lets in concerns administrators only), `milestone/events` (Milestone's event log; owner's decision), `warnings` (dismissing them), `viewitems` (dashboards, alarm views, overlays, forums, maps, their Smart Map lists and tile servers made, changed, copied, deleted and read whole with their roles; a tile-server entry is never read with its key), `xrules` (the rules of XRules, their run log and its clearing, tests, actions by hand, button presses, live socket and Data storage; the XVideo-Wall socket `/api/wall` is
open to every signed-in user), `points` (data points), `connectors` (the connections of XRules), `viewing/viewgroups` (Milestone's top-level view groups and deleting an
empty one), `status/mobile` (who uses the mobile app is personal), `status/certificates` (addresses and certificates of every server), `status/online` (who is connected, the users of OpenXClient with their address included: the same), and `rules/<id>/remove-unreadable` (goes past Milestone's checks; takes only an id in
`rules.unreadable`, 409 otherwise; the one exception, undoing a look-ahead Milestone took as a rule, is
in 6.17). `/api/data` and `/api/data/local` answer a non-administrator the same shape with empty groups
and work schedules, and without the users only a user group names; `/api/status` answers `null` for the worker's fields and `stored`. Open to every
signed-in user: the own session, `clientlog`, the approval of a lift of a privacy mask (`privacy/approve`), the mark of the first-start tour (`tour/shown`, a flag
that hands out nothing; the first user may be an operator), the views and their folders (Milestone decides), the dashboards, alarm views, overlays and maps shared with the user (`viewing/dashboards`, `viewing/alarmviews`, `viewing/overlays`, `viewing/maps`, `viewing/forums…` (by the roles of each forum, 5.17): the service filters them by the user's roles (an alarm view grants nothing: its alarms, pictures and actions go with the user's own login, 5.2), the cameras of a map by the user's own rights (a moving item stays, without a camera the user may not see), those of an overlay by which the user may watch live; the values of the data points on a dashboard, a map (`…/{id}/points`) or an overlay go to whoever it is shared with, since a data point is the service's own and has no right of Milestone beyond that sharing; so does the history of the data points on a dashboard's charts, and of no other point (`viewing/dashboards/{id}/history`); who a dashboard is shared with also reads the values its points had at a moment (`points?at=`), who sees a map those of its points (`points?at=`) and the tracks of the data points of its moving items (`viewing/maps/{id}/tracks`), and of no other point, and who sees an overlay reads the history of its data point (`viewing/overlays/history`), sifted as the values of now); the statistics are for administrators, but who a dashboard is shared with reads what its charts name of them (`viewing/dashboards/{id}/statistics/{part}`), with the names of the named cameras, recording servers and storages (of a storage its server's too), whatever Milestone lets them see, and of all recording servers' answer times and all storages' usage the single curves without id and name; the pictures of a map (`viewing/maptiles`, `viewing/mapassets`, 5.9), own exports, live, archive, PTZ,
alarms, and the pages of Milestone's things, "Rules and events" included (Milestone decides there), and `find`,
`streams`, `assistant/entries` and `assistant/chat` (both only for who an entry names, 5.10; `settings/assistant` is
under `settings`).
"Ask for a reason" is part of a user group, so it is under `groups`; who is asked learns it from
`reason` of `/api/session` and of the sign-in answer, never the groups. **A new route with own data
must be added to `admin_only`**, because Milestone cannot guard it. Licence codes: the software licence
code is shown in full to administrators and as dots plus the last four characters to others.

**Object Tools** (`api\objecttools.rs`): settings and the model file are changed by administrators (`settings`); every
signed-in user reads `viewing/objecttools` and, while it is on, the model. The file is hostile input the service never
reads as a model: it is served as `application/octet-stream` with `nosniff` and `default-src 'none'; sandbox`, so a browser
opens nothing of it as a page, and its name is shown and never a path. The model runs in the browser, in the one worker
whose policy allows WebAssembly (`js/objects-worker.js`, 2.5); the page's policy stays without it.

**The port of the page** (`settings/port`): 1 to 65535 and none a browser refuses to open (the list of the Fetch standard).
The address of `--listen` cannot be changed in the page, so nobody opens a service bound to loopback to the network there.
`--open` trusts no file and no registry key a user could write: it asks Windows which port the process of the service
listens on. The firewall rule names the program, so whoever administers OpenXClient chooses the port without rights in
Windows.

**The check for a new release** (`settings/updates`) is the one call to the internet the service makes by itself: a GET of
one fixed address of GitHub, once a day unless switched off, user agent "OpenXClient", nothing of the installation in it,
not even its version. No redirects, certificate always checked. Of the answer only the version (three numbers) and the
notes are taken; the link to the installer is made from the version, never read from the answer, and the notes are shown
as text. The service downloads and runs nothing.

### 5.5 Secrets

- Never in logs, Activity, responses or error texts (`log::scrub`, 2.7; the server report, 2.8).
  Milestone repeats submitted passwords in `errorText`, in the echo of a started task and in the task
  record: bodies of hardware calls are never logged and are redacted before they leave the service.
  A refused body is told without the value that did not fit (`without_sent`), and what answers a
  sign-in at a wrong address is told without the password it may repeat.
- **Task records at Milestone keep device passwords readable until `TaskCleanup`.** Every followed task
  is cleaned up; unfinished ones are remembered in `open_tasks` and cleaned by timer (given up after 7
  days, also those of a management server the connection no longer names: a WARN line says that server
  still holds the record). A task that ended while followed is marked as told, so the timer never
  writes a second "Task ended".
- Passwords and tokens in memory are overwritten when their client is dropped (`zeroize`);
  `ConnectionSettings` prints its password as `***`.
- A key written by a run by hand (a renewed certificate; a run with `--reset-connection` or `--reset-port` ends before the certificate) is also readable by
  `NT SERVICE\OpenXClient` when that account exists (`restrict_to_service`), so the installed service
  still starts.
- The data of the earlier name is taken over only from trusted folders and files, never a PFX or its
  password, never through a link; the old folder is never written (2.4).
- Mobile-server properties `SystemInfoPassword` and `TwoStepsVerificationEMailProviderPassword` are
  stripped by name. Password keys in `hardwareDriverSettings` are stripped. The generic kinds of
  `api\events.rs` take out every key named like a secret (`secret_name`: password, credential,
  passphrase, secret, token, community, API, access or private key) from lists, one item, its
  definitions and the template; a change of one is written to Activity as `key: (changed)` and
  Milestone's answer is cleaned of it (none of these kinds has such a key on 2026 R2). A refusal by
  field (`{"field":["sentence"]}`) never names a field named like a secret (`milestone::validation`),
  and a SOAP fault says only its own sentence, cut before any markup and scrubbed (`remove_rule`).
- **An export in the XProtect format** (6.13) runs as who exports: their access token of the identity server, and the
  password of the export, go to the sub service over its stdin (2.10), are in memory only as long as it is written and are
  in no log line, Activity entry, `export.txt` or note beside the files. **The Smart Client folder** (`settings/exports`,
  administrators only): its files are read by the service and sent to whoever exports with the Player, so it is taken
  only on a drive of the computer (no share, no drive letter of a network drive) and with a Smart Client in it, and links and junctions in it are not followed. The folder itself is taken as Windows resolves it (`xprotect::smart_client_at`: links, junctions and `..` followed first), when it is set and at every use: what the resolved path names decides about the drive and is what is read, so a junction on an own drive does not lead to a share.
- **The key of a tile server** (5.9) is sealed like the service account's password (DPAPI for the account the service runs as) in a row of `settings` of its own, never in the entry, which is what every route and every answer is made of and says only `keySet`. No route returns it, the log and Activity never have it (an Activity entry says `key: (changed)` or `key: (removed)`, and of an address only its host), an address with a key written into a query is refused (the key has a field, `{key}` stands in the address), a style that repeats it is passed on without it, and the call that carries it never writes the address into a log line or an error.
- **An uploaded map file** (`api\localtiles.rs`) is an SQLite file from outside: it is never opened for writing (read-only and as a file that never changes), its schema is not trusted, nothing is attached or loaded, a row and a statement have an upper end and a reading a time limit; texts of it (name, attribution) are cut and shown as text. It holds no secret and is not sealed.
- **The secrets of the HTTP nodes of XRules** (password, token, key of a `http` or `hook` node) are sealed like the
  service account's password (DPAPI) inside the stored rule. No answer carries them, sealed or not (`Rule::shown`:
  `{"set":true}`); the address of a hook goes to administrators only, and not to the assistant's model (its
  `xrules_list` holds the kinds of the nodes only, and `xrules_log` not the picked values of a run, while its `cause`,
  ids and a node's label (4.5.15), passes; its `points_list` holds no topic, no `paths` and not the text of "Last error", and
  `connectors_list` no host, port, user, password, sender or sender name, status topic or the node or topic an error is of). Picked text can
  still reach a model through what an action said (`xrules_log`) and through the text of a text data point
  (`points_list`): it is outside text, like a name from Milestone (0.3). A kept secret of a request is not sent to another server: a
  changed server or way to sign in, and switching "Allow untrusted certificate" on, asks for it again. In the page a
  typed secret is no step of undo and no step brings one back (`xsecret.js`). **Headers, address and body of a request are no secrets**:
  every administrator reads them.
- Factory logins tried by a scan are kept in memory for about 30 minutes, then dropped.
- The login of My Milestone for licence activation (6.9) goes to Milestone once. Its password is never kept, logged or
  written to Activity. Its **user name** is kept after an online activation that worked (setting `licenceLogin`, owner's
  decision 2026-12-18: Milestone does not say which login automatic activation uses) and shown to administrators only
  (`activatedAs` of `GET /api/licenses`); never in the log or Activity, and the server report takes it out as a whole word
  whatever its length.

### 5.6 Certificate

A self-signed certificate is made at first start (820 days, renewed 30 days before the end, also while
running by the hourly check: "Certificate renewed"; as SANs `localhost`, the loopback addresses, the computer's name, its full DNS name and its IPv4 addresses
at that moment, `tls::names`). One without any address of the network, as 1.5.0 and older made them, is replaced once
at a start (`lacks_addresses`); an address that changes later replaces nothing, because every new certificate has to be
trusted again. Administrators
replace it under System with a PEM or PFX: checked first, taken by the listener without a restart
(`RustlsConfig::reload_from_pem`: open connections keep the old one until they close), the old one
kept as `.bak` for 30 days. The replace is all or nothing (`tls::swap`); a start that finds half a pair,
or a key that does not belong to the certificate, puts it aside as `.unused` and takes the `.bak` pair,
else makes a self-signed one. A PFX put into `tls\` by hand is taken at the next start (2.4). A
self-signed certificate taken over from the earlier name still names the old product in its
organisation field until it is renewed. Outbound calls verify Milestone's certificate, unless
the connection says "Accept untrusted certificates" (off by default, set by administrators; it holds for the
management server, its events socket, the recording servers and the sign-in at a mobile server, which is asked at the
address Milestone names, http or https, `communication_url`: over http there is no certificate to check and no TLS, the
login is still encrypted with the key of the mobile server's own key exchange (6.10), which nobody vouches for; and for Milestone's .NET library in the sub service, 2.10, which gets an access token, never a login: the service account's, or for an export the user's). The mobile-server reachability probe accepts any
certificate (it sends nothing and follows no redirect), and so does the reading of the certificates the servers show
(`certificates.rs`, TLS only, nothing sent), for Certificate Status and, with the service account for Milestone's lists,
hourly while an XRules rule that is on asks about them (4.5.15).

### 5.7 A reason before playback and export

- A user group (OpenXClient's own) has the switch **"Ask for a reason before playback and export"**
  (`askReason`, set in the group's dialog, `POST /api/groups`). Owner's decision: no separate page or
  list; a single user is put into a group of their own. Administrators cannot be in a user group, so
  they are never asked.
- **Decided on the service** (`api\reasons.rs` `asked`): the signed-in user's SID is a member of at
  least one group with the switch on. A reason of only spaces is none.
  - Archive socket (`GET /api/archive`, query `reason`) without a reason: the upgrade is taken and
    closed at once (`archive::refuse_without_reason`) with one word
    `{type: "session", state: "reason", text: "Give a reason for opening the recordings first."}` and close code 4001 (`REASON_OWED`); no
    recording is sent. Not a 403 before the upgrade: a browser learns nothing of a refused upgrade
    (1006) and would retry for ever.
  - `POST /api/exports` (field `reason`) without one: 403 "Give a reason for this export first."
  - A reason given by who is not asked is written down all the same.
  - **Not asked for:** the recorded packets on the page of a metadata device in the Configuration
    (`metadata_packets`, `metadata_recorded` of `api\devadmin.rs`; owner's decision, 2026-12-21).
- The reason is cut to 500 characters and made one line (line breaks become ` | `, other control
  characters a space) and goes into the Activity entry (4.4) and so the `audit` log line; the request
  log line shows `reason=(given)` (2.7); the server report anonymises it (2.8).
- The page (`reasons.js`), with `S.reason` from the session (asked again right before each question):
  - The Viewing mode asks **once per Archive opening**, by any way in (the switch, **L**, a hash link
    with `/archive`): the view stays in Live until the reason is given, **Cancel** keeps Live, and every
    socket of that opening carries it (`archiveSession` sends the held reason). The hash says `/archive`
    only once the Archive really opens; a link's time is dropped when its Archive does not open.
  - The mode the user chose is kept apart from the mode of the tab shown: a tab without a camera to
    play back shows Live, and the next tab plays again with the same reason.
  - The reason is forgotten when Live is chosen (switch, **L**, a link without `/archive`), when the
    Viewing mode goes (`destroy()`) and at sign-out (`onReset`); an open question is closed then, and
    an answer that arrives after it opens nothing (also in the alarm dialog).
  - A socket refused with the state `reason` (the switch was turned on while the Archive was open, or
    `S.reason` was old) is not retried by `archiveSession`: its `onEnd(text, 'reason')` makes the
    Viewing mode go to Live, ask, and reopen the Archive with the answer (Cancel keeps Live). When the
    service refused for want of a reason the page asks even if the session cannot be read; when no
    question comes, the service's sentence is said (a toast in the alarm dialog) instead of retrying.
  - The alarm dialog asks before **At the alarm**, once per dialog, and handles a refusal the same way
    with its own pictures.
  - The export dialog has the field "Reason" and does not start without it; it is opened once at a
    time and not after the mode was left.
- An Archive already open when a group starts asking plays on until its socket connects again (then
  it is refused and the page asks).

### 5.8 Sign-in through an external identity provider

- Authorization code flow with PKCE at **Milestone's** identity server, run by the service with Milestone's client for
  web pages, `VmsWebClient` (a public client, no secret). The own form stays; a button per enabled provider stands under it.
- **Open to who is not signed in**: `signin/providers` (display name and an opaque choice, nothing else; from what is
  kept), `signin/start` and `signin/finish` (writes, so `same_origin` holds). `start` and a wrong `finish` are limited (2.5, and
  the counts of 5.1 under the name "(external)").
- `start` makes state, nonce and verifier, keeps them (`Flows`, 2.9) and sets a cookie of its own (`oxc_signin`,
  `__Host-` over HTTPS, HttpOnly, SameSite=Strict, 10 minutes). `finish` takes state and cookie **together and once**, so a
  code of somebody else's sign-in is worth nothing in another browser.
- **Where the browser comes back to** is `<origin>/index.html` of the `Origin` header, over https only. A forged one gains
  nothing: Milestone sends to registered addresses only, and `start` asks it first (`taken`), so that the reader gets our
  sentence and not Milestone's error page. The address the browser is sent to comes from the settings (a loopback name there becomes
  the host the page was opened with), never from the request; nothing of the request says where to go afterwards.
- `code` and `state` are in the address of the page for a moment (static files have no log line); the page takes them
  out before it loads anything. No token reaches the page, the log or Activity.
- **The ID token is checked** (`check_id_token`, ring): RS256 only, a published key, issuer as the discovery says it,
  audience our client, `exp` (clocks may differ a little), nonce; and its `sub` is that of the access token. Not checked: `at_hash` (both come in
  one answer over TLS). What anybody may do is decided by Milestone with the access token, as for everybody (5.1).
- **The name here is `<name> (external)`** (`name_here`): the provider chooses the name, and exports and limits go by it.
  Milestone is told the name without it (`milestone_name`: the private view group, "assign to me").
- The access token is renewed with a refresh token (`offline_access`), which changes at each renewal, is kept in memory only, overwritten,
  and one of the secrets the server report looks for. Refused once: never asked again, the session ends with
  `EXTERNAL_LOGIN_OVER`. No password is kept. Remember me lasts as in 5.1, as long as Milestone renews.
- The provider's client secret passes through to Milestone: never stored, shown, logged or in Activity; a change reads `(changed)`.

### 5.9 Outbound calls to tile providers

#### 5.9.1 Which calls go out, the address checks, the test and the clients

- **The only outbound calls that are not to Milestone** (beside the checks of a device, 5.11, and the requests, the Modbus and MQTT connections, the SNMP requests and the emails of XRules, 5.12, 5.13, 5.14, 5.16, 5.19) are those of `tiles.rs`, the geocoder among them, the question for the latest release (`api\updates.rs`: one fixed address at GitHub, no redirects, a time limit), and the calls to the address of an assistant (5.10). The browser never calls a provider (`connect-src` falls back to `default-src 'self'`), never names an address and never holds a key: it asks the service for a tile by (server id, z, x, y) or for a part of a style by name, and the address comes from the settings (5.4, administrators only), never from the request (one exception: the test of a new entry, below).
- **Every address is checked twice**, when it is saved and again before each call (`tileservers::may_be_called`): http or https, no user name or password, never the service itself (`Own`: the name the page was opened with, and `localhost` or any loopback address, on the port it was opened with or the port the service listens on), never an address that is link-local (169.254/16, fe80::/10: where clouds answer with their secrets), multicast, reserved or names no single computer, also inside an IPv6 form that carries an IPv4 address (mapped, IPv4-compatible, NAT64, 6to4) and in any spelling of an IPv4 address. **A server of the customer's own network or of this computer, `localhost` with another port, may be named** (owner's decision, 2026-12-19: an administrator sets it). A **name** is resolved by the service's own resolver (`tiles::Reachable`), which leaves out the addresses that may not be called (loopback too, unless the name is `localhost`: its port was checked), and the call goes to what it answered. What keeps a provider's name that begins to answer with an address of the own network harmless: nothing but a tile, a glyph, a sprite or parsed JSON is passed on, and over https the certificate must be valid for that name. Over http, or with "Allow untrusted certificate", only the first holds, and over http the key of the entry crosses the network readable: the administrator's choice.
- **The test of an entry** (`viewitems/tileservers/test`, administrators only, 30 a minute) calls an address of the request, as `settings/assistant/test` does (5.10): it passes the same checks as a save (`shaped`, `may_be_called`, `Reachable`) and the same client, keeps nothing, and answers a sentence of ours for each part and, for a raster tile, the picture as a `data:` address (PNG, JPEG, WebP or AVIF by its declared type, at most 2 MiB), never the key, a text of the provider or a part of a style. The page shows it in an `img` only. A save does not trust it and tests again.
- **Two shared clients** (`CLIENTS`), no redirect followed (a 3xx is an error), one that checks the certificate and one that takes any: the second only for an entry with "Allow untrusted certificate" (`allow_untrusted`, off by default, in Activity; the setting "Accept untrusted certificates" belongs to Milestone alone), 10 s for a call and 5 s to connect, an answer of at most 2 MiB (refused while it is read, not after; a gzip answer is unpacked here and counts unpacked too, another `Content-Encoding` is refused), no system proxy (`no_proxy`, which would resolve the name itself and go past `Reachable`), a generic client name (`OpenXClient`) and nothing of the user in the call but an `If-None-Match` the browser sent.

#### 5.9.2 What is passed on, the geocoder, MapLibre, limits, log and terms

- **Nothing is stored or fetched ahead** (owner's decision, 2026-12-18): each request is one call; the provider's `Cache-Control` (of its directives only `private`, `no-cache`, `no-store`, `max-age` and `s-maxage` are passed on, `public` made `private`, `max-age` and `s-maxage` at most one hour and 0 where they are no number of seconds, all others (`immutable`, `stale-while-revalidate`, `stale-if-error`) dropped, because the page address is keyed only by the entry and an entry may change; `no-store` where it sent none) and `ETag` are passed on so the browser may keep a tile as the provider allows. The answer is passed on only as what was asked for (a raster tile as PNG, JPEG, WebP or AVIF, a vector tile as protobuf, a style or sprite index as JSON that was parsed and written again, a style without the addresses of its sources, glyphs and sprite (`without_addresses`: the page puts its own there), sprites as PNG; a provider's 204 is an empty vector or raster tile and goes on as an empty 204) and with `Content-Security-Policy: default-src 'none'; sandbox`: a provider cannot put a page on the origin of the service. Provider cookies and other headers are dropped.
- **The geocoder** (`viewing/mapsearch`) is a call of the same client to the `{q}` address of the first base map that has one: the text is percent-encoded into the address and never anywhere else, at most 200 characters on one line, 30 searches a minute for a user, at most 8 places passed on, each with a one-line name and coordinates in range (anything else is dropped), nothing of the user in the call, no redirect, the same address checks and caps. The log line of the request shows `q=(given)`, not the text. The page asks only when Enter is pressed.
- **MapLibre** (`web\vendor\maplibre\`) is the CSP build, so the CSP stays `default-src 'self'` with no `blob:`; the worker is a file of the page. Every address in a style is rewritten to the service before MapLibre sees it (`mapmath.restyle`), and the page only asks through the service routes. What the CSP says is `img-src 'self' data: https:` and `default-src 'self'` (`connect-src` and the rest fall back to it), so a fetch to a provider is refused, but an image address from https would not be: the rewrite, not the CSP, is what keeps every tile and sprite on the service.
- **Limits**: `not_too_often` (2.5), 16 calls at once for a user and 64 for all (`Slot`): a request waits in turn (tokio semaphores, per user and global) for a place up to 5 s, then 429. A key that the entry's address needs and the service cannot read is a 502 without a call. A glyph font stack or a search text of dots only is refused (it would be read as `.` or `..` in the provider's path). Spawned with `log::spawn`; the task is aborted when the request is dropped (the browser went away), which gives the place back. A provider's 404 or 410 is not trouble in the log, and a call that works clears it (`log::recovered`).
- **What the log says**: once per entry and until it works again (`log::trouble`), the name of the entry and a word of why (not reached, no answer in time, status n, not a tile); never the address, which may hold the key, and never the provider's text. The test of an entry that is not kept is not in it, and what is remembered of an entry goes when it is removed.
- Whether a provider's terms allow passing its tiles through a server is the customer's own responsibility (said in the docs).

#### 5.9.3 Items, areas and floor-plan pictures of a map

- **Other items of a map** (`api\maps.rs` `thing`): for a viewer inputs, outputs and recording servers are left out when their own login may not read them; user-defined events, microphones, speakers and plug-in items are on the map for everybody it is shared with, under the name the administrator gave them there, because the service knows no right to read one of them. A press carries no right: it calls the route of the output or of the event with the user's own login, and Milestone refuses who may not. A saved position of another map reaches a viewer as a place and only when they may see that map.
- **Areas of a map** (`api\maps.rs` `area`): a map holds at most 500 (`AREAS_AT_MOST`), a polygon 3 to 64 corners, every number finite and inside the places of the map's kind, a circle's radius inside 0 to 1.0 (plan) or 100 km (map), a name of up to 100 characters without control characters, the colour one of six fixed values (never a free CSS string); the name is kept as written and shown as text. They carry no right: the cameras listed in an area are the ones the service already left on the map for this user, and the live grid they open is the Viewing mode's own, with its own checks.
- **Pictures of floor plans** (`api\maps.rs`): upload only by administrators (`PUT viewitems/maps/{id}/picture`, body of raw bytes, `Content-Type: application/octet-stream`, else 415); the type is decided by the content (PNG signature or a JPEG with a frame header), never by the name or the header; SVG, GIF, WebP and everything else is refused, because a picture that can carry script is never served from our own origin. What is no picture is read as a DXF drawing (`dxf.rs`: limits on layers, points, texts and elements, so that a small file of nested blocks cannot stand for billions of lines; one is read at a time); the file is not kept or passed on, only our own list of lines and texts, sent as JSON with the same headers and drawn on a canvas. Size limits are in 2.2 (413 above 6 MiB, a drawing above 32 MiB). Served to a signed-in user only for a map shared with one of their roles (`viewing/maps/{id}/picture`, 403 otherwise, one rate "map pictures" of 120 a minute for uploads, removals and views), with `X-Content-Type-Options: nosniff`, `Content-Security-Policy: default-src 'none'; sandbox`, `Cache-Control: private, no-cache` and an ETag that is the random token of the picture. Set and removed pictures are audited, refusals too (a refusal by the rate limit is not).

### 5.10 The assistant

A language model behind an address an administrator enters, asked from the smart bar (4.5.8). **A model changes nothing**: a change is
made by the service after a press on a card (below).

#### 5.10.1 Who may use it, proposals and the apply of a card

- **Who may use it** is chosen per entry (Configuration, System, AI Assistant; `settings/assistant`, administrators
  only): each entry is switched on or off by itself and names the Administrators, user groups of OpenXClient and single
  users by SID (at most 200 and 500; a newly chosen one must be there). A new entry is switched on (also
  when the request says nothing of it) and the Add dialog ticks the Administrators; the service stores what it is sent,
  so without `usedBy` it is for nobody. "Answer questions and open things" is on while nothing was stored. A person may use the
  entries that are on and name them (`assistants::entries_for`; a group member by SID, as for a reason), and none while
  "Answer questions and open things" is off. `assistant/chat` decides at every turn: the entry asked for (`entry`), or
  the first of theirs without one. **An entry they may not use is refused (403), never replaced by another**: the person
  chose where their words go. `GET assistant/entries` gives only the person's own, with id, name, whether changes are proposed and whether it is
  another computer, and `assistant` of `/api/session` only tells the page whether to offer it.
- **Proposals** (`assistant\proposals.rs`; the switch "Propose changes", off while nothing was stored). A write tool
  (`Class::Write`, offered only while it is on, refused when it is off) names a route of the page. Calling it changes
  nothing: the service checks the arguments, reads the things again through the router with the asker's session and makes
  one **item** per thing: what changes (before, after), or why it cannot (not found or not seen, so already, a value the
  route or the camera's driver does not take). The items of a turn are one proposal, sent to the page as a **card whose
  every word the service makes** from what it read and from the table, never from the model's text. The model is told
  only that a card is shown, how many changes and why some cannot; not to say it was done. Kept in memory only, keyed by
  the asker's SID: 200 items, 20 a user and 200 in all (the oldest goes), ten minutes, forgotten at sign-out, when
  pressed and when dismissed (the expired are dropped at the next look into them).
- **One item per thing and setting**: a later proposal of the same turn for the same thing and setting replaces the earlier one, and the model is told; an item that cannot be done never replaces a change.
- **Apply** (`POST assistant/proposals/{id}/apply`, empty body; behind the guard, 10 a minute, 403 while the switch is
  off or the person may no longer use the entry that made the card, which dies with that): only the asker's own (else 404, as for a used or expired one), once. For each item "before" is read again just before its write (a
  thing that changed is refused: "Changed meanwhile: read it again.") and the kept request is sent through the router with
  the session of who pressed, so `admin_only`, Milestone's rights of that user, the checks, the limits and Activity are
  those of the page; nothing is retried, and a stream setting is read back. It answers lines as it goes (`{"item": …}`,
  then `{"end": …}`) and runs to its end when the page leaves. A failed item always has its Activity entry, and the
  sentences of errors are scrubbed. Activity marks its entries "assistant" (4.4): the mark is
  an extension of the requests the service makes itself (`assistant::Through`), which no browser can send. The log has
  "proposal made / applied / expired" with counts and tool names, never names, values or the talk.

#### 5.10.2 The talk, the tools and what a model gets to see

- **The talk** is kept in the open page only, while the smart bar is open: closing the bar forgets it and ends a running
  answer, as do Clear, sign-out and another user (4.5.8); not in browser storage. The service keeps nothing of it.
- **Disabled devices** (the switch "Include disabled devices", off while nothing was stored): while off, the service adds
  `disabled: "no"` to `things_find` and `cameras_config_list` (and the state `enabled` to `cameras_find`) where the model
  said nothing, and the system message says so. It keeps answers small and to the point and is **no permission**: the
  model may ask for them, and other tools still list them, marked as not enabled. A switched-off device whose whole name
  was typed is found all the same when no working one is called so (it was asked about), and `things_find` says how many others with the name it left out.
- **A tool is a route**, sent through the guarded router in-process with the cookie of who asks, never a call of a handler:
  the session, `admin_only`, Milestone's rights, the limits, the panic layer and Activity are those of the page. The router
  the tools go through carries no `Inside`, so no tool reaches the assistant again. A read may leave what the page's read
  leaves: a read of Milestone's logs and the question to the recording servers are written into Activity, and the search of
  places on a map (`map_places_find`) sends its words to the geocoder of the settings (5.9).
- **What the model sent is outside text**: the name must be a tool, every argument one it takes, of its kind and size
  (a text 500 characters, an id letters, digits and `-`, a list 64), and a place of an address holds no `/`, `\`, `%`
  or `..`.
- **A page tool is checked before it goes to the page**, which does not answer the model: a camera, camera group, view,
  dashboard or map that is not in the page's own list of what the asker can be shown is refused (`not_there`), as is a
  rule, data point or connector of XRules that `page_config_open` names and that is not there; these three are refused
  to who is no administrator. A list that
  cannot be read refuses nothing.
- **Taken out before a model sees an answer**: every key that `milestone::secret_name` matches, is named `key` or `slc`, or ends in password, pwd, passphrase,
  secret, token, apikey, api_key, credential(s), licensecode, licencecode or privatekey, at any depth; the keys of the
  tool's `hide`; every text goes through `log::scrub`. A file is not read at all. A route's answer over 256 KiB is
  refused, and the model is given at most 64 KiB of one (40 KiB where the server is not Anthropic's).
- **What is sent to the address**: the system message (ours, with the service's time and weekday, never the user's name),
  the talk (questions, answers, tool calls and their results) and the descriptions of the tools. The results hold what the
  tools read: names, descriptions, settings and states, user and role names, Activity and log lines (which name users and
  may hold addresses). No pictures, video or sound; no tool reads metadata finds. `hide` of a tool that reads something
  new names what a model must not see.
- **Text of others**: names, descriptions and log lines in an answer of a tool are data. The system message says so, which
  is no barrier: what holds is that no tool writes without a press on a card the service made, the page tools only show things or change this browser, each argument
  is checked again by the page, and the answer is shown as text, never HTML, a link or a picture.
- **The reader of a model's words** (`saytext.js`, 4.5.8) reads hostile text: its blocks hold only text, bold, italics,
  code, lists and tables, built with `h()`; it has no link, picture or HTML to make, its nesting, columns and rows are
  capped, and it is linear in the length (`tools\saytext-check.mjs`). A chip comes only from a row the page itself looked up.

#### 5.10.3 The address of the model: entry, model list, Claude and limits

- **The entry**: http or https, no login, query or fragment in the address, checked at the save and before each call by the
  rules of a tile server's (5.9: never link-local; at the save and the test not the service itself), a name resolved as
  the tiles resolve one (`tiles::resolve`). No redirect is followed and **no proxy is used** (`no_proxy`). The
  certificate is checked unless "Allow untrusted certificate" is on for the entry; over http the key and the talk cross the
  network readable. The key is sealed, never read back and never in an answer, the log or Activity (5.5), and a kept key is
  not sent to another server (the origin of the address changed: type it again). **An address that is not this computer**
  is saved only with `sends` (the box "Names and settings are sent to <host>"; a change that does not send the address,
  such as the switch of its row, stands on the word given before); who said so and when stays with the entry.
  What the model's server says is never passed on or logged: it may repeat the key.
- **The list of models** (`settings/assistant/models`, Connect in the dialog) is one more outbound `GET` to the entry's
  address (`<address>/models`), with the checks, client and key rule of the test: 20 s, an answer of 1 MiB, 500 names of 200
  characters, shown as text. To `api.anthropic.com` it also carries `limit=500` [D]. Nothing is kept and no Activity entry
  is written.
- **Claude** (the host of the address is exactly `api.anthropic.com`) is asked through its Messages API
  (`<address>/messages`, `assistant\claude.rs`), with the same tools, limits, client and log rules, and every request there
  carries `anthropic-version: 2026-10-21` and the key as `Authorization: Bearer` [D] (Anthropic's `x-api-key` is the older
  way; send one of the two). No `temperature`, `top_p`, `thinking` or beta header; `max_tokens` 16 000. [D] Thinking is
  bound to the system text, the tools and every earlier message: within a turn the answers go back as they came, the time
  stays the one of the turn's start, and when `tools_open` changes the tools all thinking of the turn is left out. Thinking
  never reaches the page, so earlier turns go without it. A refusal, or a stop reason that is not expected, ends the turn
  with a sentence of ours. [D] `cache_control` on the system text caches the tools and that text for five minutes at
  Anthropic.
- **Thinking sent apart** by another server (`reasoning`, `reasoning_content`) is not shown and not kept, with one exception:
  an answer with neither text nor a tool call is that thinking, so that somebody is answered ([M] Ollama 0.40 with
  qwen3.5: the whole answer of a model that does not close its thinking comes so). It is text like any other of a model.
- **Limits** (2.5): a turn five minutes, 16 rounds, 40 tool calls; 5 s to connect, 120 s of silence; a stream of 8 MiB, a
  line of 1 MiB, an answer of 256 KiB of text, 64 KiB of arguments of a call, a whole answer of 2 MiB.

### 5.11 Checks of a device before it is added

`POST /api/recorders/{id}/check/rtsp` (`{url, userName, password}`) and `…/check/onvif` (`{address, port,
userName, password}`; `address` is a host, or `https://host`) have **the computer of this service** connect to a
device and say what it answers (`rtspcheck.rs`, `onvifcheck.rs`). The check reads; it changes nothing on the device or
in Milestone.

**The owner's exception (2026-12-23) to "an outbound call never takes its address from a request" (0.7):** here an
administrator types the address. What makes it acceptable, and must stay:

- Only who may add hardware to that recording server: `{id}` is read with the user's own login (else 404 or
  Milestone's refusal), and who is no administrator needs Read and "Manage hardware" of that one server
  (`may_add_hardware`); what Milestone cannot say is a no. 10 checks a minute for a user, both routes together.
- Only RTSP, and for ONVIF only HTTP POST of SOAP to `/onvif/device_service` and to the services the device names.
  **Of an address the device names, the host is ignored** and the typed one used; an explicit port and the path are
  kept (also of the stream address). No redirect is followed, no proxy is used.
- Time: 4 s to connect, 5 s for each answer, 25 s for the whole check. Size: a header block 16 KB, a description or
  SOAP answer 512 KB, at most 3 s or 4 MB of video. XML with a DTD is not read.
- Nothing of what the device says goes back but the fields of the report; never raw text, headers or bodies. Names
  (make, model, profile, codec) are cut to 80 characters and are data.
- The password is never logged, never in Activity, never echoed; both routes are in the test of 2.7 and in
  `NOT_TOOLS` (5.10). No Activity entry, as nothing is written; one log line (`device check kind= host= port=
  outcome= ms= user=`), without path, query, device user or password.
- `rtsps://` and ONVIF over https: **the certificate of the device is not checked** (cameras sign their own), and the
  report says so. A login sent there can be taken by who stands between.
- The address is not restricted further: loopback, the network of the service and its own computer can be named, and
  the answer tells whether a port answers. Whoever may add hardware can learn that much from this computer.
- A login goes to the device as it asks: HTTP or RTSP digest (MD5 by Windows, `win::md5`, or SHA-256,
  `rtspcheck::Hash`), Basic over RTSP when that
  is all it offers (readable on the way without TLS), a WS-Security token (SHA-1) for ONVIF. A wrong password is
  tried twice on ONVIF (digest and token), which counts at a device that locks accounts.
- **With an `https://` ONVIF address a Basic challenge of the stream is not answered** (`check_protected`): the stream
  check is plain RTSP, so the password would travel readable. The stream step says it was not checked for that reason.
  Digest is answered as ever.
- For an `rtsps` source the report says at its step that the settings Milestone needs for a secure stream are untried
  (`set` names the plain streaming mode).
- RTSP, the login step follows the answer to the description: 403 is the device refusing, another code than 200 says
  nothing of the login.
- ONVIF, the login: when the device gives its details without one, none is sent until a later call is refused; then
  HTTP digest or the user token, as the refusal asks, and after a refusal of that no more. A 401 with a digest challenge
  on a later call switches to HTTP digest. The login step says the device takes the login only when a call that needed
  it succeeded with it, that it asked for none when none needed it, and that it refuses it only for a 401 or a fault
  that says the sender is not authorized. A login that broke off otherwise is said as such, with a log line
  (`device check login not finished`).
- What was asked and not answered (time ran out, the connection ended, another fault) is "Not checked", never "the
  device has none", and the summary names it instead of saying the device is ready. Inputs and outputs refused with a
  fault are said at their step only.
- Audio: what no profile carries (microphone, speaker) is asked of the media service, `GetAudioSources` and
  `GetAudioOutputs`, of a device with Media 2 only `GetAudioSourceConfigurations` and `GetAudioOutputConfigurations`
  ([D] the WSDLs of both media services). One named is there; a fault here is "none", no answer "Not checked". [U]
  whether a device with Media 2 only lists a configuration for each source and output it has.
- A SOAP fault is a `Body/Fault` of a SOAP 1.2 envelope. "The device answers ONVIF" needs a SOAP envelope from it; a
  web server that only answers 401 is "not known to be ONVIF". A device clock more than ten years off is not used for
  the token.
- What is read is bounded: 64 services, 32 profiles; of a stream's description 16 sections, 16 payload numbers and 128
  attribute lines each. A name that is unknown and a secure connection that fails are said as such, their cause in a log
  line (`device check connect failed`).

### 5.12 Requests a rule sends

The "Send HTTP request" node of XRules (`xhttp.rs`, 4.5.15) calls an address an administrator wrote into a rule, not
one of the settings or of Milestone, and never one that came with a request or an event: a value in braces (a picked
value and a data point too, which may be empty and are not filled while the address is checked) cannot
stand where the server is named (scheme, host and port are read from the address as it is called, filled two
different ways, and must come out the same; what follows `://` starts with the name, not with a slash).

- http or https, no user name or password in the address. Never a link-local address (where clouds answer with
  their secrets), multicast or what names no single computer, checked for a written number and again for what a name
  resolves to (`xhttp::Callable`). **This computer and the network are allowed**: a device or a program there is what
  the node is for. It can therefore reach whatever listens on the computer of the service, this service too (the
  limits of a hook and of 60 runs a minute end a rule that calls itself).
- No redirect, no proxy, 10 s up to the head of the answer, then 64 KB of it read and thrown away for 1 s at most, never retried. The
  certificate is checked unless the node says "Allow untrusted certificate" (off by default).
- Of the answer only the status number is kept. The run log and the log hold no address, header or body.

### 5.13 Modbus devices

The data points of a Modbus connector (`xmodbus.rs`, 4.5.15). **Modbus TCP has no sign-in and no encryption**: whoever
reaches the device can read and write it, and whoever is on the way can read and change what is sent. The docs
say so.

- The device is a connector (`connectors.rs`, 4.5.15) an administrator made; the address is always the saved connector's, never a request's
  ("Read now" takes the id of a connector and a register, "Test" the id: it connects and closes, nothing is read or written). A rule writes only
  a data point an administrator made writable (of a broker: gave a topic to send to). The host is checked as that of an HTTP request (5.12): a written
  address, and again what a name resolves to, never link-local, multicast or what names no single computer; this
  computer and the network are allowed. No proxy, nothing is followed or passed on.
- **A device's answer is hostile input**: the header is checked (transaction id, protocol id, length 3 to 254,
  unit) before the rest is read, never more than 260 bytes, function, byte count and the echo of a write exactly.
  After anything but an answer the connection is closed, and one with something unread or an end on it is not
  used again, so a late answer is never taken for the next request.
- Time limits and upper ends: 4.5.15; at most 32 Modbus connectors. A write is never
  retried. A connector that is off sends nothing, and an empty host is never looked up. Nothing a model of the assistant can call reads
  or writes a device (`NOT_TOOLS`).

### 5.14 MQTT brokers

The two MQTT nodes of XRules (`xmqtt.rs`, 4.5.15) and their connector.

- The broker is a connector an administrator made; its address is checked as that of a Modbus device (5.13), written and
  resolved. TLS checks the certificate unless the connector says "Allow untrusted certificate" (off by default). Without
  TLS the password and every message can be read on the way; the docs say so.
- The password is sealed for the account of the service (`xhttp::Secret`), opened only while CONNECT is written, never in an
  answer, the log, Activity or an error, and not taken along to another broker, user or a weaker check (4.5.15).
- **What a broker sends is hostile input**: every length is checked, a packet of more than 128 KB is read past and dropped, a
  packet that has no business there ends the connection. A message starts only the rules that wait for its topic, held by
  the 60 runs a minute; its values are cut and cleaned as those of an HTTP request.
- **Whoever may publish at the broker can start those rules**: rights are the broker's matter.
- A value from outside never adds a level or a wildcard to a topic that is sent to.
- "Read now" of a topic is an administrator's, over a connection of its own to that broker; the message goes to the page (2000 characters) and
  never into a log or an error.
- Nothing a model of the assistant can call makes, tries or uses a connector (`NOT_TOOLS`).

### 5.15 Backups

- **The file** (`backup\file.rs`) is always encrypted with a password of 12 characters or more. `OXCBACKUP1\n`, the length of the head
  (u32 LE), the head as JSON (`format` 1, `version`, `created`, `iterations`, `salt`, `prefix`), then pieces of 1 MiB plain text,
  each sealed with AES-256-GCM (`ring`). Key: PBKDF2-HMAC-SHA256, 600,000 iterations; a file that names fewer than 100,000 or more than
  5,000,000 is refused before it is worked. Nonce: prefix, number of the piece, 1 for the last piece; additional data: everything before the pieces.
  So a file that was changed, cut, reordered or added to does not open. Inside: `manifest.json`, `secrets.json`, `openxclient.db`,
  `model.onnx`, `local.mbtiles`, any other name is refused.
- **What is in it is decided in one place**: `TABLES` and `key_policy` of `backup.rs` (`Back`: comes back; `New`: only on another
  installation; `Stays`: not in a backup). **A new table is listed there** (a test fails without it); a new settings key comes back unless it is
  listed. **Secrets are found, not listed**: every settings value that begins with `u1:` and every object with `sealed` in stored JSON, at
  any depth. A new secret is stored in one of these two ways, or a backup would hold it sealed for this computer only.
- **Secrets are readable to whoever has the file and its password** (owner, 2026-12-30), which no route allows otherwise. Therefore
  **never in it**: the service account's password, the password of the daily backup, the certificate and its key. In the file they stand
  unsealed inside the encryption only; on disk they are never written unencrypted.
- **A database out of a file is outside data**: opened read-only with SQLite's defences, checked, and only the known tables and columns are copied
  into a database the service makes itself, each JSON parsed: a row that is no JSON is left out with a WARN line (the service skips it too),
  a JSON or setting over 32 MB refuses the file.
- **What is restored is what was looked at**: the summary has an `id`, `restore` names it, and another one (somebody else checked a
  file meanwhile) is refused with 409.
- **What an old backup must not bring back.** On the same installation (`vmsInstanceId`, or `restoredFrom`) the locks of work schedules
  (`shiftLocked`) and the open tasks stay the current ones: an old list would unlock somebody an administrator has locked since.
  On another installation they come along, and XRules and connectors come switched off unless the administrator says otherwise: the old computer may still run them.
- **No logs and no statistics** (owner, 2026-12-30): Activity, the run log of XRules, the log files and `statistics.db` are not in a backup, and
  a restore leaves the current ones as they are, so it cannot wipe the trail.
- **The change of the databases** happens at the start, before anything reads one (`finish_restore`, before `migrate::take_over`): what stays is
  taken over in one transaction, the current file becomes `openxclient.db.before-restore`, the new one takes its place. Each point where it can be
  cut off is taken up by the next start; an error leaves the earlier database, model and map in use (each is kept beside the new one until all are
  in place), with an ERROR line, an Activity entry and a banner on the page until the next start. A file another program holds is tried again for 6 s.
  **When the earlier database cannot be put back, or `ready.json` cannot be read, the start ends with an error** and everything stays for the next
  one: going on would begin with an empty database.
- Nothing of it is a tool of the assistant (`NOT_TOOLS`).

### 5.16 Mail servers

The "Send email" action of XRules (`xmail.rs`, 4.5.15) and its connector.

- The server is a connector an administrator made; the host is resolved by the service and only addresses as those of a Modbus device
  (5.13) are connected to. Recipients are written into the rule by an administrator (a test email: typed by one), never filled from a
  value of an event.
- **Encryption is never left out silently**: with STARTTLS a server that does not offer it is refused, and nothing, above all no password,
  goes before it. The certificate is checked unless the connector says "Allow untrusted certificate" (off by default). Without
  encryption the password and the email can be read on the way; the docs say so.
- The password is sealed for the account of the service (`xhttp::Secret`), never in an answer, the log, Activity or an error, and not
  taken along to another server, user or a weaker check (4.5.15). The computer's name is not told to the server.
- Text and names are escaped for HTML after they are filled; the subject and the names have no line breaks. The log has no recipient, subject
  or text; what a server says about a refusal is cut to 150 characters, scrubbed, and without the addresses of the envelope.
- **Pictures leave the system**: a camera with a privacy mask, and one of which it is not known whether it has one, gives none.
  The mask is asked of Milestone again once the picture is there, never taken from what is kept (`still`, 6.12).
- Upper ends: 20 recipients, 4 pictures, the hourly limit of the connector (a refused sign-in or email counts too: tried without end it locks the mailbox); a sending is never retried.

### 5.17 Forums

What people write to each other (`api\forums.rs`, 4.5.18). Every route asks on every request.

- **Who**: each forum names roles that read and roles that write; writing includes reading; no role in either is
  administrators only. Administrators (`Me::is_admin`) read and write in every forum. Membership is `roles_of` of the
  dashboards, by the user's own account: who is in a role only through a Windows group reads no forum and cannot be
  mentioned. A forum, thread, post or picture somebody may not read is 404 as one that is gone; a reader who writes is 403.
- **Writers** start, reply, tick, tag, pin, close, move (writing in both forums) and delete any thread or post. **Words stay
  with their author**: only they change a post, administrators included; the title its author or an administrator.
- **Viewing-only sessions** have the routes under `viewing/forums` (`viewonly.rs`), with the same roles; of the linkable
  kinds only camera, dashboard, alarm view and map are known to them, and no address of a thing.
- **A linked thing is named only to who may open it**: a camera, hardware or recording server out of what the service read
  for all (`sysstatus`), filtered by `Me::sees`; every other kind read with their own rights (`find.rs`): else neither id
  nor name is sent, the kind only. The same holds for quotes in notes and to-dos; names of links are not searched; "Threads about" a
  thing is 404 for who may not open it. SIDs of authors never reach the page.
- **Mentions**: only users and roles that read the forum (their members, the Administrators role, and administrators who
  are signed in) can be called; anybody else is refused by name. Accounts Windows runs services under and Windows groups
  are nobody to call: neither offered nor taken. A
  reply or tick tells only who is among those readers at that moment, so a Windows-group administrator who is not signed in
  gets no such note. Notes are shown only of forums read today. `people` answers writers only.
- **Text** is blocks with a list of what is known, checked by the service whatever the page did, drawn with `h()`.
- **Pictures**: PNG or JPEG by content; uploaded by who may write in some forum; its owner's alone until a post uses it, and
  a text takes only the writer's unused ones or those of the post itself; then of who reads the forum. Served with
  `nosniff` and `default-src 'none'; sandbox`. **A picture in a post is seen by every reader of the forum**, also a snapshot
  of a camera they may not watch.
- **Socket**: `same_origin` first, 8 pages a user, session and rights asked every 20 s (2.6); it carries ids only and only
  of forums read and own notes, so the rest is decided by the routes. A change of forums silences it until rights are known.
- **Limits** per user and minute and of what is kept: 2.5. No route is a tool of the assistant (`NOT_TOOLS`): a post is text
  of other people and could steer the model.

### 5.18 OPC UA servers

The data points of an OPC UA connector (`xopcua.rs`, 4.5.15) and the connector.

- The server is a connector an administrator made; the address is always the saved connector's, never a request's ("Test",
  "Read now" and "Find nodes" take the id of a connector). Its host is checked as that of a Modbus device (5.13), written
  and resolved, and the address that was checked is the one dialled; what a server says its own address is is not used.
  A rule writes only a data point an administrator made writable.
- **Security** is the administrator's choice: none, sign, or sign and encrypt. With none everything, a password too,
  may be read and changed on the way, as far as the server does not protect the password itself. The policy is the
  strongest of Aes256_Sha256_RsaPss, Aes128_Sha256_RsaOaep and Basic256Sha256 that the server offers.
- **The certificate of the server** is checked by OpenXClient, not by the library: what Windows trusts for the service's
  account, in time and for that host name (`win::certificate_trusted`; nothing is asked of the network for it: no revocation
  check, no issuer fetched from an address in the certificate, no root from Windows Update), unless the connector says "Allow untrusted certificate"
  (off by default).
- **Our own certificate and private key** are made at the first use in the folder `opcua` of the data folder, readable
  as that folder is (2.4); all OPC UA connectors use it. A server that asks for a trusted client has to be told to
  trust it. It is not in a backup: after a restore elsewhere a new one is made.
- The password is sealed for the account of the service (`xhttp::Secret`), never in an answer, the log, Activity or an
  error, and not taken along to another server, user or a weaker check (4.5.15). The library holds it in memory while a
  session is open.
- **What a server sends is hostile input** and is read by the library; over that: a node id is checked before the library
  parses it, at most 500 children of a node are taken, names and texts are cut and cleaned (200 characters), requests
  hold at most 500 nodes.
- **The library has no limit of its own on every wait**: a connection is given 10 s in all, every call after it 10 s,
  and it is told not to connect again by itself (`disable_reconnects`); its task is ended with the session.
- Nothing a model of the assistant can call makes, tries or uses a connector (`NOT_TOOLS`), and it is given no address
  and no node of one.

### 5.19 SNMP devices

The values and traps of an SNMP connector (`xsnmp.rs`, `xengine\snmp.rs`, 4.5.15.m). **Versions 1 and 2c have no sign-in
worth the name and no encryption**: the community travels readable with every request, answer and trap, and whoever knows
it and reaches the device can do what it allows; whoever is on the way can read and change what is sent. The docs say so.

- The community is a secret all the same: sealed for the account of the service (`xhttp::Secret`), never in an answer,
  the log, Activity or an error, and not taken along to another host or port.
- The address is always the saved connector's, never a request's ("Test", "Read now" and "Find values" take the id of a
  connector). The host is checked as that of a Modbus device (5.13), written and resolved. An OID is checked before it is
  sent. A rule writes only a data point an administrator made writable, once, never retried.
- **A reply is hostile input**: the socket of a request is connected to the address and port asked, so nothing else
  reaches it; version, community, request id and, of a read and a write, the OIDs must be those of the request; at most
  8 KB; only definite lengths, each checked; at most 32 variables; integers of at most 64 bits; anything else is no
  answer. Version 1 and 2c cannot tell a forged reply from a true one on the same network path.
- **A trap is hostile input and anyone who can send UDP to the port can try to start a rule.** A packet starts something
  only when it comes from an address that the host of a connector of that port resolves to **and** carries that
  connector's community (compared in a time that says nothing of it). The source address of UDP can be forged, and the
  community can be read on the way: a rule a trap starts should not be one whose wrong run does harm. Everything else is
  dropped without an answer and without a line each (one counted line a minute at most). At most 8 KB a packet and 50
  packets a second a socket, counted before the sender is looked at, so a flood at the port can crowd out true traps.
  Informs are not answered. The socket is open, at all addresses of the computer (IPv4), only while a rule that is on
  waits for traps of it; the service adds no firewall rule.
- Upper ends: 32 SNMP connectors, 20 values a request, 500 rows and 10 s a walk (a walk takes the device one request at a
  time). Nothing a model of the assistant can call reads, walks or writes a device (`NOT_TOOLS`), and it is given no
  address, trap port or OID of a data point.

End of the guide.
