// The latest GitHub release, read once per build and shared by the download button and the footer. The Pages
// workflow passes its token, so the build is not held up by the limit for anonymous requests. Nothing is asked
// while the repository owner is the placeholder, and nothing in the offline copy.
import { offline, ownerKnown, releasePage, repo } from '../site.mjs';

export type Asset = { name: string; size?: number; browser_download_url: string };
export type Release = { version: string; url: string; assets: Asset[] };

let cached: Promise<Release> | undefined;

export function latestRelease(): Promise<Release> {
	cached ??= load();
	return cached;
}

async function load(): Promise<Release> {
	const none: Release = { version: '', url: releasePage, assets: [] };
	if (offline || !ownerKnown) return none;
	try {
		const response = await fetch(`https://api.github.com/repos/${repo}/releases/latest`, {
			headers: {
				Accept: 'application/vnd.github+json',
				...(process.env.GITHUB_TOKEN ? { Authorization: `Bearer ${process.env.GITHUB_TOKEN}` } : {}),
			},
		});
		if (response.ok) {
			const release = await response.json();
			return { version: release.tag_name ?? '', url: release.html_url ?? releasePage, assets: release.assets ?? [] };
		}
	} catch {
		// No network at build time: the button opens the release page, no version is shown.
	}
	return none;
}
