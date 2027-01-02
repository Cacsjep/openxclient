<!-- Part of the guide: see AGENTS.md (the register) for the rules and where each section is. -->

## Working here: the detail of the rules of `AGENTS.md`

Each part belongs to the section of `AGENTS.md` whose number it begins with, and binds as that section does.

### 0.4.1 Adding, changing and auditing a dependency

- **A new dependency is the last resort**: first the standard library, then a crate in `Cargo.lock`, then a few lines of our own (not for cryptography, TLS or parsers of hostile input). `web\` takes none but MapLibre GL JS (`web\vendor\maplibre\`) and ONNX Runtime Web (`web\vendor\onnxruntime\`), the owner's two exceptions (`docs\agents\decisions.md`, notices in `THIRD-PARTY-NOTICES.md`). It comes in a pull request of its own: what for, why not without it, licence, maintainer, what it brings (`cargo tree -p <crate>`), whether it has a `build.rs` or is a procedural macro (then you have read it). The owner decides.
- **Check the package is real and the right one** (suggested names may not exist, or be a registered mistake): follow the link from the project's repository to the registry, not a search; age, downloads, owner (`cargo info`, `npm view`).
- Licences of what ships: MIT, BSD, ISC, Apache-2.0, Zlib, Unicode; MPL-2.0 for the crate `async-opcua` alone (the owner's exception, used unchanged); anything else: ask; no GPL. Copied code needs a compatible licence and its notice.
- **A version is taken when it has been out for 7 days**: `.cargo\config.toml` (cargo 1.100 or newer), `min-release-age` in `site\.npmrc` (npm 11.10 or newer), `cooldown` of Dependabot. An urgent security fix goes past it on purpose, for one command, and the pull request says so.
- Lock files are committed with the change and never edited by hand. Only crates.io and registry.npmjs.org: no git, path or URL dependency. npm versions are exact. The packages of `services\` (NuGet) are the owner's exception for Milestone's .NET library: exact versions, `packages.lock.json`, nuget.org only (`nuget.config`), only the files of `files.txt` shipped. GitHub actions are pinned to a commit with the version as a comment. (All checked.)
- A change of either lock file: `cargo audit` in the root, `npm audit` and `npm audit signatures` in `site\`. An advisory is fixed by an update, or the pull request says why it does not reach us; never switched off.

### 0.7.1 Security: what a change has to answer

| You add | Before it is done |
| --- | --- |
| a route | Behind the guard (its test finds it by itself). Own data: in `admin_only` (5.4). Milestone's things: the user's own login, or filtered with `Me::sees` (5.2). Input checked against an allow-list, lists capped (2.5), costly calls under `not_too_often`. A tool of the assistant, or listed in `NOT_TOOLS` with why (checked by a test); what a model must not see of its answer is in the tool's `hide` (5.10). No secret in answer, log, Activity; a route that takes one is added to the test of 2.7. |
| a socket | `same_origin` before the upgrade, the right asked again while it runs (5.1), a limit per user, an end at sign-out and at the stop of the service (2.6), open and close lines (2.7). |
| a write to Milestone | Section 7 first. Only listed properties; never retried blindly; read back where Milestone is known to say yes and mean no (6); `app.conn.invalidate()`; one Activity entry per outcome, refusals too (4.4). |
| a write of our own data | Read, changed and written under `store.editing()`; `modified` compared where two people edit the same thing (2.9). A new table is listed in `backup::TABLES`, a secret is stored so that a backup finds it (5.15). |
| an outbound call | Address from the settings or from Milestone, never from a request (the owner's one exception: the checks of a device, 5.11); no redirects; certificate checked as the connection says; time limit; a shared client. |
| a page | `stop()`, `onReset`, rights (4.5), a name with `<b>` and quotes in it shown as text, dark and light, keyboard. |
| a file name, XML, CSV, SQL from data | The one escape function of 0.6, with a test that tries to break out. |

### 0.10.1 Reviewing a pull request, written by an agent or not

- Read the diff on GitHub before you check it out, and these **first**, because they run with rights or steer the next agent: `.github\`, `AGENTS.md`, `docs\agents\`, `CLAUDE.md`, `tools\`, `build.rs`, `Cargo.*`, `site\package*.json`, `site\.npmrc`, `site\scripts\`, `installer\`. A change there that the description does not explain is refused.
- No workflow of an outsider's pull request runs before that. No `pull_request_target`; no text of an issue or pull request (`${{ github.event.… }}`) inside a `run:` (it goes through `env:`).
- Ask of AI-written code: does the function it calls exist; is the same thing there already; does the test test anything; was an error swallowed; is it longer than the problem; is the comment true. An agent may review too, but its "looks good" is no approval. The owner merges.

### 1.1 Names

- **Names.** One name in three spellings: `OpenXClient` (what a person reads, the Windows service, the folders, the MSI `OpenXClient-<version>-win-x64.msi`), `openxclient` (crate, program `openxclient.exe`, repository, `openxclient.db`, `openxclient.log`) and the prefix `OXC_` / `oxc` (environment variables `OXC_LISTEN` and `OXC_DATA`, cookie `oxc_session`, `__Host-oxc_session` over HTTPS, browser storage keys `oxc.*`). Service account `NT SERVICE\OpenXClient`, data folder `%ProgramData%\OpenXClient`, registry key `HKLM\SOFTWARE\OpenXClient`, firewall rule "OpenXClient".
- **The earlier name** ("Milestone Commander", never released) remains on purpose in exactly these places: `src\migrate.rs` (taking over `%ProgramData%\MilestoneCommander` with `commander.db`, section 2.4; `commander*.log` files are pruned with the own ones), the SID of the earlier service account in `win.rs` (`EARLIER_SERVICE`), `MC_LISTEN` / `MC_DATA` (still read, with a WARN line), `mc_session` in `log::scrub`, `commander.theme` and `mc.user` in `web\theme.js` (carried over once), and the sentences about it in `CHANGELOG.md` and the installer's comment. The installer has an upgrade code of its own and **never changes it again**: it does not upgrade an installed "Milestone Commander".

### 3.3 Less common commands

```powershell
# sub services (.NET SDK; 2.10): into services\<name>\dist, where a debug build finds them; -Audit asks for known holes
powershell -ExecutionPolicy Bypass -File tools\build-services.ps1

# site (documentation); scripts of dependencies never run
cd site; npm ci --ignore-scripts; npm audit --audit-level=high; npm run build; npm run build:offline; cd ..

# installer
dotnet tool install --global wix --version 5.0.2
wix extension add -g WixToolset.Util.wixext/5.0.2
installer\build.ps1                         # installer\out\OpenXClient-<version>-win-x64.msi, unsigned
installer\build.ps1 -NoDocs                 # the same without the documentation in web\docs (a test build)
installer\build.ps1 -NoDocs -Version 0.1.1  # the same program as another version, to try an upgrade
```

### 3.4 The dev instance and the arguments

**The dev instance.** A debug build reads `web\` from disk (reload the page after an edit of `web\`). Run it with **its own port and its own data folder**: `cargo run -- --listen 127.0.0.1:5291 --data <own folder>`. Plain `cargo run` serves `https://127.0.0.1:5290` from `%ProgramData%\OpenXClient`, the folder of an installed service (section 2.4): use it only on a computer without one. An empty data folder shows the first-setup card; first setup works only from the computer of the service (5.1). **Never reset the data of a working instance for a test**: use another folder. **A stored connection belongs to the Windows account that stored it**: an instance run by hand and the installed service cannot read each other's sealed password, so a copied `openxclient.db` starts into first setup with one ERROR line.

| Argument | Environment | Default |
| --- | --- | --- |
| `--listen <addr>` | `OXC_LISTEN` | `127.0.0.1:5290` (the installed service uses `0.0.0.0:<port>`); a port set in the page stands in for its port (2.4) |
| `--data <folder>` | `OXC_DATA` | `%ProgramData%\OpenXClient` |
| `--http` | | serve without encryption, for development |
| `--reset-connection` | | forget the stored service account, say what to do next and end (with `--service`: then start): first setup is asked at the next start |
| `--reset-port` | | forget the port set in the page, say what to do next and end (with `--service`: then start): the next start is on the port of `--listen` |
| `--open [docs]` | | open the page (the documentation) of the installed service in the browser and end; what the shortcuts start |
| `--service` | | run under the Windows service manager (set by the installer) |

`MC_LISTEN` and `MC_DATA` (the names before the rename) are still read when the new ones are not set, with one WARN line each.

### 7.1 Tools and what they touch

13. Tools: `tools\probe.ps1`, `tools\probe-camera.ps1` and `tools\probe-mobile.ps1` (Connect, LogIn, one GetServerStatus, Disconnect of the mobile server) only read. `tools\probe-smartmap.ps1` (where Smart Map keeps its background, locations and overlays; a value named like a secret is written as its length) only reads; its report names cameras and places and is never committed. `tools\probe-mask.ps1` only reads (a token, the
    SOAP `Login`, GETs and two ImageServer `connect` / `live`, with the capability `privacymask` only when asked, 6.12) and saves the
    pictures and their headers in a folder under `%TEMP%`, never in the tree. `tools\userrolesadd.ps1` writes.
    `tools\shifttest.ps1` writes through the product. `tools\loadramp.ps1`: see rule 5, and so is
    `tools\mprod.ps1` (the same failure in as few lines as possible, for Milestone). `tools\modbus_sim.py` is a Modbus TCP test device on loopback and touches no Milestone. `tools\demo\demo.py` is the demo server: Modbus TCP, OPC UA, MQTT and SNMP (with traps) of one invented plant, on loopback; with a sign-in it writes to OpenXClient through its routes (connectors, data points and their storage, a map and a dashboard "Demo plant"; only what is missing, known by its name; it deletes nothing) and never to Milestone. It needs Python 3.10 and the package `asyncua` (LGPL, installed by whoever runs it, never shipped). `tools\onvif_sim.py` is an ONVIF test device with metadata streams on loopback (6.7) and touches no Milestone by itself; adding it as hardware is a write as every other (rule 6).

### 7.2 What a part of a rule did

11. **Never send a rule a part of its structure.** [M] 2026 R2:
    `PATCH rules/<id> {"stopRuleType":"Timer","timerTime":5}` on a rule without a stop action answered
    200 and stored a rule Milestone could not read back: from then on **every** read of `rules` (the
    whole list, REST and the SOAP Configuration API, so most likely the Management Client too) answered
    400 "Value cannot be null. Parameter name: source", and a REST `DELETE` of it failed the same way.
    Only the SOAP Configuration API removed it (`InvokeMethod` on `/RuleFolder`, method `RemoveRule`,
    `RemoveRulePath` = `Rule[<id>]`). A write to a rule always carries a complete start or stop block,
    and is followed by a read of that rule. **A look-ahead is a POST**: `POST <kind>?definitions` with
    everything the template asks makes the item. A rule look-ahead never carries `stopRuleType`, so it
    can never be complete.

End of the guide.
