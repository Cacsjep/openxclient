// What the community look (src/community) shows on the OpenXClient site: the main links of the header, the start
// page's sections and closing band, the footer's columns and the trademark line. Paths are inside the site (its
// base is added). Offline (the copy inside the product) the header has no Download and no GitHub, and nothing here
// that leads to the internet is shown: src/community/*.astro look at `offline`.
import { offline, repoUrl } from './site.mjs';

const docs = ['/start/', '/viewing/', '/guide/', '/help/', '/docs/'];

export default {
	name: 'OpenXClient',
	links: [
		{ label: 'Docs', href: offline ? '/start/introduction/' : '/docs/', match: docs },
		{ label: 'Features', href: '/project/feature-status/', match: ['/project/feature-status/'] },
		...(offline ? [] : [{ label: 'Download', href: '/download/', match: ['/download/'] }]),
		{ label: 'Changelog', href: '/project/changelog/', match: ['/project/changelog/'] },
	],
	download: offline ? '' : '/download/',
	github: offline ? '' : repoUrl,
	issues: offline ? '' : `${repoUrl}/issues`,
	license: 'MIT',
	about: 'A concept project for one front end for Milestone XProtect™ in the browser: the Web Client, the Management Client and the Smart Client in one interface. Open source, built together.',
	requirements: 'Milestone XProtect 2026 · the service on Windows 10 or Server 2016 and newer, 64-bit · people on any system with a current browser',
	note: 'OpenXClient is an independent open source project, not affiliated with or endorsed by Milestone Systems A/S. Milestone and XProtect are trademarks of Milestone Systems A/S.',
	columns: [
		{
			title: 'Get started',
			links: [
				{ label: 'What OpenXClient is', href: '/start/introduction/' },
				{ label: 'Download', href: '/download/' },
				{ label: 'Installation', href: '/start/installation/' },
				{ label: 'Signing in', href: '/start/signing-in/' },
			],
		},
		{
			title: 'Documentation',
			links: [
				{ label: 'All docs', href: '/docs/' },
				{ label: 'Viewing mode', href: '/viewing/views/' },
				{ label: 'Roles and permissions', href: '/guide/roles/' },
				{ label: 'Hardware', href: '/guide/hardware/' },
				{ label: 'Troubleshooting', href: '/help/troubleshooting/' },
			],
		},
		{
			title: 'Project',
			links: [
				{ label: 'Feature completeness', href: '/project/feature-status/' },
				{ label: 'Changelog', href: '/project/changelog/' },
				{ label: 'Security', href: '/help/security/' },
				{ label: 'Licence and trademarks', href: '/project/license/' },
			],
		},
		{
			title: 'Community',
			links: [
				{ label: 'Source on GitHub', href: repoUrl },
				{ label: 'Releases', href: `${repoUrl}/releases` },
				{ label: 'Report a bug', href: `${repoUrl}/issues/new/choose` },
				{ label: 'Security reports', href: `${repoUrl}/security/policy` },
			],
		},
	],
};
