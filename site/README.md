# OpenXClient website and docs

Landing page and user docs, built with [Astro Starlight](https://starlight.astro.build), at
`https://cacsjep.github.io/openxclient/`. Published to GitHub Pages by `.github/workflows/pages.yml` on every push
to `main` that changes `site/` or `CHANGELOG.md`, after every release, and by hand.
The same docs ship inside the product as an offline copy.

```sh
cd site
npm ci --ignore-scripts   # never plain "npm install": the lockfile decides, no package script runs (.npmrc)
npm run dev               # http://localhost:4321/openxclient/
npm run build             # the site, in dist/
npm run build:offline     # the offline copy, in dist-offline/, built and checked
npm run install:offline   # copies dist-offline/ to ../web/docs/ (build output, git-ignored)
```

Node.js 22.23.4 or newer. Direct dependencies, exact versions: `astro`, `@astrojs/starlight`, `sharp`, `@fontsource-variable/inter`
(the Inter font as files of this site; see `package.json`). `ASTRO_TELEMETRY_DISABLED=1` keeps Astro from sending usage data; the workflows set it.

## Where things are

- Pages: `src/content/docs/` (Markdown or MDX), the sidebar in `astro.config.mjs`. Links between pages are
  relative (`../installation/`), so they work under any base path and in the offline copy.
- The look: `src/community/`, the community look of the MS Community Plugins and oadm.app sites (header with
  three notches, the dotted head of the start page, strips, footer; `community.css` with OpenXClient's yellow as
  primary colour). What it shows (header links, footer columns, the trademark line) is in
  `src/community.config.mjs`. Inter comes from `@fontsource-variable/inter`, served by this site: nothing is
  loaded from another host but the GitHub API (below).
- The start page: `src/content/docs/index.mdx` (title and lead in its `hero`) with `src/community/Landing.astro`
  (screenshots, what you get on top, Contribute). The docs begin with `start/introduction.md`; `/docs/` leads there. Download: `download.mdx` with
  `src/components/Download.astro`. 404: `404.mdx`.
- The brand: `src/components/Mark.astro` (the X of boxes), the wordmark and OpenXClient's own styles in
  `src/styles/openxclient.css`.
- Feature completeness: one data file, `src/data/features.json`. The page is drawn from it; the start page
  takes one number from it (`src/community/completeness.mjs`).
- Screenshots: `src/assets/screens/<name>.png`, named in `src/data/screens.json` with what each must show.
  A missing file is drawn as a placeholder; drop the PNG in and build again. Look at every picture before you
  commit it: no real host names, addresses, user names or faces.
- The changelog page is written from `../CHANGELOG.md` before every build (`scripts/changelog.mjs`), which also
  copies the file to `public/CHANGELOG.md` for the page's download button; both git-ignored.

## Where the site lives (`src/site.mjs`)

| Variable | |
| --- | --- |
| `OXC_REPO_OWNER` | The GitHub user or organisation that owns the repository `openxclient`. The workflows pass it. Without it the owner named in `src/site.mjs` is used. With the value `OWNER` nothing is asked of GitHub. |
| `OXC_SITE`, `OXC_BASE` | Origin and base path, when they are not `https://<owner>.github.io` and `/openxclient`. `pages.yml` takes both from the repository's Pages settings, so a custom domain needs no change here. |
| `OXC_DOCS_OFFLINE=1` | Builds the offline copy (set by `npm run build:offline`). |

## The download button

The Download page, `src/components/Download.astro` with `src/lib/release.ts`: the latest release is read from the GitHub API when the
site is built (with the workflow's read-only token) and again in the visitor's browser, so a new release shows
without a rebuild. It looks for the asset `OpenXClient-<version>-win-x64.msi` and `SHA256SUMS.txt`
(`installerPattern` in `src/site.mjs`; `release.yml` writes these names). Without an answer the button opens the
release page. The start page asks GitHub for the releases and the stars the same way (`src/community/Hero.astro`, kept an
hour in the browser). These are the only requests the site makes to another host.

## The offline copy

`OXC_DOCS_OFFLINE=1` (`src/offline.mjs` holds every difference, nothing changes without the flag):

- the start page, the Download page and the 404 page are not built; `index.html` leads to
  `start/introduction/index.html`;
- no search, no GitHub or Download in the header, no social links, no "Edit page" links, no sitemap;
- after the build every address is made relative and every folder link names its `index.html`;
- every inline script is moved into a file under `_inline/`.

`scripts/build-offline.mjs` builds it and then checks: nothing loaded from another host, no address from the
root, no inline script or event handler, every local link has its file. About 3 MB (pictures and the Inter font).

### How the product serves it

A release build of the service carries the whole `web/` folder inside the program and serves a file by its exact
path, with `Content-Security-Policy: default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:`.
So:

1. `npm run build:offline` and `npm run install:offline` put the copy into `web/docs/` before `cargo build
   --release` (`release.yml` does this; `web/docs/` is in `.gitignore`).
2. The service then answers `https://<service>/docs/index.html`. No change to `src/` is needed: the copy names
   every `index.html`, loads only its own files and has no inline script, which is exactly what that handler and
   that policy allow. The pages are static and public, like the sign-in page; the service asks for a session
   only under `/api/`.
3. The UI links to `docs/index.html` (**Documentation** in the menu of the round button), and the installer adds a Start menu entry for it.

Search is left out offline because Pagefind needs WebAssembly, which that policy refuses. A debug build
(`cargo run`) reads `web/` from disk, so the docs show there after `npm run install:offline`.
