// The offline copy of the docs that ships inside the product: the site with OXC_DOCS_OFFLINE=1 (src/offline.mjs)
// into dist-offline/, then checked. "npm run build:offline"; "--check" checks an existing dist-offline/ only.
//
// Checked, because the product serves the copy under /docs/ with "default-src 'self'" and a computer without
// internet must be able to read it:
//   - index.html exists, the landing page and the download page were not built
//   - no page loads anything from another host (scripts, styles, pictures, fonts, frames)
//   - no address starts at the root ("/..."): the copy works under any path
//   - no inline script and no inline event handler (script-src 'self')
//   - every local link, picture and script has its file, and every folder link names its index.html
import { spawnSync } from 'node:child_process';
import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs';
import { dirname, join, posix, relative, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

const site = join(dirname(fileURLToPath(import.meta.url)), '..');
const out = join(site, 'dist-offline');

if (!process.argv.includes('--check')) {
	const run = (args) => {
		const result = spawnSync(process.execPath, args, {
			cwd: site,
			stdio: 'inherit',
			env: { ...process.env, OXC_DOCS_OFFLINE: '1', ASTRO_TELEMETRY_DISABLED: '1' },
		});
		if (result.status !== 0) process.exit(result.status ?? 1);
	};
	run([join('scripts', 'changelog.mjs')]);
	run([join('node_modules', 'astro', 'bin', 'astro.mjs'), 'build', '--outDir', 'dist-offline']);
}

if (!existsSync(out)) {
	console.error(`${out} does not exist: run "npm run build:offline" first.`);
	process.exit(1);
}

const errors = [];
const files = [];
const walk = (dir) => {
	for (const name of readdirSync(dir)) {
		const path = join(dir, name);
		if (statSync(path).isDirectory()) walk(path);
		else files.push(relative(out, path).split(sep).join('/'));
	}
};
walk(out);
const fileSet = new Set(files);
const external = /^([a-z][a-z0-9+.-]*:|#|\/\/)/i;

if (!fileSet.has('index.html')) errors.push('index.html missing');
if (!fileSet.has('start/introduction/index.html')) errors.push('start/introduction/index.html missing');
if (files.some((f) => f.startsWith('pagefind/'))) errors.push('the search index was built (it needs WebAssembly, which the product refuses)');

let pages = 0;
for (const f of files.filter((f) => f.endsWith('.html'))) {
	pages++;
	const html = readFileSync(join(out, f), 'utf-8');
	const dir = posix.dirname(f) === '.' ? '' : `${posix.dirname(f)}/`;
	if (/class="(cl-landing|oxc-download)[ "]/.test(html)) errors.push(`the landing page or the download page was built: ${f}`);

	// A closing tag is </script with anything after it up to the next >, as a browser reads it.
	for (const m of html.matchAll(/<script(\s[^>]*)?>([\s\S]*?)<\/script\b[^>]*>/gi)) {
		const [, attrs = '', body] = m;
		const type = /\stype="([^"]*)"/.exec(attrs)?.[1] ?? '';
		if (!/\ssrc=/.test(attrs) && body.trim() && (!type || type === 'module' || type === 'text/javascript')) errors.push(`inline script in ${f}`);
	}
	if (/<[a-z][^>]*\son[a-z]+="/i.test(html)) errors.push(`inline event handler in ${f}`);

	// What a page loads by itself must be local; a link the reader clicks may lead to the internet.
	for (const m of html.matchAll(/<(script|img|iframe|source|video|audio|embed|object)\b[^>]*?\s(?:src|data)="([^"]*)"/gi)) {
		if (/^(https?:)?\/\//i.test(m[2])) errors.push(`${f} loads ${m[2]}`);
	}
	for (const m of html.matchAll(/<link\b[^>]*>/gi)) {
		const href = /\shref="([^"]*)"/.exec(m[0])?.[1] ?? '';
		if (/rel="(stylesheet|preload|modulepreload|icon|shortcut icon|manifest)"/i.test(m[0]) && /^(https?:)?\/\//i.test(href)) errors.push(`${f} loads ${href}`);
	}
	if (/url\((['"]?)(https?:)?\/\//i.test(html)) errors.push(`${f} has a style that loads from another host`);

	for (const m of html.matchAll(/\s(?:href|src|poster)="([^"]*)"/g)) {
		const ref = m[1].replace(/&amp;/g, '&');
		if (!ref || external.test(ref)) continue;
		if (ref.startsWith('/')) { errors.push(`address from the root in ${f}: ${ref}`); continue; }
		const path = decodeURIComponent(new URL(ref, `http://docs/${dir}`).pathname).replace(/^\//, '');
		if (!fileSet.has(path)) errors.push(`broken or folder link in ${f}: ${ref}`);
	}
}

for (const f of files.filter((f) => f.endsWith('.css'))) {
	const css = readFileSync(join(out, f), 'utf-8');
	if (/url\((['"]?)(https?:)?\/\//i.test(css)) errors.push(`${f} loads from another host`);
	if (/url\((['"]?)\/(?!\/)/.test(css)) errors.push(`${f} has an address from the root`);
	if (/@import\s+(url\()?['"]?(https?:)?\/\//i.test(css)) errors.push(`${f} imports from another host`);
}
for (const f of files.filter((f) => f.endsWith('.js'))) {
	const js = readFileSync(join(out, f), 'utf-8');
	if (/["'`]\/_astro\//.test(js)) errors.push(`${f} names a file from the root (/_astro/...)`);
	if (/\bfetch\(\s*["'`]https?:/.test(js)) errors.push(`${f} asks another host`);
}

if (errors.length > 0) {
	console.error(`offline docs check failed (${errors.length}):`);
	for (const e of [...new Set(errors)].slice(0, 60)) console.error(`  ${e}`);
	process.exit(1);
}
const bytes = files.reduce((sum, f) => sum + statSync(join(out, f)).size, 0);
console.log(`offline docs ok: ${pages} pages, ${files.length} files, ${(bytes / 1048576).toFixed(2)} MB, in ${out}`);
