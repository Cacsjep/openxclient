// The figures of the feature completeness sheet, reckoned at build time from src/data/features.json, so no number
// on the site is typed by hand. Shared by the feature page and the landing page.
import data from '../data/features.json';

export type Row = (typeof data.areas)[number]['items'][number] & { plan?: string; effort?: string; where?: string; source?: string; docs?: string };

export const rows: Row[] = data.areas.flatMap((a) => a.items as Row[]);

/** Rows that cannot be built at all stay out of the total. */
export const counted = rows.filter((r) => r.effort !== 'impossible');

const weight = (r: Row) => data.statuses[r.status as keyof typeof data.statuses]?.weight ?? 0;

/** Built and built differently count 1, built but not tried 0.5, missing 0 (also extreme effort). */
export const percent = Math.round((counted.reduce((sum, r) => sum + weight(r), 0) / counted.length) * 100);

/** The rule in one sentence, written from the weights in the data. */
export function rule(): string {
	const w = (k: keyof typeof data.statuses) => String(data.statuses[k].weight);
	return `Each row compared with Milestone's clients counts: Built ${w('built')}, Built differently ${w('differ')}, Built but not tried ${w('untried')}, Missing ${w('missing')} (also when its effort is Extreme). `
		+ `Rows whose effort is Impossible are left out of the total, as nobody can build them, and so are the rows of what only OpenXClient has. `
		+ `${counted.length} of ${rows.length} rows are counted.`;
}

/** A status key, or for a missing row its plan: what the counts and the landing page show. */
export const kinds = [
	{ key: 'built', label: data.statuses.built.label, of: (r: Row) => r.status === 'built' },
	{ key: 'differ', label: data.statuses.differ.label, of: (r: Row) => r.status === 'differ' },
	{ key: 'untried', label: data.statuses.untried.label, of: (r: Row) => r.status === 'untried' },
	{ key: 'planned', label: 'Missing, planned', of: (r: Row) => r.status === 'missing' && r.plan === 'planned' && r.effort !== 'impossible' },
	{ key: 'missing', label: 'Missing, not planned or left out', of: (r: Row) => r.status === 'missing' && r.plan !== 'planned' && r.effort !== 'impossible' },
	{ key: 'impossible', label: 'Impossible', of: (r: Row) => r.effort === 'impossible' },
].map((k) => ({ ...k, n: rows.filter(k.of).length }));

export const efforts = Object.entries(data.efforts).map(([key, v]) => ({ key, label: v.label, n: rows.filter((r) => r.status === 'missing' && r.effort === key).length }));

export { data };
