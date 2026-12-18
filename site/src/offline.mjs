// The offline copy of the docs that ships inside the product (OXC_DOCS_OFFLINE=1, "npm run build:offline").
// Without the flag every export here changes nothing: the online site stays as it is.
//
// What is different offline:
//   - the landing page, the download page and the 404 page (they ask GitHub or lead to it) are not built; the start
//     page leads to the introduction; the header has no Download and no GitHub (src/community.config.mjs)
//   - no search (Pagefind needs WebAssembly, which the product's Content-Security-Policy does not allow),
//     no links to social sites, no "Edit page" links
//   - after the build every link, picture and style address is made relative and every folder link names its
//     index.html, so the copy works under any address (the product serves it under /docs/) and from a disk
//   - every inline script is moved into a file of its own (_inline/<hash>.js): the product allows scripts
//     from itself only (script-src 'self')
import { createHash } from 'node:crypto';
import { mkdir, readdir, readFile, rm, writeFile } from 'node:fs/promises';
import { dirname, join, posix, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

export const offline = process.env.OXC_DOCS_OFFLINE === '1';

/** The pages left out, as patterns of the docs loader (src/content.config.ts). */
export const offlineExcluded = ['index.mdx', 'download.mdx', '404.mdx'];

/** The first page of the offline copy. */
export const offlineStart = 'start/introduction/';

/** Offline the sidebar has no Home (the landing page) and no Download: neither page is built. */
export function offlineSidebar(sidebar) {
	return offline ? sidebar.filter((e) => e.link !== '/' && e.slug !== 'download') : sidebar;
}

const external = /^([a-z][a-z0-9+.-]*:|#|\/\/)/i;

/** `ref` as written in the page `file` (both with "/"), as a relative address that names a file. */
function relative(ref, file, files) {
	if (!ref || external.test(ref)) return ref;
	const dir = posix.dirname(file) === '.' ? '' : posix.dirname(file);
	const url = new URL(ref, `http://docs/${dir ? `${dir}/` : ''}`);
	let path = decodeURIComponent(url.pathname).replace(/^\//, '');
	if (path === '' || path.endsWith('/')) path += 'index.html';
	else if (!files.has(path) && files.has(`${path}/index.html`)) path += '/index.html';
	const rel = posix.relative(dir, path) || posix.basename(path);
	return `${rel}${url.search}${url.hash}`;
}

async function makeRelative(out, logger) {
	// Files only the online site needs.
	for (const f of ['robots.txt', 'sitemap-index.xml', 'sitemap-0.xml', '404.html', 'og/openxclient.png']) await rm(join(out, f), { force: true });
	const all = (await readdir(out, { recursive: true, withFileTypes: true }))
		.filter((e) => e.isFile())
		.map((e) => posix.relative(out.split(sep).join('/'), join(e.parentPath, e.name).split(sep).join('/')));
	const files = new Set(all);
	let links = 0;
	let scripts = 0;
	await mkdir(join(out, '_inline'), { recursive: true });

	for (const file of all.filter((f) => f.endsWith('.html'))) {
		const path = join(out, file);
		let html = await readFile(path, 'utf-8');

		// Addresses that only mean something online.
		html = html.replace(/<link rel="canonical"[^>]*>/g, '').replace(/<link rel="sitemap"[^>]*>/g, '').replace(/<meta property="og:url"[^>]*>/g, '');

		// Inline scripts into files. Data blocks (JSON) stay.
		const pending = [];
		html = html.replace(/<script(\s[^>]*)?>([\s\S]*?)<\/script\b[^>]*>/gi, (all, attrs = '', body) => {
			if (/\ssrc=/.test(attrs) || !body.trim()) return all;
			const type = /\stype="([^"]*)"/.exec(attrs)?.[1] ?? '';
			if (type && type !== 'module' && type !== 'text/javascript') return all;
			// A script in a file is looked for from the file, not from the page.
			const code = body.replace(/(["'`])\/_astro\//g, '$1../_astro/');
			const name = `_inline/${createHash('sha256').update(code).digest('hex').slice(0, 16)}.js`;
			pending.push([name, code]);
			scripts++;
			return `<script${attrs} src="${relative(`/${name}`, file, new Set([...files, name]))}"></script>`;
		});
		for (const [name, code] of pending) {
			files.add(name);
			await writeFile(join(out, name), code);
		}

		html = html.replace(/(\s(?:href|src|poster)=")([^"]*)"/g, (all, attr, ref) => {
			const next = relative(ref.replace(/&amp;/g, '&'), file, files);
			if (next === ref) return all;
			links++;
			return `${attr}${next.replace(/&/g, '&amp;')}"`;
		});
		html = html.replace(/(\ssrcset=")([^"]*)"/g, (all, attr, set) =>
			`${attr}${set.split(',').map((part) => { const [ref, ...size] = part.trim().split(/\s+/); return [relative(ref, file, files), ...size].join(' '); }).join(', ')}"`);
		// Styles inside the page.
		html = html.replace(/url\((['"]?)(\/(?!\/)[^)'"]+)\1\)/g, (all, q, ref) => `url(${q}${relative(ref, file, files)}${q})`);
		await writeFile(path, html);
	}

	for (const file of all.filter((f) => f.endsWith('.css'))) {
		const path = join(out, file);
		const css = await readFile(path, 'utf-8');
		const next = css.replace(/url\((['"]?)(\/(?!\/)[^)'"]+)\1\)/g, (all, q, ref) => `url(${q}${relative(ref, file, files)}${q})`);
		if (next !== css) await writeFile(path, next);
	}

	// The start page: no landing page offline, so "/" leads to the introduction. No script: a plain refresh.
	const start = `${offlineStart}index.html`;
	await writeFile(join(out, 'index.html'), `<!doctype html>\n<html lang="en"><head><meta charset="utf-8"><title>OpenXClient documentation</title><meta http-equiv="refresh" content="0; url=${start}"></head><body><p><a href="${start}">OpenXClient documentation</a></p></body></html>\n`);
	logger.info(`offline copy: ${links} addresses made relative, ${scripts} inline scripts moved into files`);
}

export const offlineIntegrations = offline
	? [
			{
				name: 'openxclient-offline-docs',
				hooks: {
					'astro:build:done': async ({ dir, logger }) => makeRelative(fileURLToPath(dir).replace(/[\\/]$/, ''), logger),
				},
			},
		]
	: [];
