// What becomes of the secrets of XRules nodes in the page: the steps of undo never hold a typed one.
// No DOM here: tools\xrules-check.mjs runs this in Node.

const KEPT = (k, v) => (k === 'secret' && v ? (v.set ? { set: true } : {}) : v);

/** A rule's state as it may lie in the undo history: typed secrets are left out. */
export const bare = (state) => JSON.stringify(JSON.parse(state), KEPT);

/**
 * A node as its dialog works on it: a copy of its own, so that what is typed there reaches the rule by "Apply" alone
 * and "Cancel" leaves nothing of it behind.
 */
export const draftOf = (node) => JSON.parse(JSON.stringify(node));

const rest = (value) => JSON.stringify(value, (k, v) => (k === 'secret' ? undefined : v));

/** Whether there is something to undo between two states: typing a secret alone is no step. */
export const isStep = (before, after) => rest(JSON.parse(before)) !== rest(JSON.parse(after));

const unplaced = (node) => rest({ ...node, x: 0, y: 0 });

/**
 * A step of the history, to be shown again beside the nodes there are now. A node that differs only
 * in its place keeps what is typed in it; any other gets no typed secret, only that one is stored.
 */
export function restored(step, now) {
  const state = JSON.parse(step);
  for (const node of state.nodes) {
    const is = node.secret && now.find((n) => n.id === node.id);
    if (!is || is.auth !== node.auth) continue;
    if (unplaced(is) === unplaced(node)) node.secret = JSON.parse(JSON.stringify(is.secret || {}));
    else if (is.secret?.set) node.secret = { set: true };
  }
  return state;
}

/**
 * Puts a typed secret into its field as the text of its input once the kit has made that. Given to the element before,
 * the kit would write it into an attribute.
 */
export function typedInto(field, value, Observer = globalThis.MutationObserver) {
  if (!value) return field;
  const set = () => { if (!field.querySelector('input')) return false; field.value = value; return true; };
  if (!set()) {
    const made = new Observer(() => { if (set()) made.disconnect(); });
    made.observe(field, { childList: true });
  }
  return field;
}

/** The fields of a connector besides its name, as the service takes them; a stored password stays where it is. */
const secretOf = (c) => (c.secret?.value ? { value: c.secret.value } : c.secret?.set ? { set: true } : {});
const signIn = (c) => ({ user: c.user || '', secret: secretOf(c) });
const FIELDS = {
  modbus: (c) => ({ host: c.host, port: c.port }),
  mqtt: (c) => ({ host: c.host, port: c.port, tls: !!c.tls, anyCertificate: !!(c.tls && c.anyCertificate), ...signIn(c), statusTopic: c.statusTopic || '' }),
  opcUa: (c) => ({ address: c.address, security: c.security, anyCertificate: !!((encrypted(c) || c.user) && c.anyCertificate), ...signIn(c) }),
  // The community is kept as the password of a broker is.
  snmp: (c) => ({ host: c.host, port: c.port, version: c.version, secret: secretOf(c), trapPort: c.trapPort ?? null }),
  email: (c) => ({ host: c.host, port: c.port, security: c.security, anyCertificate: !!(encrypted(c) && c.anyCertificate), ...signIn(c), from: c.from || '', fromName: c.fromName || '', perHour: c.perHour }),
};
export const connectorFields = (c) => FIELDS[c.kind](c);

/** Whether a connector is encrypted: an email or OPC UA one says how, a broker whether. */
const encrypted = (c) => (c.security ? c.security !== 'none' : !!c.tls);
/** Whether `now` is less protected than `stored`: no longer encrypted, of an OPC UA server any lower security. */
const LEVEL = { none: 0, sign: 1, signEncrypt: 2 };
const lowered = (stored, now) => (stored.kind === 'opcUa' ? LEVEL[now.security] < LEVEL[stored.security] : encrypted(stored) && !encrypted(now));

export const RETYPE = 'Type the password again: it is kept for the server, the user and the certificate check it was typed for.';

export const RETYPE_COMMUNITY = 'Type the community again: it is kept for the host and port it was typed for.';

/** Whether the password (an SNMP community) `stored` has must be typed again for the connector as it is now (the service's `keep`). */
export const retype = (stored, now) => !!stored?.secret?.set && (stored.kind === 'snmp' || !!now.user) && !now.secret?.value
  && (stored.address !== now.address || stored.host !== now.host || stored.port !== now.port || stored.user !== now.user || lowered(stored, now) || !!(now.anyCertificate && !stored.anyCertificate));

/**
 * Whether the stored secret of `stored` still serves the node as it is now: not for another sign-in,
 * nor once any certificate is accepted (the service refuses that, too).
 */
export const keeps = (stored, node) => !!stored?.secret?.set && stored.auth === node.auth && !(node.anyCertificate && !stored.anyCertificate);

/**
 * Takes out of `nodes` what only the stored rule knows, for a copy of it or one that is made again: a stored secret, and
 * the address of "HTTP request arrives" (the service makes a new one). A secret that is typed stays. Answers what was
 * there.
 */
export function unstored(nodes) {
  const lost = { address: false, secret: false };
  for (const n of nodes) {
    if (n.secret) {
      lost.secret ||= !!n.secret.set && !n.secret.value;
      n.secret = n.secret.value ? { value: n.secret.value } : {};
    }
    if (n.kind === 'hook') {
      lost.address ||= !!n.key;
      n.key = '';
    }
  }
  return lost;
}
