// How complete OpenXClient is, in one number: the percentage of the feature completeness page (src/lib/features.ts
// reckons it from src/data/features.json, with its rule), so the start page and that page never say two numbers.
import { percent, counted } from '../lib/features.ts';

export function completeness() {
	return Number.isFinite(percent) ? { percent, items: counted.length } : null;
}
