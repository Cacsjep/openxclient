// Puts the offline copy of the docs (dist-offline/, "npm run build:offline") where the product takes it from:
// web/docs/ of the repository. A release build of the service carries the whole web/ folder inside the program
// (rust-embed), so the docs are then served under https://<service>/docs/index.html with no change to the service.
//
//   node scripts/install-offline.mjs              -> ../web/docs
//   node scripts/install-offline.mjs --to <dir>   -> another folder
//
// The target is emptied first, but only when it is a folder this script made before (it carries the marker
// file .openxclient-docs) or does not exist yet: nothing else is ever deleted. web/docs/ is build output:
// it belongs in .gitignore, not in a commit.
import { cpSync, existsSync, mkdirSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const site = join(dirname(fileURLToPath(import.meta.url)), '..');
const from = join(site, 'dist-offline');
const at = process.argv.indexOf('--to');
const to = resolve(at > 0 && process.argv[at + 1] ? process.argv[at + 1] : join(site, '..', 'web', 'docs'));
const marker = '.openxclient-docs';

if (!existsSync(join(from, 'index.html'))) {
	console.error(`${from} has no index.html: run "npm run build:offline" first.`);
	process.exit(1);
}
if (existsSync(to) && readdirSync(to).length > 0 && !existsSync(join(to, marker))) {
	console.error(`${to} exists and was not made by this script (no ${marker}): not touched. Empty it yourself or name another folder with --to.`);
	process.exit(1);
}
rmSync(to, { recursive: true, force: true });
mkdirSync(to, { recursive: true });
cpSync(from, to, { recursive: true });
writeFileSync(join(to, marker), 'Offline copy of the OpenXClient docs, written by site/scripts/install-offline.mjs. Do not edit: change site/ and build again.\n');
console.log(`offline docs copied to ${to}`);
