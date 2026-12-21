# Plan: sub services (first one: MIP)

State: decided by the owner and built, 2026-12-21; what it does is in the guide (2.10, 6.20). Different from this plan: the helper ends
after 10 minutes in which nobody looked, `hello` and `connect` are two messages, and its log lines carry no `rid`. Open: a Smart
Client without plug-ins, the library under the service's virtual account, an upgrade while the helper runs (`RELEASING.md`).

**Goal.** What Milestone offers only through its .NET library (MIP SDK) becomes usable in OpenXClient, without the
administrator installing, updating or even seeing a second thing. First use: **who is connected** (`WhoAreOnlineRequest`).
A later sub service finds everything prepared: start, stop, log, version, installer, tests.

Labels [M], [D], [U] as in `AGENTS.md`.

## The proposal in short

1. **All in one installer.** No upload, no download, no page to manage it. One version, one update.
2. **A sub service is a child process of our service**, not a Windows service of its own: no port, no account, no firewall rule.
3. **They talk over stdin and stdout**: JSON-RPC 2.0, one message a line.
4. **One program for all of MIP** (`openxclient-mip.exe`) with several functions; messaging is the first.
5. **Without it everything else works.** Only the function that needs it says why it is not there.

### Why no zip to upload

- Whoever is administrator in the page could run any program on the server. Today "the service downloads and runs nothing" (5.4).
- The page for a function is part of OpenXClient anyway, so a sub service alone brings nothing new.
- Two versions that must fit each other are a source of faults; with one installer they always fit.

So there is no manifest file either. What a manifest would say, the program says itself in its first answer (`hello`).

### Why one MIP program and not one for each function

Each process costs about 65 MB of memory [M] and a login of its own, with the same libraries. A second program is made only
for a reason: another runtime, large libraries (video codecs: 288 MB instead of 10 MB [M]), or code that may crash.

## What was measured (2026 R2, MIP SDK 26.2.1, throwaway program)

| | |
| --- | --- |
| Login with an access token handed over (`ManualMipTokenCache`, documented for this) | works [M] |
| Start until ready | 2 to 3 s [M] |
| `WhoAreOnlineRequest` | 9 to 14 ms [M] |
| Somebody connects | reported by itself (`EndPointTableChangedIndication`) [M] |
| Files needed | 23, 9.6 MB, 2.6 MB zipped [M] |
| Memory | about 65 MB [M] |
| A client that ended, cleanly or killed | still listed after 110 s, the end of the measurement [M]; when it goes: [U] |
| Name of a client that logged in with a token | "Unknown OAuth user" [M] |
| Smart Client without a plug-in that uses messaging | may not be listed (Milestone's forum, 2017) [U] |
| The library under the service's virtual account | [U] |
| A renewed token after the first one has expired | [U] |

The documented WebSocket Messages API carries only topics of one's own; it has no list of who is connected [D].

## Protocol

```
→ {"jsonrpc":"2.0","id":1,"method":"hello","params":{"protocol":1,"server":"https://vms.example/","token":"…","untrusted":false}}
← {"jsonrpc":"2.0","id":1,"result":{"protocol":1,"version":"1.1.0","functions":["online"]}}
→ {"jsonrpc":"2.0","id":2,"method":"online.list","params":{"rid":"…"}}
← {"jsonrpc":"2.0","id":2,"result":{"clients":[{"name":"…","type":"SmartClient","host":"…","endpoint":"…"}]}}
← {"jsonrpc":"2.0","method":"online.changed"}
← {"jsonrpc":"2.0","method":"log","params":{"level":"warn","text":"…","rid":"…"}}
```

- `id` joins answer and question, so several may be open. A message without `id` is one the sub service sends by itself.
- `hello` is always first. Another `protocol` or `version` than ours: not used, one ERROR line.
- `token` hands over a renewed token before the old one ends (the library cannot renew it [D]).
- **Only messages go to stdout.** What a library prints is turned to stderr, and each line of that becomes a log line.
- Limits: 4 MiB a line, 64 open requests, 10 s a request. A line that cannot be read is logged and dropped.
- **Fixed methods only.** There is no "send any message": a message can move a camera or start a recording, so each such
  function gets a method, a check of rights and an Activity entry of its own.
- Large binary data (video, sound) does not fit this; a sub service that needs it gets a second pipe with binary frames.

## In our service (Rust)

One new module, `src\subservice.rs`, that knows nothing of MIP; a second, `src\mip.rs`, with the methods of this one.

| Topic | Rule |
| --- | --- |
| Program | from the folder of `openxclient.exe` only (`services\mip\`), full path, never from the settings or a request |
| Start | when a function is first needed, then it stays; again after a change of the connection |
| States | not installed, starting, ready, failed (with a sentence) |
| Crash or no answer | open requests fail at once; restarted after 5 s, doubled up to 5 minutes; `log::trouble` and `recovered` |
| Stop | end of stdin, 3 s, then killed; inside the 25 s of the service's stop (2.6) |
| Our service is killed | Windows ends the child with it (job object, in `win.rs`), so no orphan and no locked file at an upgrade |
| Login | the service account's token; certificate checked as the connection says (5.6) |
| Secrets | token over stdin only, never on a command line or in the environment |
| Log | its lines go through our log (part `mip`), with the `rid` of the request and `log::scrub`; a start line has version and pid |

No new crate: `tokio` gets its feature `process`; `serde_json` and `windows-service` are there.

## The .NET program

- `services\mip\` in the repository, .NET Framework 4.7.2 or newer: part of Windows Server 2019 and newer. Missing (an old
  Server 2016): the function says so, the rest works. Nothing is installed for it.
- Few files: read a line, run a method, write a line; one class for each function.
- Packages: `MilestoneSystems.VideoOS.Platform.SDK`, exact version, with a lock file, from nuget.org only. The build copies a
  **list of files** (the 23), not all 182. A test starts it from that folder, so a missing file is found in CI.

## Shipping

### Version: one number, in one place

- It stays `version` in `Cargo.toml`. The build hands it to the .NET program (`-p:Version=…`), which has no number of its
  own in the repository. So a release raises one number, as today, and step 2 of `RELEASING.md` does not grow.
- `hello` answers with that version, pre-release part included; ours and its must be the same text. They can differ only when files
  were mixed by hand: then it is not used, one ERROR line, and the card says that the installation has to be repaired.
- `protocol` is raised only when the messages change. It guards a developer who built one half and not the other.
- A change in the .NET program alone is a normal patch release of OpenXClient. There is no release of a sub service by itself.

### Build

`tools\build-services.ps1` is the one way to build it, used by the developer, `installer\build.ps1`, `ci.yml` and
`release.yml`:

1. `dotnet restore --locked-mode`, then build with the version of `Cargo.toml`.
2. Copy the files of the list `services\mip\files.txt` to `services\mip\dist\` (ignored by git), with the licence texts.
3. Start it there, say `hello` without a server, compare the version. A file missing from the list fails here, not at a customer.

### Installer

- `Package.wxs`: a folder `services\mip` under `INSTALLFOLDER` with these files, in the one feature there is. No question, no
  option, no second entry in the list of programs. MSI: about 3 MB larger.
- **Upgrade**: the service stops, the helper ends with it, the files are replaced together with `openxclient.exe`. No restart of
  Windows, because nothing holds a file.
- **Repair** brings back a missing or changed file. **Removal** takes the folder away.
- **Update by hand of the old kind** (only `openxclient.exe` copied): the versions differ, see above.
- The notice of a new release (`settings/updates`) covers it without a change.

### CI and release

| Where | What is added |
| --- | --- |
| `ci.yml` | a job for `services/`: build script, its tests; the MSI job also when `services/` changes |
| `release.yml`, installer | the build script before WiX; after the installation: the files are there, the installed helper answers `hello` with the version of `Cargo.toml`; after the second installation in another folder again; after the removal: the folder is gone and no process is left |
| `dependencies.yml` | `dotnet list package --vulnerable --include-transitive` |
| `dependabot.yml` | `nuget` for `services/mip`, weekly, 7 days old, no major versions |
| `tools\check-agents.ps1` | exact versions, lock file, nuget.org as the only source, no `dist` in git |

A dry run of `release.yml` before the first release that carries it.

### Raising the MIP SDK

- On purpose, in a pull request of its own: with a new XProtect release that is supported, or for a security fix. Milestone's
  version (26.2.1) says nothing about ours.
- Then: the lock file, `files.txt` (the libraries may change), the licence texts, the test against the test system, and the label of
  the facts in `docs/agents/milestone-api.md`.
- Milestone's package asks for versions that contradict each other; one of them is pinned by us (`Microsoft.Bcl.AsyncInterfaces`) [M].

### Licence

Milestone's terms allow passing on "only the parts of the Product that are utilized by your application" with the licences of
third parties. The libraries are not open source: our code stays MIT, the MSI then contains files that are not. That needs the
owner's yes (0.4), an entry in `THIRD-PARTY-NOTICES.md`, the licence texts in the installed folder and a sentence on the Download page.

### What the first release needs besides

`CHANGELOG.md` one line ("**Who is connected**: …"), `features.json`, the documentation page of the Overview with the limits, a
new screenshot of the Overview, the guide (2.1, 2.2, 2.6, 5.4, 6, 9, 10). It is a new function: a minor version, 1.1.0.

## First function: who is connected

**On the Overview, a card "Smart and Management Client users" directly above the card of the mobile users** (owner, 2026-12-21).

- Built as `mobileUsersCard` in `status.js` is, from the same pieces; administrators only, as that one.
- **Shows only people** (owner, after seeing it): Smart Client and Management Client; no services, no integrations. A row: name, kind of client in words (Smart Client,
  Management Client, Service, Integration), computer. The same name, kind and computer is one row with a number.
- Our own entry is hidden by its `endpoint`. "Unknown OAuth user" is shown as "Integration": Milestone gives no name.
- `GET /api/status/online` (`admin_only`: who works when is personal, as `status/mobile`). The answer carries the state too, so the
  card says "starting" or why there is no list, and never takes the rest of the Overview with it.
- Starts the helper when an administrator first opens the Overview. While it is looked at, the service asks
  every minute, one question for all who look, and at once after `online.changed` (at most once in 2 s); the page reads it with
  the Overview. Nobody looks for 90 s: nothing is asked any more, the helper stays.
- Somebody who left may stay in the list for minutes [M]: said once, in the documentation and as the hint of the card's heading.
- Only the site of the connection: child sites of a federated system are not in it.

## Tests

- `subservice.rs` against a small stand-in program: answer, late answer, no answer, crash, broken line, too long line, other
  protocol, stop, orphan. No Milestone needed.
- `mip.rs`: answers of the list as recorded, with invented names.
- By hand: the installed service, an upgrade while it runs, a removal.

## Steps

0. **Two questions that can end the plan**, with the throwaway program: does a plain Smart Client appear in the list, and does
   the library run under the service's virtual account. When Smart Clients do not appear, this function is not worth it.
1. `subservice.rs` with its tests; nothing to see yet.
2. `openxclient-mip.exe` with `hello`, `token`, `online.list`, `online.changed`, `log`; `mip.rs`.
3. Shipping: build script, installer, CI, licence texts, dry run of the release.
4. The card on the Overview; guide, features, documentation of the website, changelog.
5. Installed by hand over 1.0.0 on the test computer; then release 1.1.0, when the owner says so.

## Decided

The MSI may contain Milestone's libraries, which are not open source (owner, 2026-12-21).
