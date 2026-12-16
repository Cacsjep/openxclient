// Where the site lives. One place for the repository owner, so nothing else names it.
//
//   OXC_REPO_OWNER   the GitHub user or organisation that owns the repository "openxclient".
//                    The workflows pass github.repository_owner. Without it the owner below is used.
//                    "OWNER" as value asks nothing of GitHub (for a build without network).
//   OXC_SITE         the origin of the site, when it is not https://<owner>.github.io (a custom domain)
//   OXC_BASE         the path of the site below the origin, when it is not /openxclient (a custom domain: "/")
//   OXC_DOCS_OFFLINE "1" builds the offline copy of the docs instead (src/offline.mjs)

export const offline = process.env.OXC_DOCS_OFFLINE === '1';

export const product = 'OpenXClient';
export const repoName = 'openxclient';
export const owner = process.env.OXC_REPO_OWNER || 'Cacsjep';
/** False when the owner is given as the placeholder OWNER: nothing is asked of GitHub then. */
export const ownerKnown = owner !== 'OWNER';
export const repo = `${owner}/${repoName}`;
export const repoUrl = `https://github.com/${repo}`;
export const releasePage = `${repoUrl}/releases/latest`;

export const siteUrl = (process.env.OXC_SITE || `https://${owner.toLowerCase()}.github.io`).replace(/\/$/, '');
const base = process.env.OXC_BASE ?? `/${repoName}`;
/** Offline the docs are opened from wherever the product serves them: every link is made relative after the build. */
export const basePath = offline ? '/' : base === '' ? '/' : base;
/** The address of the online docs, with a slash at the end. */
export const onlineDocs = `${siteUrl}${base.replace(/\/$/, '')}/`;

/** The installer of a release: OpenXClient-<version>-win-x64.msi. The release workflow writes this name. */
export const installerPattern = '^OpenXClient-\\d.*-win-x64\\.msi$';
export const checksumsName = 'SHA256SUMS.txt';
