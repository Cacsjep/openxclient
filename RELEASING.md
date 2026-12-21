# Releasing OpenXClient

A release is a git tag. Pushing the tag `vX.Y.Z` makes GitHub Actions test, build the installer and publish the
GitHub release. The website's download button then offers the new installer by itself.

## Versions

- [Semantic Versioning](https://semver.org/): `MAJOR.MINOR.PATCH`. While the major version is 0, a minor release
  may change behaviour; say so in the changelog.
- The version lives in **one place**: `version` in `Cargo.toml`. The program shows it, the installer carries it,
  and the tag must be the same with a `v` in front (`0.2.0` in `Cargo.toml`, tag `v0.2.0`). The release workflow
  refuses a tag that differs.
- A **pre-release** has a part after a hyphen: `v0.2.0-rc.1` (and `0.2.0-rc.1` in `Cargo.toml`). It is published
  as a pre-release and never becomes "latest", so the website keeps offering the last real release. Its MSI has
  the version `0.2.0` (an MSI version is numbers only). A later `0.2.0`, or the next `-rc`, installs over it:
  the installer takes an installed product of the **same** version as one to replace
  (`AllowSameVersionUpgrades` in `installer/Package.wxs`), as long as it is another build (another product
  code). The very same MSI run once more is a repair and changes no setting.

- The **sub services** (`services/`) have no version of their own: the build gives them that of `Cargo.toml`. A change in one of them
  alone is a release of OpenXClient like any other.
- **Milestone's MIP SDK** in `services/mip/openxclient-mip.csproj` is raised on purpose, in a pull request of its own: the version there and in
  `THIRD-PARTY-NOTICES.md`, `tools/build-services.ps1 -Restore` for the lock file, `files.txt` when the build names a missing file, then
  the card **Smart and Management Client users** against a test system.

## The changelog

`CHANGELOG.md` in the format of [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Every change a user
notices gets one short line under `## [Unreleased]` in the pull request that makes it.

For a release, rename that section to `## [X.Y.Z] - YYYY-MM-DD` and put a new empty `## [Unreleased]` above it.
The release workflow copies the section into the GitHub release, and the website builds its Changelog page from
the same file. The workflow refuses a tag without its section.

## Dry run

The installer is built, installed and removed on a GitHub runner without a release: *Actions > release > Run
workflow* on `main`, or `gh workflow run release.yml --ref main`. It runs the jobs **tests**, **docs** and
**installer** below; the job **release** is skipped, the website is not built anew, and the MSI is kept as the
artifact `installer-win-x64` for 7 days. Do it before the first tag and after every change of `installer/`.

## Steps

1. `main` is green (workflow **ci**) and has everything the release should have.
2. In one commit:
   - `Cargo.toml`: the new `version`; run `cargo check` so `Cargo.lock` follows;
   - `CHANGELOG.md`: the section of the version with today's date (the section becomes the text of the GitHub release);
   - `site/src/data/features.json`: `basedOn` and `updated`, and every item that changed;
   - `site/src/assets/screens/*.png`: taken again from a running instance of this build, made anonymous as section 9 (`docs/agents/decisions.md`) says, and `site/src/data/screens.json` with them.
3. Commit (`chore: release X.Y.Z`), push to `main`, **wait until ci has passed for that commit**.
4. Tag that commit and push the tag. The workflow refuses a tag whose commit is not on `main`, and one for which
   **ci** has not passed on `main` (still running: wait, then run the workflow again; **ci** runs for the last
   commit of a push, so tag that one):

   ```powershell
   git tag vX.Y.Z
   git push origin vX.Y.Z
   ```

5. Watch the workflow **release**. When it is done:
   - the release `vX.Y.Z` exists with `OpenXClient-X.Y.Z-win-x64.msi` and `SHA256SUMS.txt`;
   - the workflow **pages** runs by itself afterwards, and the Download page and the start page name the new
     version.
6. Install the MSI from the release on a test computer over the previous version and sign in once (the workflow
   installed it over the previous release on a runner, without a Milestone system: the stored connection, the sign-in
   and a sub service that runs are seen only here).

## What the workflows do

| Workflow | When | What |
| --- | --- | --- |
| `ci.yml` | pull requests, pushes to `main` | for every change `tools/check-agents.ps1` (the rules a machine can check); then only the parts a change feeds: `cargo check`, `cargo clippy` and `cargo test` on Windows; `node --check` of every script in `web/`; both builds of the website; the MSI without the docs when `installer/` or the build changes. `ci-success` says whether all that had to run passed |
| `dependencies.yml` | every day, and pull requests and pushes that change `Cargo.*` or `site/package*.json` | `cargo audit` of `Cargo.lock`, `npm audit` of `site/` |
| `pages.yml` | pushes to `main` that change `site/` or `CHANGELOG.md`, after every successful release, and by hand | builds `site/` and deploys it to GitHub Pages (`https://cacsjep.github.io/openxclient/`) |
| `release.yml` | tags `v*.*.*`, and by hand as a dry run | the four jobs below; by hand without the last |

`release.yml`:

1. **tests**: for a tag, its commit is on `main` and `ci.yml` has a successful run for exactly that commit there (a dry run by hand
   is not asked: it is told apart by `github.event_name`, `push` for a tag, and publishes nothing); the tag is the version of
   `Cargo.toml`, the changelog has its section, `cargo test`.
2. **docs**: `npm ci --ignore-scripts` and `npm run build:offline` in `site/`: the offline copy of the docs,
   checked (nothing from another host, no inline script, no broken link).
3. **installer**: puts the offline docs into `web/docs/`, builds the sub services (`tools/build-services.ps1`, with the version of `Cargo.toml`) and the release program (which carries `web/`
   inside), builds the MSI with WiX 5 from `installer/Package.wxs`; **installs the installer of the latest release** (downloaded and
   checked against its `SHA256SUMS.txt`; with another port and the Public profile) **and the new one over it**: one product of the new
   version, the page and the docs answer on the port of before, one firewall rule for the program with the Public profile, the data
   folder with its file and the same database, the sub service there; removed again, data folder too (without an earlier release
   this part says so and is passed over); then installs the new MSI on the runner by itself, asks the page and
   `/docs/index.html` once and the installed sub service for its version and looks at the firewall rule; builds the MSI a second time (same version, another
   product code) and installs it over the first with another port, folder and the Public profile and without the
   desktop entry: one product, the new port, one rule (for the program, on any port); a third one without any property keeps all of that; the
   installed one run again with another port is a repair and changes nothing; an upgrade that is made to fail leaves the version before with its own rule, running by itself (nothing restarts it); `PORT=http` is refused; then removes it and checks that service, product
   and firewall rule are gone. The first installation finds a planted data folder (owned by the users, with a
   junction in it), one more at the end a junction in its place: both must be set aside, what the junctions lead
   to must keep owner and rights, and the upgrades must keep the data folder the installer made.
4. **release**: `SHA256SUMS.txt`, then the GitHub release with the section of `CHANGELOG.md` as its text. **A published installer is
   never replaced**: run again for a tag whose release has an MSI, the job fails and uploads nothing (a new build needs a new
   version). A release without an MSI (a run that ended half-way) is completed: what it holds is deleted first, nothing is uploaded over a file.

Every action is pinned to a commit, every job has only the permissions it needs (only the job **release** may
write, and only releases), and npm never runs the install scripts of packages. Dependabot (`.github/dependabot.yml`)
proposes the updates of crates, website packages and actions once a week as one pull request per kind.

## The documentation inside the product

The service serves whatever lies in `web/docs/` under `/docs/index.html` (`/docs` leads there), and the page
shows **Documentation** in its menu only when that file is there (`docs` in `/api/session`). `web/docs/` is
build output of `site/` and ignored by git. The order of a build with the documentation:

1. `cd site; npm ci --ignore-scripts; npm run build:offline` makes `site/dist-offline/` and checks it (nothing
   from another host, no inline script, no broken link).
2. `npm run install:offline` copies it to `web/docs/`.
3. `cargo build --release` embeds the whole `web/` folder, the documentation with it.
4. `wix build` (or `installer\build.ps1`, which does 3 and 4) makes the MSI; with the documentation in place
   it also adds the Start menu entry "OpenXClient documentation".

A build without step 1 and 2 works (`installer\build.ps1 -NoDocs`): no button, no Start menu entry, `/docs`
answers 404. `release.yml` always builds with the documentation. Do not loosen the content security policy
for the documentation: search is left out of the offline copy because it would need `'wasm-unsafe-eval'`.

## The settings of the repository

The repository is public. What these files rely on, in its settings on GitHub; look at them before a release:

- **Pages**: source **GitHub Actions** (*Settings > Pages*).
- **Private vulnerability reporting** on (*Settings > Advanced Security*): `SECURITY.md` sends people there, and
  without it the button **Report a vulnerability** does not exist.
- **Dependabot** alerts and security updates on, **secret scanning** with push protection on.
- **Code scanning** with CodeQL's default set-up on (JavaScript, Rust, Actions).
- **`main`** protected: the check **ci-success** required, and the review of the code owner
  (`.github/CODEOWNERS`); no force push.
- **The tags `v*`** protected by a ruleset (*Settings > Rules*): pushing one publishes a release.
- **Actions**: workflow permissions read-only; runs of pull requests from **every** outside contributor wait for an
  approval; only actions pinned to a commit may run.

Build provenance attestations of the MSI (`actions/attest-build-provenance`) can be added to the job **release**, as
in the owner's other project.

## If something goes wrong

- **A job failed for a reason outside the code** (a runner, the network): run the failed jobs again from the
  workflow's page. Once the release has its installer, the job **release** refuses to run again for that tag.
- **The code was wrong:** fix it on `main` and release the next patch version. Do not move a tag that people
  may have downloaded from.
- **The tag was wrong and nothing was published yet:** delete the tag (`git push origin :refs/tags/vX.Y.Z`,
  `git tag -d vX.Y.Z`), fix, tag again.
- **A release must go:** set it to pre-release or delete it on GitHub; the website falls back to the release
  that is then the latest at its next build (run **pages** by hand, or push a change of `site/`).

## Not signed yet

The installer and the program are not code-signed, so Windows SmartScreen warns on first download. Until a
certificate is in place, `SHA256SUMS.txt` is how a download is checked. When signing comes, it belongs into the
job **installer**, after `cargo build` (the program) and after `wix build` (the MSI), with the key held in a
protected environment of the repository and never in the repository itself.

## A release by hand

Possible, for testing only: on a Windows computer with Rust, Node.js 22.23.4 or newer and WiX 5,

```powershell
cd site; npm ci --ignore-scripts; npm run build:offline; npm run install:offline; cd ..
installer\build.ps1
```

gives `installer\out\OpenXClient-<version>-win-x64.msi`. Public releases come from the workflow only.
`installer\build.ps1 -Version 0.1.1` builds the same program as an installer of another version, for trying an
upgrade over an installed one.

### Install test, by hand, after a change of the installer

On a test computer, in an elevated PowerShell (0.1.0 was installed by the release workflow on a
clean Windows runner; a build of the day before ran beside a real Milestone system, without this whole list):

- `msiexec /i OpenXClient-<version>-win-x64.msi PORT=5391 /l*v install.log`; the service `OpenXClient` runs as
  `NT SERVICE\OpenXClient` (`sc.exe qc OpenXClient`) and listens on the port.
- `icacls %ProgramData%\OpenXClient` names SYSTEM, the Administrators and the service only; so does
  `tls\key.pem`. The folder belongs to the Administrators or SYSTEM (`(Get-Acl C:\ProgramData\OpenXClient).Owner`), also when
  an ordinary user had made it before the installation: that one stands beside it as `OpenXClient.set-aside-…`.
  After an upgrade and a repair of an installation there is none. The firewall rule "OpenXClient" has the profiles Domain and Private
  and names the program, not a port (`netsh advfirewall firewall show rule name=OpenXClient verbose`).
- The Start menu folder "OpenXClient" has "OpenXClient" and "OpenXClient documentation", the desktop has
  "OpenXClient"; all three show the icon of the product and open the page (the documentation) on the port.
  So do `openxclient.exe` in Explorer and Task Manager, and "OpenXClient" under *Settings > Apps*. Installed
  with `DESKTOPSHORTCUT=0` there is nothing on the desktop, also after the next upgrade; `DESKTOPSHORTCUT=1`
  on the command line of an upgrade brings it back.
- The log (`openxclient.log`) has the start lines and no warning that others may read the data folder.
- First setup at `https://localhost:<port>` on that computer; the connection survives a restart of the service
  (the log says `settings milestone=... account=...`, not "(not set up)").
- Sign in, the tree loads, one live picture, the Log page, a server report, a report into the report folder.
- `Stop-Service OpenXClient`: the log ends with `stopped clean=true`.
- The installer of a higher version (or of the same version, built anew) over it keeps port, data, rights
  and the stored connection; `FIREWALLPUBLIC=1` adds the Public profile and the next upgrade keeps it;
  `PORT=...` on the command line of an upgrade moves the page to that port, and the upgrade after it keeps that. **The same MSI run again is a repair**: it changes
  neither port nor profiles, also with `PORT=...` on its command line. The profiles of the installed version are changed by
  uninstalling and installing again; the data folder stays.
- Change the port under *System > OpenXClient > Connection*: the page moves there, also from another computer, the
  three entries open the new port, signed in as an ordinary Windows user too, and an upgrade without `PORT=` keeps it.
  An upgrade from 0.6.0 leaves one firewall rule, the new one, and no `.url` entries.
- An installation with a port another program listens on fails with the message that the service could not be started and
  leaves nothing installed; the log has the ERROR line "the service cannot start". With the service installed and its port
  taken by another program before a start: *Services* shows it stopped after about a minute, and the System event log three
  starts.
- `PORT=0`, `PORT=70000` and `PORT=http` are refused with a sentence; so is a Windows before 10 / Server 2016.
- An upgrade while the service is busy: the service stops within 25 s of being asked (10 s for live, archive
  and PTZ connections, the rest for requests that are changing something at Milestone; it reports progress
  to the service manager every second), inside the 30 s Windows Installer waits. What does not end in that
  time is cut: the log names the requests ("Stopping although …"), and what came of them is looked up in
  Management Client. **An export that is running is ended by the stop**: its unfinished file is removed at
  the next start and it is not in the list any more; it has to be started again after the upgrade. Exports
  that were finished stay (for their 24 hours). Check once that `msiexec` does not end with 1921
  ("service could not be stopped") while a recording is played in a browser.
- **The same with a sub service running** (the workflow has no Milestone, so it never runs there): the Overview shows names in "Smart and
  Management Client users", and Task Manager has `openxclient-mip.exe` in session 0. Then, each with that program running anew: an upgrade by
  double-click (no message about files in use), one with `/qn /norestart /l*v upgrade.log` (ends with 0, not 3010), a repair, and the
  uninstall. After each `openxclient-mip.exe` of before is gone; after an upgrade the card shows names again, after the uninstall the
  program folder is gone.
- Uninstall: service, firewall rule (`netsh advfirewall firewall show rule name=OpenXClient` finds none),
  program folder, Start menu entries and the entry on the desktop are gone; the data folder stays.
- `openxclient.exe --reset-connection` run by hand, elevated, with the service stopped: it says what it removed and
  what to do next and ends by itself (exit code 0, nothing served); the service then starts and its page asks for the first setup.
  The same with the service running: its page asks for the first setup at once, and it goes on with the account it had until it is restarted.
- With a folder `%ProgramData%\MilestoneCommander` of a pre-release build on the computer: the first start
  says in the log whether its data was taken over, and why not (section 2.4, `docs/agents/architecture.md`).
