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

## Build and run

You need Windows, [Rust](https://rustup.rs) (stable) and a Milestone XProtect 2026 system to talk to.

```powershell
cargo run          # https://127.0.0.1:5290, reads web/ from disk: UI edits show on reload
cargo test
```

The first start asks for the management server and the service account (see the docs, *Installation*). Use a
test system: OpenXClient changes what you tell it to change.

The installer: `installer\build.ps1` (needs WiX 5: `dotnet tool install --global wix --version 5.0.2` and
`wix extension add -g WixToolset.Util.wixext/5.0.2`).

### The website and the docs

```powershell
cd site
npm ci --ignore-scripts    # never plain "npm install": the lockfile decides, no package script runs
npm run dev                # http://localhost:4321/openxclient/
npm run build              # the site, in dist/
npm run build:offline      # the copy that ships in the product, in dist-offline/, with its checks
npm run install:offline    # copies it to web/docs/ (build output, git-ignored)
```

Node.js 22.23.4 or newer (what the site's Astro asks for). `site/.npmrc` switches the install scripts of packages off; keep it that way. A new
dependency needs a good reason, an exact version and the updated `package-lock.json` in the same commit.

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
  `vms.example.local`, `192.0.2.x` and invented names.
- **Be careful with the management server.** Requests are paced and limited on purpose (device permissions go
  out one a second). Do not add loops that ask Milestone device by device.
- **No trackers, no external resources** in the UI or the docs: no fonts, scripts or images from other hosts.
- **Wording.** Short, plain sentences; say what happens, not how it is built.

## Commits and pull requests

- [Conventional commits](https://www.conventionalcommits.org/) (`feat:`, `fix:`, `docs:`, `test:`, `chore:`),
  small, focused and in English.
- `cargo test` passes, and CI is green (the check **ci-success**): the service on Windows, the syntax of the UI
  scripts, both builds of the website and the installer, each when the change feeds it; `cargo audit` and
  `npm audit` when it changes the dependencies.
- Dependabot proposes dependency updates once a week; a major version is updated by hand, in its own pull request.
- `AGENTS.md` is the guide to the code (architecture, conventions, what is known about Milestone's APIs) and
  is kept current in the same change; `tools\check-agents.ps1` checks that it names every module.
- Maintainers release by pushing a tag `vX.Y.Z`; see [RELEASING.md](RELEASING.md).

## Reporting bugs and security problems

- **Bugs:** open an issue with the OpenXClient version, the XProtect version, the browser, what you expected,
  what happened, and the lines of *System > OpenXClient > Log* around that time. Remove names and addresses you
  do not want public.
- **Security:** privately, see [SECURITY.md](SECURITY.md).

## Licence

OpenXClient is under the [MIT licence](LICENSE). A contribution you submit is licensed under the same licence.
Third-party code you add needs a compatible licence (MIT, BSD, Apache-2.0); no GPL code.
