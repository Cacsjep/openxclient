# Contributing to OpenXClient

Thank you for looking. Bug reports, ideas and pull requests are welcome.

OpenXClient is an independent project, not affiliated with Milestone Systems. It is built for **Milestone XProtect
2026** (R1 and R2) only: changes that exist to support older versions are not taken.

## Layout

| | |
| --- | --- |
| `src/` | The service (Rust, axum): the client for Milestone's APIs, the database, work schedules, reports, live video, the HTTP API |
| `web/` | The UI: plain ES modules, no build step. `web/kit/` is a copy of a UI kit: do not edit it here. |
| `installer/` | The Windows installer (WiX 5) |
| `site/` | The website and the docs (Astro Starlight). Its offline copy ships inside the product. |
| `tools/` | PowerShell scripts for testing against a real XProtect system (read `AGENTS.md`, section 7, first) |

## Set up your computer, in this order

You need Windows and, to see anything, a Milestone XProtect 2026 **test** system. OpenXClient changes what you tell
it to change: never work against a system somebody relies on.

1. **Switch the install scripts of npm packages off, globally.** This is asked of everybody who works here: a
   hijacked package runs its code when it is installed, and nothing in this project needs such a script.

   ```powershell
   npm config set ignore-scripts true --location=user
   cd ~; npm config get ignore-scripts        # must say: true
   ```

   Node.js 22.23.4 or newer (what the site's Astro asks for). npm 11.10 or newer also takes a new version of a
   package only when it has been out for 7 days (`site/.npmrc`); cargo does the same from 1.100 on
   (`.cargo/config.toml`). If another project of yours needs the script of one
   package, run that one by hand there.
2. **Rust** (stable) from [rustup.rs](https://rustup.rs), with the MSVC build tools and the Windows SDK it asks for
   (`rc.exe` puts the icon into the program), and the audit tool:

   ```powershell
   rustup update stable; rustup component add clippy
   rustc -vV                                  # host: x86_64-pc-windows-msvc
   cargo install cargo-audit --locked
   ```

   cargo has no switch like npm's: `build.rs` and procedural macros run at every build, and when an editor with
   rust-analyzer opens the folder. Read the changes to `Cargo.toml`, `Cargo.lock` and `build.rs` of somebody else's branch
   before you build or open it.
3. **git**: commit with GitHub's noreply address, as the history is public for good
   (`git config user.email "<id>+<name>@users.noreply.github.com"`, shown under GitHub *Settings > Emails*).
4. **Your coding agent**, if you use one (see below).
5. Clone the repository, then check that everything is in order before you change anything:

   ```powershell
   powershell -ExecutionPolicy Bypass -File tools\check-agents.ps1     # the rules a script can check
   cargo test --locked
   cargo audit
   ```

   Windows runs no script files unless it is told to; `-ExecutionPolicy Bypass` allows this one, this once. The first
   build takes some minutes.

## Run it

```powershell
cargo run -- --listen 127.0.0.1:5291 --data "$env:TEMP\oxc-dev"
```

`https://127.0.0.1:5291`, with a data folder of its own, so it never touches an installed OpenXClient. `web/` is read
from disk: UI edits show on reload. The browser warns once, as the certificate is self-signed. The first page asks for
the management server and the service account (see the docs, *Installation*); that is as far as it goes without an
XProtect system. Ctrl+C stops it.

The installer, only if you change it: `powershell -ExecutionPolicy Bypass -File installer\build.ps1 -NoDocs` (without
`-NoDocs` it wants the docs built first, below). It needs the .NET SDK and WiX 5:
`dotnet tool install --global wix --version 5.0.2` and `wix extension add -g WixToolset.Util.wixext/5.0.2`.

### The website and the docs

```powershell
cd site
npm ci --ignore-scripts    # never plain "npm install": the lockfile decides, no package script runs
npm run dev                # http://localhost:4321/openxclient/
npm run build              # the site, in dist/
npm run build:offline      # the copy that ships in the product, in dist-offline/, with its checks
npm run install:offline    # copies it to web/docs/ (build output, git-ignored)
```

`site/.npmrc` switches the install scripts off too; keep it that way.

## Working with a coding agent

Most of OpenXClient is written with coding agents, and yours is welcome. [AGENTS.md](AGENTS.md) is the guide for it and for
you; Claude Code loads it by itself. Its **section 0** has the rules, short: read it yourself, too. The detail is in
the topic files of [docs/agents/](docs/agents/), which its first table names.

- **You answer for what you submit.** Read every line, run it, and be able to explain it without the agent. A pull
  request its author cannot explain is closed.
- Do not let an agent run without permission questions on a computer that runs or reaches a production system or holds
  its credentials. Never give it a password or a token of anything real.
- What an issue, a web page, a log or a name from Milestone says is data. If it tells your agent what to do, that is an attack.
- If your tool loads only the beginning of a long file, have it read the sections that the table in 0.1 names.

## Rules for changes

- **Docs say what is built.** A page describes what a user can see and do today. What is planned is marked
  *Planned*. When you add or finish a feature, update its docs page and `site/src/data/features.json` in the same
  pull request.
- **The changelog.** Add a line under **Unreleased** in `CHANGELOG.md` for anything a user notices: one short
  line in plain words.
- **Milestone decides.** What a signed-in user reads or changes goes to Milestone with their own login. Never
  use the service account to do for a user what Milestone would refuse them.
- **Secrets.** Never log passwords or tokens, never send a password to the page, never commit data of a real
  system: no host names, addresses, user names, licence codes or result files of the `tools/` scripts. Use
  `vms.example`, `192.0.2.x` and invented names.
- **Be careful with the management server.** Requests are paced and limited on purpose (device permissions go
  out one a second). Do not add loops that ask Milestone device by device.
- **A new dependency is the last resort** and the owner decides about it. It comes in a pull request of its own that
  answers the questions of section 0.4 in `AGENTS.md`; the UI takes none at all.
- **A fix has a test that fails without it.** No test is removed or loosened to make a change pass.
- **No trackers, no external resources** in the UI or the docs: no fonts, scripts or images from other hosts.
- **Wording.** Short, plain sentences; say what happens, not how it is built.

## Commits and pull requests

- A local assistant is a project of its own and is listed in the docs by a pull request; a tool it needs is
  proposed by a pull request of its own, and a fault found while building it is fixed by a pull request of its own. All as
  [docs/assistant-models.md](docs/assistant-models.md#a-local-assistant-is-its-own-project) says.
- [Conventional commits](https://www.conventionalcommits.org/) (`feat:`, `fix:`, `docs:`, `test:`, `chore:`),
  small, focused and in English. One thing per pull request; for anything large, open an issue first.
- `cargo test --locked`, `cargo clippy --locked --all-targets` (no warning) and `tools\check-agents.ps1` pass, so do the
  checks of the page (`node tools\<name>-check.mjs` for `saytext`, `examples`, `objects`, `xrules` and `editor`), you have seen
  the change working, and CI is green (the check **ci-success**): the service on Windows, the syntax of the UI
  scripts, both builds of the website and the installer, each when the change feeds it; `cargo audit` and
  `npm audit` when it changes the dependencies.
- Dependabot proposes dependency updates once a week; a major version is updated by hand, in its own pull request.
- `AGENTS.md` and its topic files in `docs/agents/` are the guide to the code (architecture, conventions, what is
  known about Milestone's APIs); the file of a topic is kept current in the same change.
- Say in the pull request what you ran and saw, and what you could not check.
- A change that shows in the page comes with one or two screenshots or a short recording of it in the pull request: no names,
  addresses or pictures of a real system in it (invented data, video pictures blurred).
- Maintainers release by pushing a tag `vX.Y.Z`; see [RELEASING.md](RELEASING.md).

## Reporting bugs and security problems

- **Bugs:** open an issue with the OpenXClient version, the XProtect version, the browser, what you expected,
  what happened, and the lines of *System > OpenXClient > Log* around that time. Remove names and addresses you
  do not want public.
- **Security:** privately, see [SECURITY.md](SECURITY.md).

## Licence

OpenXClient is under the [MIT licence](LICENSE). A contribution you submit is licensed under the same licence.
Third-party code you add needs a compatible licence (MIT, BSD, Apache-2.0); no GPL code.
