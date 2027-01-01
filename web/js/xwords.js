// XRules in words and the small things every module of it needs, as pure functions: the live lines under a node,
// the lines of a run that is shown again. The days of a rule are 1 (Monday) to 7,
// as the service has them.
import { dayWord } from './util.js';
import { resampler, pcm } from './speak.js';

/** What "Play a sound" is called once its sound and speakers have names, else ''. `speaker` is the name of the only one. */
export function playWords(sound, count, speaker) {
  const on = count > 1 ? `${count} speakers` : count === 1 ? speaker : '';
  return sound && on ? `Play ${sound} on ${on}` : '';
}

/** A decoded file (`channels` of samples at `rate`) as a sound is stored: one channel, 8000 Hz, 16 bits little-endian. */
export function soundBytes(channels, rate) {
  const mixed = new Float32Array(channels[0].length);
  for (const channel of channels) for (let i = 0; i < mixed.length; i += 1) mixed[i] += channel[i] / channels.length;
  return pcm(resampler(rate)(mixed));
}

export const copyOf = (x) => JSON.parse(JSON.stringify(x));
/**
 * What the editor takes of its rule after On or Off was written onto the version `from`, now stored as `now`. A draft
 * of another version keeps that version's stamp, so that Save is still refused over the other's work: only the switch
 * follows what is stored.
 */
export const switched = (base, from, now) => (from === base.modified
  ? { base: now, modified: now.modified }
  : { base: { ...base, enabled: now.enabled }, modified: base.modified });
/** An id as ids are compared: the service stores them in small letters, lists may spell them otherwise. */
export const lower = (id) => String(id ?? '').toLowerCase();
/** A day of a rule in words. */
export const ruleDay = (d, how) => dayWord(d % 7, how);
export const daysList = (days) => (days?.length ? [...days].sort((a, b) => a - b).map((d) => ruleDay(d)).join(', ') : '');
/** What a data point holds. */
export const KIND_WORDS = { number: 'Number', switch: 'On or off', text: 'Text' };

// The built-in object types, { kind, name, fields: [{ key, name, min, max }], uses }, as `GET /api/points` answers them
// (points.rs); xstore.js hands them in at every reading. A viewer has none: then the kind word stands for the name.
let types = [];
export const useTypes = (list) => { types = list || []; };
export const pointTypes = () => types;
export const typeOf = (kind) => types.find((t) => t.kind === kind) || null;
/** Whether a data point of this kind holds an object and not one value. */
export const isObject = (kind) => !!kind && !KIND_WORDS[kind];
export const kindWords = (kind) => KIND_WORDS[kind] || typeOf(kind)?.name || kind;
/** Whether a point of this kind may be used for `use` ('map', 'dashboard', 'overlay', 'pill', 'rules'); one value everywhere but as a moving item ('map'). */
export const mayUse = (kind, use) => (isObject(kind) ? !!typeOf(kind)?.uses.includes(use) : use !== 'map');
/** Why the point called `name` is not taken where its type has no use. */
export const refusedSays = (kind, name) => `“${name}” is a ${kindWords(kind).toLowerCase()}.${typeOf(kind)?.uses.includes('map') ? ' It is shown on a geographic map as a moving item.' : ''}`;
export const limitSays = (f) => `${f.name} is a number from ${f.min} to ${f.max}.`;
/** The value of an object point: "48.2082, 16.3738", "no position yet" before the first. */
export const objectWords = (p) => (p.fields?.length ? p.fields.map((v) => String(Number(Number(v).toFixed(6)))).join(', ') : `no ${kindWords(p.kind).toLowerCase()} yet`);
export const RELATIONS = { above: 'Above', below: 'Below', equal: 'Equal to', atleast: 'At least', atmost: 'At most' };
/** The values "A certificate ends" hands on (xrules.rs). */
const CERTIFICATE_VALUES = ['certificates', 'certificateDays'];
/** The values "System health" hands on. */
const HEALTH_VALUES = ['state', 'count', 'names', 'first'];
/**
 * What "System health" watches, by its `what`: its words, whether it watches recording servers (else cameras and camera
 * groups) and the fields of its own with what a new one holds (`days` may be left out).
 */
export const HEALTH = {
  recorder: { name: 'A recording server does not answer', servers: true, fields: { for: 5 } },
  camera: { name: 'A camera has a problem', fields: { for: 5 } },
  storage: { name: 'A storage has a problem', servers: true, fields: { for: 5, below: 10 } },
  retention: { name: 'Recordings are kept too short', fields: { days: undefined } },
  recordings: { name: 'No new recordings', fields: { hours: 24 } },
};
/**
 * The patch of a "System health" node that is set to watch `what`: a field it had already stays, one the choice does not go
 * by is left out, and the sources stay only where they are of the same sort.
 */
export const healthPatch = (node, what) => ({
  what,
  sources: !!HEALTH[node.what]?.servers === !!HEALTH[what].servers ? node.sources || [] : [],
  for: undefined, below: undefined, days: undefined, hours: undefined,
  ...Object.fromEntries(Object.entries(HEALTH[what].fields).map(([key, start]) => [key, node[key] ?? start])),
});
/** Whom a "System health" node watches, in short; `sourceName` is the name of the only one, where the page knows it. */
export function healthWhom(node) {
  const servers = HEALTH[node.what]?.servers;
  const list = node.sources || [];
  if (!list.length) return servers ? 'All recording servers' : 'All cameras';
  const groups = list.filter((x) => x.type === 'cameraGroups').length;
  const sort = servers ? 'recording server' : !groups ? 'camera' : groups === list.length ? 'camera group' : 'source';
  if (list.length === 1) return node.sourceName || `1 ${sort}`;
  return `${list.length} ${sort}s`;
}
/** The names of the values the "HTTP request arrives", "MQTT message arrives", "A trap arrives" and "Metadata arrives" nodes pick and the "Data point changes", "System health" and "A certificate ends" nodes give, each once. */
export const pickNames = (nodes) => [...new Set((nodes || []).flatMap((n) => (['hook', 'mqtt', 'snmpTrap', 'metadata'].includes(n.kind) ? (n.picks || []).map((p) => p.name) : n.kind === 'changed' ? [n.name] : n.kind === 'certificates' ? CERTIFICATE_VALUES : n.kind === 'health' ? HEALTH_VALUES : [])).filter(Boolean))];
/** What "Data point changes" waits for, as it stands after the name of the point. */
export const CHANGES = { value: 'changes', on: 'goes on', off: 'goes off', lost: 'has no current value', back: 'is current again' };
/** What a "Data point changes" node waits for, once its data point is known: of the two points every connector has, by the connector's name. */
export function changeWords(n) {
  if (!n.pointName) return '';
  const built = n.built === 'error' ? { value: 'error' } : n.built === 'connected' ? { on: 'connected', off: 'disconnected', value: 'connects or disconnects' } : {};
  return built[n.on] ? `${n.connectorName} ${built[n.on]}` : `${n.pointName} ${CHANGES[n.on] || CHANGES.value}`;
}
/** How sure a message of MQTT is to arrive: the choices of a node and of a data point. */
export const QOS = [['0', '0: at most once'], ['1', '1: at least once']];
/** Whether a table of a Modbus device holds bits, which are read as on or off. */
export const onBits = (table) => table === 'coil' || table === 'input';
/** A text of a data point in quotes, cut when long. */
export const quoted = (text, most = 30) => `"${String(text ?? '').length > most ? `${String(text).slice(0, most - 1)}…` : text ?? ''}"`;
/** The kind of the data point of a node: as the page knows the point (`of`), else as what the node holds says. */
export function nodeKind(n) {
  if (n.of) return n.of;
  if (n.fields?.length) return 'object'; // which one, only the point says
  if (n.is === 'on' || n.is === 'off' || ['on', 'off', 'toggle'].includes(n.op)) return 'switch';
  if (n.is === 'exactly' || (n.op === 'set' && typeof n.text === 'string' && (n.value ?? null) === null)) return 'text';
  return 'number';
}

/** The server a request goes to, never its path or query: they may hold what is nobody's business. */
export function hostOf(url) {
  try { return new URL(String(url || '').replace(/\{[^{}]*\}/g, 'x')).host; } catch { return ''; }
}

/** "3 s ago", "4 min ago", "2 h ago". */
export function ago(ms) {
  const s = Math.max(0, Math.round(ms / 1000));
  return s < 60 ? `${s} s ago` : s < 3600 ? `${Math.floor(s / 60)} min ago` : `${Math.floor(s / 3600)} h ago`;
}
const left = (ms) => Math.max(1, Math.ceil(ms / 1000));

/** What an action said: a counted data point with its unit ("Now 10 cars"), a long text of one cut. */
const saidWords = (a, point) => {
  const said = String(a.said || (a.ok ? 'Done' : 'Failed'));
  const p = point?.(a.node);
  if (p?.kind === 'text') return said.length > 60 ? `${said.slice(0, 59)}…` : said;
  return p?.unit && /^Now -?[\d.e+]+$/.test(said) ? `${said} ${p.unit}` : said;
};

/**
 * The status message of the service as the canvas wants it: { node id: { lines: [{ text, tone }], on } }. A line may
 * have `short`, what a chip says of it, and that of a join's input has `seen`. `title(node)`
 * names a node, `time(ms)` writes a moment, `point(id)` is { kind, unit } of the data point of a node, `now` is in milliseconds.
 */
export function liveStatus(rule, status, now, { title, time, point }) {
  const out = Object.create(null); // by node id, which may be any word: "__proto__" is one like the others
  const put = (id, line) => { (out[id] ||= { lines: [] }).lines.push(line); };
  for (const s of status?.nodes || []) {
    if (s.inputs) {
      for (const input of s.inputs) {
        const wire = rule.wires.find((w) => w.to === s.node && w.slot === input.slot);
        const from = wire && rule.nodes.find((n) => n.id === wire.from);
        if (!from) continue;
        put(s.node, input.seen ? { text: `${title(from)}, seen ${ago(now - input.seen)}`, tone: 'ok', seen: true } : { text: `${title(from)}, not seen yet`, tone: 'off', seen: false });
      }
    } else if ('until' in s) {
      put(s.node, s.until > now ? { text: `Blocks for ${left(s.until - now)} s`, short: `${left(s.until - now)} s` } : { text: 'Ready', short: 'ready', tone: 'off' });
    } else if ('waiting' in s) {
      put(s.node, s.waiting ? { text: `${s.waiting} waiting${s.next ? `, next in ${left(s.next - now)} s` : ''}`, short: `${s.waiting} waiting` } : { text: 'Nothing waiting', short: 'none waiting', tone: 'off' });
    } else if ('on' in s) {
      put(s.node, s.on ? { text: 'True now', tone: 'ok' } : { text: 'False now', tone: 'off' });
      out[s.node].on = !!s.on;
    }
  }
  for (const [id, a] of Object.entries(status?.actions || {})) {
    // Of a "MQTT message arrives", "A trap arrives", "Metadata arrives" or "System health" node the time is since when it says this.
    const since = ['mqtt', 'snmpTrap', 'metadata', 'health'].includes(rule.nodes.find((n) => n.id === id)?.kind) ? ' since' : ',';
    put(id, { text: `${saidWords({ ...a, node: id }, point).replace(/\.$/, '')}${since} ${time(a.time)}`, tone: a.ok ? 'ok' : 'bad' });
  }
  return out;
}

/** A run of the log on the canvas: what stopped it under its node, the result of each action under its own. */
export function runStatus(row, point) {
  const out = Object.create(null);
  const put = (id, line) => { (out[id] ||= { lines: [] }).lines.push(line); };
  for (const s of row?.detail?.stops || []) put(s.node, { text: s.said, tone: 'off' });
  for (const a of row?.detail?.actions || []) put(a.node, { text: saidWords(a, point), tone: a.ok ? 'ok' : 'bad' });
  return out;
}

/** The nodes a run went through or ended at. */
export const runNodes = (row) => [...new Set([...(row?.detail?.passed || []), ...(row?.detail?.stops || []).map((s) => s.node), ...(row?.detail?.actions || []).map((a) => a.node)])];

export const runFailed = (row) => (row?.detail?.actions || []).some((a) => !a.ok);

/**
 * What the rules page shows of the connectors: it is drawn again only when this changes, not at every change of a state
 * or an error. `error` counts while there is no list.
 */
export const connectorShape = (list, error = '') => (list ? JSON.stringify(list.map((c) => [c.id, c.name, c.kind, !!c.enabled])) : error);

/** What is added to the clock of this computer to have the service's: the `now` of a status as it arrives; 0 without one. */
export const clockOffset = (status, here) => (Number.isFinite(status?.now) ? status.now - here : 0);

/** Failed rounds in a row after which what was last read is no longer shown as current. */
export const OLD_AFTER = 3;
/** One round of a reading (`r.failed` in a row) failed: true when what was read has just become old. */
export function missed(r) { r.failed = (r.failed || 0) + 1; return r.failed === OLD_AFTER; }

/** Data points (by id) of a reading that is not current (`stale`: { since, why }): each is old, one never read stays so. */
export const asOld = (points, stale) => new Map([...points].map(([id, p]) => [id, p.state === 'waiting' ? p
  : { ...p, state: 'old', since: p.state === 'old' ? p.since : stale.since, why: stale.why }]));

/** A rule as it would be stored, in one order, to tell whether something changed: an empty label and no "for" are none. */
export function canonical(rule) {
  const sorted = (v) => {
    if (Array.isArray(v)) return v.map(sorted);
    if (!v || typeof v !== 'object') return v;
    return Object.fromEntries(Object.keys(v).sort().filter((k) => v[k] !== undefined && v[k] !== null && !(k === 'label' && !v[k])).map((k) => [k, sorted(v[k])]));
  };
  const { name, enabled, nodes, wires } = rule;
  return JSON.stringify(sorted({ name, enabled: !!enabled, nodes, wires: [...(wires || [])].sort((a, b) => `${a.to}:${a.slot}`.localeCompare(`${b.to}:${b.slot}`)) }));
}

/** Whether two states of one node differ in what Save would store, a typed secret included. */
export const differs = (a, b) => canonical({ nodes: [a], wires: [] }) !== canonical({ nodes: [b], wires: [] });
