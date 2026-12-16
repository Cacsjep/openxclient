// Writes the docs page Project > Changelog from the repository's CHANGELOG.md, so the page and the release
// notes are one text, and copies CHANGELOG.md itself into public/ so the page offers it as a download. Runs before
// every build and dev start (npm run build / dev / build:offline); the page and the copy are git-ignored.
// The look is the changelog of the MS Community Plugins site, made here instead of by a script in the page: the
// version as "v0.1.0" with its date beside it, a kind of change (Added, Fixed ...) as a badge.
import { copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const source = join(here, '..', '..', 'CHANGELOG.md');
const target = join(here, '..', 'src', 'content', 'docs', 'project', 'changelog.md');
const copy = join(here, '..', 'public', 'CHANGELOG.md');
// The kinds of Keep a Changelog, as badges in the tone of the MS Community Plugins changelog.
const KINDS = { added: 'added', fixed: 'fixed', security: 'security', changed: 'other', removed: 'other', deprecated: 'other' };

const lines = existsSync(source) ? readFileSync(source, 'utf-8').split(/\r?\n/) : [];
const out = [];
let started = false;
let unreleased = false;
for (const line of lines) {
	// "## [0.1.0] - 2026-12-10": the version as heading, the date below it.
	const release = /^## \[(?<version>[^\]]+)\](?:\s*-\s*(?<date>\S+))?/.exec(line);
	if (release) {
		const { version, date } = release.groups;
		// "## [Unreleased]" is never published: the site is built before the release (by hand while the repository is private, later on every push to main).
		unreleased = version.toLowerCase() === 'unreleased';
		if (unreleased) continue;
		started = true;
		out.push(`## v${version}`, '', ...(date ? [`<p class="changelog-date">${date}</p>`] : []));
		continue;
	}
	// Everything before the first release, the Unreleased section and the link list at the end stay out.
	if (!started || unreleased || /^\[[^\]]+\]:\s/.test(line)) continue;
	// "### Added" as a badge; another heading ("### Upgrading ...") one level smaller, so the versions stand out.
	const kind = /^### (\w+)\s*$/.exec(line)?.[1];
	if (kind && KINDS[kind.toLowerCase()]) out.push(`<p class="changelog-kind"><span class="ms-badge ${KINDS[kind.toLowerCase()]}">${kind}</span></p>`);
	else out.push(line.startsWith('### ') ? `#${line}` : line);
}

const page = [
	'---',
	'title: Changelog',
	'description: What changed in every OpenXClient release, newest first.',
	'tableOfContents:',
	'  maxHeadingLevel: 2',
	'editUrl: false',
	'---',
	'',
	'What changed in every release, newest first. The same text is in the release notes on GitHub.',
	'',
	'<p class="changelog-get"><a class="pill small" href="../../CHANGELOG.md" download>Download CHANGELOG.md</a></p>',
	'',
	...(out.length ? out : ['No release yet.']),
].join('\n').replace(/\n{3,}/g, '\n\n').trimEnd() + '\n';

mkdirSync(dirname(target), { recursive: true });
writeFileSync(target, page);
if (existsSync(source)) {
	mkdirSync(dirname(copy), { recursive: true });
	copyFileSync(source, copy);
}
console.log(`Changelog page: ${out.filter((l) => l.startsWith('## ')).length} releases`);
