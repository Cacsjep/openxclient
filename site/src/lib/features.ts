// The figures of the feature completeness sheet, reckoned at build time from src/data/features.json, so no number
// on the site is typed by hand. Shared by the feature page and the landing page.
import data from '../data/features.json';

export type Row = (typeof data.areas)[number]['items'][number] & { plan?: string; effort?: string; where?: string; source?: string; docs?: string; highlight?: boolean; how?: string };

export const rows: Row[] = data.areas.flatMap((a) => a.items as Row[]);

/** Rows that cannot be built at all stay out of the total. */
export const counted = rows.filter((r) => r.effort !== 'impossible');

const weight = (r: Row) => data.statuses[r.status as keyof typeof data.statuses]?.weight ?? 0;

/** Built and built differently count 1, missing 0 (also extreme effort); the counts are what the bars show. */
const tally = (of: Row[]) => {
	const n = (s: string) => of.filter((r) => r.status === s).length;
	return { built: n('built'), differ: n('differ'), missing: n('missing'), total: of.length,
		percent: Math.round((of.reduce((sum, r) => sum + weight(r), 0) / of.length) * 100) };
};

/** Everything compared with Milestone's clients. */
export const overall = tally(counted);

/** What is built, and what is missing but planned: how far the plan has come. */
export const planned = tally(counted.filter((r) => r.status !== 'missing' || r.plan === 'planned'));

export const percent = overall.percent;

/** The rule in one sentence, written from the weights in the data. */
export function rule(): string {
	const w = (k: keyof typeof data.statuses) => data.statuses[k].weight;
	const done = (['built', 'differ', 'missing'] as const).filter((k) => w(k) > 0).map((k) => data.statuses[k].label.toLowerCase()).join(' and ');
	return `${done[0].toUpperCase()}${done.slice(1)} count as done; rows nobody can build and what only OpenXClient has are left out. `
		+ `Version ${data.basedOn}, checked on ${data.updated}.`;
}

/** The rows chosen by hand in the data (`highlight`), what a Milestone user would look for first. */
const chosen = counted.filter((r) => r.highlight);
export const notYet = chosen.filter((r) => r.status === 'missing').sort((a, b) => Number(b.plan === 'planned') - Number(a.plan === 'planned'));
export const different = chosen.filter((r) => r.status === 'differ');

/** The anchor of a row in the table. */
export const anchor = (r: Row) => `row-${r.name.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '')}`;

export { data };
