import { defineCollection } from 'astro:content';
import { glob } from 'astro/loaders';
import { docsLoader } from '@astrojs/starlight/loaders';
import { docsSchema } from '@astrojs/starlight/schema';
import { offline, offlineExcluded } from './offline.mjs';

// The offline copy of the docs (OXC_DOCS_OFFLINE=1, src/offline.mjs): Starlight's docs loader without the
// pages that only make sense online (the landing page with the download button).
const loader = offline
	? glob({
			base: './src/content/docs',
			pattern: ['**/[^_]*.{markdown,mdown,mkdn,mkd,mdwn,md,mdx}', ...offlineExcluded.map((p: string) => `!${p}`)],
		})
	: docsLoader();

export const collections = {
	docs: defineCollection({ loader, schema: docsSchema() }),
};
