> Part of the guide `AGENTS.md`: section 9, the decisions log. A decision here is not reopened by a change; ask the owner.

## 9. Decisions log (2026-12)

| Decision | Reason |
| --- | --- |
| XProtect 2026 only | One version to measure and test; older systems get a sentence, not a fallback. |
| Everyone signs in with their own Milestone login | Milestone decides what each person may do; no second permission system. |
| Service account only for background work and shared reads | Needed without a user present; results are filtered per user. |
| The typed name decides between Windows account and basic user (backslash or "@"), no switch on the sign-in card; never one way after the other | Nothing to choose for anybody; a second try with the same password is a second guess and can lock an account. A basic user whose name has an "@" is looked up first, so nobody is locked out. |
| A new password Milestone asks for is set on our sign-in page, by the service account | Owner's decision (2026-12-16): nobody should need another client for it; the old password, taken by Milestone in the same request, is the proof of who asks. |
| The Windows handshake through Windows' own SSPI, package Negotiate, on a connection of its own | No cryptography and no dependency of ours; Negotiate takes Kerberos where a domain offers it, else NTLM; NTLM signs in the connection, so one of the shared client could carry the next user's request. |
| External sign-in: the service runs the flow with Milestone's own client for web pages; no client of ours is registered, and the own form stays | Owner's decision (2026-12-16) that it stands beside the form. The page never holds a token, and `VmsWebClient` is the one whose addresses an administrator can enter. |
| A provider with claims, or a claim a role goes by, is not taken apart by one press | Milestone refuses both; what locks people out is done step by step. |
| Password in memory only; Remember me 30 days sliding, 90 days at most | Token renewal needs it; nothing sensitive on disk; no session lives for ever. |
| Own data areas (settings, log, folders, Activity, groups, schedules, reports) for Administrators only, reads included | Milestone cannot guard what is not Milestone's; a list of who works when is not for everyone. |
| `admin` is asked again while a session runs | Somebody taken out of the Administrators role must not keep its rights for a day. |
| A refusal by Milestone to say whether somebody is an administrator means no; silence keeps the last answer for 15 minutes | Rights must not outlive Milestone's word for long, and a restart of Milestone must not demote everybody at once. |
| The stored password is sealed for the account of the service, which is a virtual service account | Any program on the computer could unseal a machine-scope value; LocalSystem was more than the service needs. |
| First setup only from the service's computer | Nobody on the network can claim a fresh installation. |
| Loopback is "the computer of the service" at sign-in only without a forwarding header | Behind a proxy on the same computer everybody is loopback. |
| Sign-in attempts are counted before Milestone is asked, by name and address, by address and for all | A burst of guesses must neither get through nor lock a user out from their own computer. |
| The service's own computer is not held back by the per-address and overall sign-in counts | The administrator at the console must get in while somebody floods the page from outside. |
| Sign-in gives up after 20 s | A person waiting for a busy management server gets a sentence, not a minute of nothing. |
| Cookie `__Host-` over HTTPS; nosniff; no redirects followed | Cheap, and each closes a door. |
| No `Strict-Transport-Security` header | A browser holds it for the whole host name on every port; the host is usually the management server, whose pages over plain HTTP it would break. |
| Firewall rule for the Domain and Private profiles only; `FIREWALLPUBLIC=1` adds Public | A laptop on a public network does not offer the page; a stand-alone server whose network Windows holds for public is reached again by a choice. |
| Installer: a value on the command line wins over the remembered one; the same version built anew upgrades | What is typed is what is meant; two products of one name must not stand side by side. |
| Installer: a data folder that cannot be trusted is renamed aside and a new one made, without a question; nothing is deleted | Owner's decision (2026-12-16): anybody can make a folder under `%ProgramData%`; the installation goes on, and what was there can be looked at. |
| Installer is not signed | No certificate for the first release; documented for users. |
| The service stops within 25 s | Windows Installer gives a service 30 s; an upgrade must not fail because a request was half way. |
| Nobody holds more than 4 of the 6 request slots; lists are capped; costly reads are limited per user | One busy page must not starve the others. |
| No retry loops against a silent Milestone: a breaker with a visible countdown | Hammering a server that does not answer keeps it from recovering. |
| A lock of ours is forgotten only after two readings 60 s apart did not name its user | Two short lists seconds apart are one hiccup. |
| The rename was done in one step, with a new installer upgrade code | Nothing was ever released under the old name; an "upgrade" into an empty data folder would have looked like one and behaved like a new installation. |
| Data of the earlier name is copied by the service itself at the first start, never moved or deleted | Whoever ran a pre-release keeps working; the old folder stays as the way back. |
| That copy: database first, rename last, every file checked (owner SYSTEM, Administrators or the own account; who may write; no links), an allow-list from `tls\`, tried again until this installation has something of its own | A take-over that stops half way must not be the end of it; anybody can make a folder under `%ProgramData%`, and such a folder must not choose the management server or the certificate. |
| No take-over while the service `MilestoneCommander` runs | Two services would lock and unlock the same users. |
| `MC_LISTEN` / `MC_DATA` are still read, with a warning | A start script of a pre-release keeps working and says what to change. |
| Browser storage: theme and remembered user name are carried over, the rest starts anew | Cheap for the two that are noticed; widths and last tabs are not worth code. |
| The import of user groups from the predecessor service (MAUARM) was removed | It read a file of a program nobody else has, and the service's own account could not use it. |
| A first-start tour of five pages, once per installation, to the first who signs in, kept on the service; no way back to it | Owner's decision (2026-12-16), the one exception to "no in-app help": the first person meets what is where once; help stays in the documentation. Kept on the service, not in the browser, because it is once for the installation, not per user or browser. No Activity entry: it changes nothing anybody works with, and the log line says who saw it. |
| Two modes: configuration and viewing | Operators and administrators need different screens. |
| Recording servers only under Servers in the tree; Overview is the dashboard | One place per thing. |
| Server aspects are tabs on the page, not tree nodes | Tabs first. |
| Archives of a storage are made, changed and deleted on the Storage tab; a smaller size, a shorter retention time, a lower frame rate and a delete are asked about first; only daily schedules are offered | Owner's decision (2026-12-16); what costs recordings is never done by one press, and the numbers of weekly and monthly schedules would be a guess. |
| No "Advanced" section: useless rows are hidden | One flat, short page per thing. |
| No Refresh buttons, no in-app help | Pages keep themselves current; help lives in the documentation. |
| Hardware removal without typing the name | A clear confirm dialog is enough. |
| "Add hardware" is shown by Read and "Manage hardware" of a recording server | That is what Milestone asks for; Edit of the recording server is another right. |
| Serial number stays hidden | Not useful to the reader, kept out of screens. |
| Firmware update stays out | Too risky for the benefit. |
| Token refresh stays as it is | Works; no gain from changing. |
| Licence code in full for Administrators only, last four for others | It is a secret of the owner. |
| Clear-permission tasks are tested on throwaway objects only | They cannot be undone. |
| An own date and time field instead of the native one | The native field follows the language of Windows, the rest of the page that of the browser. |
| No service worker for the installable app | Not needed for the install prompt; nothing of the API may be cached. |
| Viewing mode: one tab per thing shown; every pick opens its own tab (owner's correction 2026-12-16; Ctrl / Shift grow a selection in the open tab); Live / Archive for all tabs; a sequence goes through the tabs and waits while a dialog is open | The owner's wish (tabs beside the round button, pin, close, sequence of 10, 30, 60 s); a tab that is open already is chosen again, and one mode for all keeps a rotating wall in step. |
| Switching tabs keeps the live connection of a camera that stays in the grid, and closes the others | No needless reconnect, and still one subscription per camera per page. |
| A smart bar in both modes, Ctrl+K by default and a Client Setting; no Space alone as in the SmartBar plugin | Owner's wish, after the plugin; Space plays and pauses the Archive and types into fields. The key needs a modifier (or is an F key) and never one the page or the browser uses. |
| The smart bar offers what the page shows the user already and has no route of its own | Rights stay where they are decided (the service's filtered reads and the tree); nothing new to guard. |
| The smart bar never deletes or changes anything | A palette is pressed fast; what cannot be undone keeps its own dialog. |
| A change of an XProtect view other than its name makes it anew: new one first, under a name of its time, then the old one deleted, then the name | Owner's decision (`ApplyViewToView` is untried); a group takes no name twice, and a view that is never missing is worth a moment of two. |
| One kind of view: the views of XProtect, called Views, in their folders (Milestone's view groups, made, renamed and deleted while empty here); own views removed without moving them, the table left in the database; a view moves to another folder by being made anew there; an XVideo-Wall entry that showed an own view shows "A view that is gone" until it is changed | Owner's decision (2026-12-18): one place for views, which the Smart Client shows too, and whose rights Milestone keeps; two kinds of the same thing confused. |
| Archive for everyone with Playback permission | Same rule as Milestone's own clients. |
| Recordings are played, looked up and exported with the user's own recorder token, live view with that of the service | Owner's decision (2026-12-17): Milestone itself then decides who plays what, the time limits of a role included (it keeps them for the user's token only). A live connection is shared by everybody who sees the camera. |
| The Archive timeline has a row per camera, read with one request for the whole view | Where each camera has recordings is seen at a glance; per-camera requests would multiply with every drag. |
| PTZ v1: basics only; recording dot on tiles stays | Ship the useful core first. |
| PTZ presets are made, changed and deleted here, and a PTZ camera in Live has an icon with a menu that sends it to one (2026-12-16) | Owner's wish; it replaces "presets are used, never changed". |
| The camera's own presets are not taken over (`GetDevicePresets`) | What it does to the presets there is not documented, and it was not tried. |
| After a PTZ refusal nothing is sent until the gesture ends | A held pointer must not hammer the recorder with requests it refuses. |
| Export writes Matroska and MP4 with own muxers, without re-encoding | No ffmpeg to ship; the camera's own video stays bit for bit; every player and Chrome read it. |
| MP4 is fragmented, a fragment per group of pictures | It is written as the groups arrive, needs no index of the whole file in memory and stays readable up to the last fragment. |
| Several cameras are one file per camera in a stored ZIP, not one file with several tracks | Every player shows a file of one camera; cameras may have different codecs; a camera that fails leaves the others. Stored, because video does not compress, and the ZIP is put together while it is sent. |
| An export carries SHA-256 sums in `export.txt`, not a signature | A sum shows a change; a signature would need a key that a recipient can trust, which the service does not have. |
| "Export created" in Activity has the SHA-256 of every video file, not of still images | The export and its `export.txt` are deleted with the download, the entry stays: the search of Activity finds the exports a file can be from, with who and when. Up to 10,000 pictures would make an entry of 660 KB. |
| One video file is downloaded as a ZIP too | Whoever receives it gets `export.txt` with who, when, why and the SHA-256; a file alone carries none of it. |
| No XProtect format, no AVI, nothing burnt in | Only Milestone's .NET libraries write the XProtect format; the rest means coding the video anew. |
| Exports run in the service, limited (24 h of recordings, 16 cameras, 2 GiB a file, 2 at once, one per user, 20 GiB together, 2 GiB free disk, kept 24 h) | The browser may go away; the disk of the service must not fill. |
| An export is deleted by the download that took its whole file; completion is what the service handed to the connection | The owner's rule: a file that was fetched has no reason to stay. The browser does not tell the page when a download is done, so the service decides by what it sent. |
| A reason before playback and export is a switch of a user group, not a page with its own list of users and groups | Owner's decision (it replaced a planned node "Playback / Export › Comment"): one place for who belongs together; a single user gets a group of their own. |
| The service refuses archive and export without a reason; the page only asks first | The page can be bypassed; Milestone knows nothing of the rule. |
| Alarms for every signed-in user, with the user's own login, in the Viewing mode only | Milestone decides who sees and changes which alarm; alarms are an operator's work beside the pictures. |
| The Alarms entry of the switch carries the number of new alarms (an exception to "no numbers") | Whether something waits is the one fact an operator needs without opening the list. |
| Alarms are followed by a reading every 5 s from the last change seen (2 s of overlap), not by the events socket | One cheap request with Milestone's own filter; nothing held open per viewer. |
| The sound of a new alarm is off at first, made by the page itself and played once per browser | Owner's wish for a setting that is off; two tones need no file and no licence, and a wall of windows must not play a chorus. |
| One `PATCH` per alarm, not `alarms/Bulk` | Bulk chooses by filters, not by ids; one PATCH per alarm gives one outcome and one Activity entry each. |
| Assigning writes Milestone's own form of the user (`name ([basic]\name)`, `name (DOMAIN\name)`) | It is the form Milestone writes into the history, so its clients show the same person. |
| An alarm is assigned only to who Milestone says may see it, checked by the service for each alarm | What the Smart Client offers in the same place; an operator learns no other names, and no free text gets into the alarm. |
| States, priorities, definitions and reasons are read with the service account and kept 5 minutes; an old one is handed out while one reading renews it; no lock held across Milestone (6.16) | They are the same for everybody and read on every change; no alarm request waits for a slow management server because of them. |
| "Rules and events" is a node of the Configuration tree between Servers and Devices, for everybody, with the user's own login | Milestone decides who may see and change them; the controls are shown and Milestone's refusal is said. |
| A rule is written whole after a check, never in parts; a look-ahead never has a stop; every write is read back | One partial write made every rule unreadable (section 7). |
| A rule that is to be off is made held back by conditions that are never true, then switched off, then given its own | A rule is created switched on; "off" must mean never live, not live for a second. |
| A new rule is on unless the wizard's switch is unticked | Owner's decision: a rule is made to run; the Finish step says what it does before it is made. |
| A rule made switched off is one Activity entry; its steps are log lines | Owner's decision: one thing was done; the log says how. |
| A rule is shown as a card When → If → Then → Until, each block opens its step of the wizard | Owner's decision: it reads like the list's strip and has room for long names, where a sentence of framed parts wrapped badly; the wizard is the one way to change a structure. |
| Stop actions of plug-ins are offered, with the keys the look-ahead names for the same action at the start | Owner's decision; their ids are those of one system, so Milestone is asked, and nothing beyond what it names is taken. |
| A choice is shown and written in words: Milestone's `displayName`, else a small table, else CamelCase taken apart | Owner's decision: "EventTriggered" is no word. |
| An action with devices that a rule did not have makes the rule anew, after a question | Milestone does not take it in place; the question says the id changes. |
| A copy of a rule or an alarm definition asks for its name; a copied rule is off | Two of one name confuse; a copy that runs at once would double what the first does. |
| The instructions of an alarm definition are left out | Owner's decision; set in the Management Client. |
| No test e-mail of a notification profile | Owner's decision: the product never sends mail. |
| An unreadable rule is removed through the SOAP configuration interface, by administrators only | It is the one way that worked, and it goes past Milestone's own checks. |
| The server report redacts by value long random secrets and the service account's password (a short one as a whole word), never a user's password | The service password must never leave; a user's short word replaced everywhere would show where it stood. |
| A CSV of a log is an Activity entry, as the server report is | What people did leaves the service in one file; who took it, and with which search, must be found later. |
| The server report never carries the list of who is who | An anonymised report with its key beside it is not anonymised. |
| The log is INFO by default and one line per action; polls are DEBUG | Everything needed to follow an action, without drowning it in what repeats. |
| Detailed logging always turns itself off after an hour and is never stored | It is switched on to catch one thing and then forgotten. |
| Screenshots of the site: video pictures are blurred; everything else is an invented system: the answers of the service to the page are replaced in the browser (requests intercepted, writes blocked) by invented users, names, ids, documentation addresses, log lines and a certificate, so every place of the page agrees; licence codes are dots. Right before each picture the whole text of the page, titles and attributes included, is searched for the real names, addresses and ids of the system, and a hit means no picture; then a person or agent looks at each at full size | The test cameras replay third-party footage; a log names real users and objects. |
| The "Documentation" entry of the corner and the Start menu entry exist only when the build carries the documentation | A build without the site still works and shows no dead link. |
| Repository `Cacsjep/openxclient`, public, with a fresh history | The old history holds details of a test system and private author addresses. |
| GitHub Pages publishes the website on every push to `main` that changes it (owner's decision, 2026-12-16) | The repository goes public with the first release; the site and the code say the same. |
| The website has the look of the owner's other Starlight sites (community look: notched header, dotted head, strips, footer), with OpenXClient's yellow, mark and wording; the start page calls it an open source project for a new front end and invites contributions | Owner's decision: one family of sites; OpenXClient is built together until it is feature complete. |
| The website loads Inter from its own files, never from another host | The look of the family; the offline copy inside the product must load nothing from elsewhere. |
| `cargo audit` and the check of the guide run in CI | Known vulnerabilities and a guide that drifted are found by the machine. |
| GitHub set-up as in the owner's other project: Dependabot weekly (cargo, npm, actions; grouped, no majors), a daily dependency audit, CI parts chosen by what changed with one `ci-success` check, CODEOWNERS | Owner's wish; a new advisory is found on the day without a change of code, and an update arrives as one pull request per ecosystem that CI checks. |
| No CodeQL workflow, no build attestation, no cargo-deny yet | CodeQL runs by its default set-up, switched on in the settings of the repository (`RELEASING.md`), which needs no file here; the other two add work without a need yet. |
| A package version is 7 days old before it is taken; security updates at once | Owner's decision (2026-12-16): a package somebody took over is mostly found out within days. |
| AI use is one free line in a pull request, no label and no sign-off | Owner's decision (2026-12-16): most code here is written with an agent; what counts is that the person has read it, run it and answers for it. |
| Workflows of every outside contributor wait for the owner's approval; only actions pinned to a commit run; only an administrator makes `v*` tags | Owner's decision (2026-12-16); settings of the repository, listed in `RELEASING.md`. |
| Test data uses documentation address ranges and invented ids and names | Addresses and ids of the test system had found their way into tests. |
| A storage and its archives are shown as a flow, Record → Archive → Deleted, like the rules, always from top to bottom, never side by side | Owner's wish (2026-12-16): what happens to a recording, and when, is read from top to bottom. |
| What is built counts as built in the feature sheet, the README and the docs, tried against a real system or not | Owner's decision (2026-12-16): users report in issues what does not work. The guide for us keeps what was never run. |
| XVideo-Wall: own entries, administrators only; targets are users and user groups, never screens; no conditions inside an entry; its own tab that never takes the Archive, a dialog or the Configuration; firings are log lines, changes and Show now Activity entries | Owner's decisions (2026-12-16): Milestone's Smart Wall stays out; what an operator does is not taken from them; conditions are a rule's work. |
| XVideo-Wall listens with the service account, one events socket, only while somebody of an entry views | One connection whatever the number of pages; nothing is held open for nobody. What is shown is read with each user's own login, so the wall adds no right. |
| Activity names Milestone's reason on every refused write (owner's decision, 2026-12-16) | "It failed" sends the administrator to the log; the reason is known at that moment. |
| Settings pages are cards; the settings of a camera are a table with a column per stream; the tab Streams is gone, its uses stand on the stream, and only streams in use are shown | Owner's choice out of five drafts (2026-12-17): the long flat lists were hard to read, and a camera that offers eight streams mostly uses one. |
| Milestone's event log for administrators only, with every event Milestone keeps (live feeds too); the Archive timeline in blue (recorded) and red (motion) | Owner's decisions (2026-12-17): the event log is for finding out what devices did; a quiet blue and a strong red tell continuous recording from motion at a glance, where a grey looked like nothing. |
| Dashboards are OpenXClient's own objects under the area Visuals, seen by Milestone roles chosen per dashboard, opened in a tab or referenced from a view cell | Owner's decision (2026-12-18); it replaces "a dashboard is a cell of an XProtect view, kept whole in it": one dashboard is shown in many places and changed in one, and who sees it is said once. A dashboard of the earlier form is shown as gone, not taken over. |
| A dashboard has no web page widget; pictures and audio of other sites are loaded by the viewer's browser, never fetched by the service | Owner's decision (2026-12-17): most sites refuse to be framed, a frame in the page weakens its protections for little use, and a snapshot or proxy on the server would run foreign pages there and reach into its network. |
| Several cameras are set together by choosing them in the tree; a device group is one way to choose | Owner's decision (2026-12-17): Milestone's way makes a group necessary for a single change. |
| Maps (floor plans and geographic maps) are OpenXClient's own objects under Visuals, shared with Milestone roles as dashboards are; the service holds the maps, the tile-server entries and a key per entry, and the page knows one tile route (server id, z, x, y) and one route for the parts of a style, never a provider, an address or a key | Owner's decisions (2026-12-18, `docs\plans\maps.md`, 7 and 14): a provider (OSM, Azure Maps, a self-hosted server, later others) can be changed without a change of the page, a key never travels to a browser, and the CSP stays `'self'`. |
| Floor-plan pictures are PNG or JPEG only, never SVG; stored in the database (table `map_pictures`, 6 MiB each, 256 MiB in all), decided by content, served with `nosniff` and a sandbox CSP. The hover card of a camera on a plan shows a short live picture of the camera (no still route exists); a real still route may replace it. | A picture that can carry script must not come from our origin; one file keeps backup and removal simple; the owner may ask for a still route later. |
| The service stores and prefetches no tile: every request is one call to the provider, its `Cache-Control` and `ETag` passed on, limited per user, with a cap on size and on calls at once | Owner's decision (2026-12-18): every provider, also those whose terms forbid storing (Google Map Tiles), is treated alike; whether the terms allow passing tiles through a server is the customer's own responsibility. |
| MapLibre GL JS is approved as the one dependency of `web\`, for the geographic map of phase 3, vendored like `web\kit\` with its licence and a `THIRD-PARTY-NOTICES.md`; the product bundles no font (glyphs come from the customer's style) | Owner's decision (2026-12-18); nothing of it is in the tree before phase 3, which records the exception again when it ships. |
| `AGENTS.md` and `CLAUDE.md` in sync, without private details | One source of truth, readable by everyone. |
| The guide is a short register, `AGENTS.md`, with the bulk in topic files under `docs\agents\`; the section numbers stay | `CLAUDE.md` loads `AGENTS.md` into every agent session; a guide of 160k tokens filled it before any work began. Kept numbers keep every reference "(6.13)" in code and docs true. |
| npm scripts are off for the site (`ignore-scripts`) and globally on every computer that works here | Owner's decision: a package that is taken over runs its code at the installation; nothing here needs such a script. |
| The rules for contributors and their agents stand first in `AGENTS.md` (section 0), and a script checks what a script can | OpenXClient is written almost wholly with agents and open to everybody; some tools load only the beginning of a long file, and a rule that is checked needs no reviewer's memory. |

Settled with the owner: GitHub owner `Cacsjep`, copyright holder "OpenXClient contributors", first
version `0.1.0`. Still open: the install test on a test computer, the date of the first tag, code
signing, review of the "not planned" rows of the feature table.

End of the guide.
