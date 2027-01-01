// XRules: the help of a node's dialog, shown on demand (xdialog.js): one table by kind, plain data and no DOM, so that
// tools\xrules-check.mjs reads it in Node, checks each number against the service and each link against the documentation.
// A kind with nothing to say beyond its one line has no entry and no "?".
//
// An entry has `doc` (a heading of site\src\content\docs\guide\xrules.md) and any of `does(node)`, `use(node, ctx)`,
// `values(node, ctx)`, `wiring(node, ctx)` and `limits(node)`, each a list of blocks; `ctx.address` is the address of a
// stored "HTTP request arrives" node, else ''. A block: { p }, { quiet }, { h }, { ul: [rich] }, { kv: [[term, rich]] },
// { snip } (text with a button that copies it), { code } (text without one), { marked: [string | { name, text }] },
// { gets: [[name, value or null]] }, { pair: [left blocks, right blocks] }, { lim }. A rich text is a string with `code`
// and **strong** marks, or a list of such strings and { code } for what somebody typed.
import { pathOk, HEALTH_MOST, SPEAKERS_AT_MOST } from './xcheck.js';

/** Every number of the help, each with what it mirrors in the service. */
export const N = {
  picks: 8, // xhttp.rs PICKS_AT_MOST
  pickName: 24, // xhttp.rs PICK_NAME_AT_MOST
  picked: 200, // xhttp.rs PICKED_AT_MOST
  path: 200, // xhttp.rs PATH_AT_MOST
  steps: 16, // xhttp.rs STEPS_AT_MOST
  field: 100, // xhttp.rs FIELD_AT_MOST
  headers: 10, // xhttp.rs HEADERS_AT_MOST
  sentKb: 8, // xhttp.rs BODY_AT_MOST
  sendSeconds: 10, // xhttp.rs SEND_WITHIN
  hookKb: 64, // api.rs UNKNOWN_BODY_AT_MOST
  fromOne: 120, // api\xrules.rs CALLS_FROM_ONE
  toOne: 120, // api\xrules.rs CALLS_TO_ONE
  acts: 60, // xrules.rs ACTS_AT_MOST
  waiting: 100, // xrules.rs WAITING_AT_MOST
  conditions: 4, // xrules.rs CONDITIONS_AT_MOST
  certificateDays: 365, // xrules.rs CERTIFICATE_DAYS_MOST
  joined: 8, // xrules.rs JOINED_AT_MOST
  timeEvery: 1440, // xrules.rs (tidy_node, Time)
  timeSecondsLeast: 3, // xrules.rs (tidy_node, Time)
  timeSecondsMost: 59, // xrules.rs (tidy_node, Time)
  within: 3600, // xrules.rs (tidy_node, All and Order)
  once: 86400, // xrules.rs (tidy_node, Once)
  wait: 3600, // xrules.rs (tidy_node, Wait)
  quiet: 86400, // xrules.rs (tidy_node, Quiet)
  around: 3600, // xrules.rs (tidy_node, Bookmark)
  recordFor: 86400, // xrules.rs (tidy_node, Record)
  modbusEvery: 3600, // xmodbus.rs (Register)
  mqttStale: 10080, // xmqtt.rs (Topic)
  snmpEvery: 3600, // xsnmp.rs
  devicePoints: 500, // points.rs CONNECTOR_POINTS_AT_MOST
  connectors: 32, // connectors.rs AT_MOST_OF_A_KIND
  mqttTopic: 300, // xmqtt.rs TOPIC_AT_MOST
  mqttPacketKb: 128, // xmqtt.rs PACKET_AT_MOST
  listened: 200, // xengine.rs LISTENED_AT_MOST
  wallCameras: 16, // wall.rs CAMERAS_AT_MOST
  wallSources: 64, // wall.rs SOURCES_AT_MOST
  wallCell: 64, // wall.rs (check of `cell`)
  forLeast: 5, // wall.rs FOR_LEAST
  forMost: 86400, // wall.rs FOR_MOST
  shownEvery: 2, // wall.rs ONCE_PER
  metaWhere: 4, // xmeta.rs WHERE_AT_MOST
  metaPath: 300, // xmeta.rs PATH_AT_MOST
  metaSteps: 16, // xmeta.rs STEPS_AT_MOST
  metaValue: 200, // xmeta.rs VALUE_AT_MOST
  metaGapMs: 5000, // xmeta.rs GAP_MS
  metaTopic: 300, // xmeta.rs TOPIC_AT_MOST
  metaDevices: 32, // xengine.rs FOLLOWED_AT_MOST
  points: 500, // points.rs POINTS_AT_MOST
  text: 200, // points.rs TEXT_MOST
  recipients: 20, // xmail.rs TO_AT_MOST
  subject: 200, // xmail.rs SUBJECT_AT_MOST
  pictures: 4, // xmail.rs CAMERAS_AT_MOST
  mailsAnHour: 1000, // connectors.rs PER_HOUR_AT_MOST
};

const SIGN_SAYS = {
  none: 'Whoever knows the address can start the rule: hand it out like a password.',
  basic: 'The caller sends the user name and password with Basic authentication (curl: `-u`).',
  digest: 'The caller answers a Digest challenge, MD5 or SHA-256 (curl: `--digest -u`). Many devices offer this.',
  bearer: 'The caller sends the header `Authorization: Bearer <token>`.',
  apikey: 'The caller sends the key in the header named here.',
  query: 'The caller adds the key to the address under the parameter named here. This key is never picked as a value.',
};

// ---------- the example of a request

/** The steps of a JSON path (xhttp.rs `steps`), or null where the service would not read it. */
function steps(path) {
  return pathOk(path) ? [...path.matchAll(/\[(\d+)\]|[^.[\]]+/g)].map((m) => (m[1] === undefined ? m[0] : Number(m[1]))) : null;
}
const SAMPLES = [21.5, 'open', true, 3, 'b7', 42, 'on', 7];
const FIELD_SAMPLES = ['on', '1', 'open'];
const TEXT_SAMPLE = 'Door 2 is open';

/** A JSON body that has something at every JSON path of the picks, or undefined where there is none. */
export function sample(picks = []) {
  let root;
  picks.filter((p) => p.from === 'json').forEach((p, i) => {
    const way = steps(p.path);
    if (!way || way.some((x) => typeof x === 'number' && x > 4)) return; // a long list is no example
    // Objects without a prototype: a path such as `__proto__` is a name like any other.
    const fresh = (next) => (typeof next === 'number' ? [] : Object.create(null));
    root ??= fresh(way[0]);
    let at = root;
    way.forEach((key, n) => {
      if (at === null || typeof at !== 'object') return;
      if (typeof key === 'number') while (Array.isArray(at) && at.length < key) at.push(Object.create(null));
      if (n === way.length - 1) at[key] = SAMPLES[i % SAMPLES.length];
      else { at[key] ??= fresh(way[n + 1]); at = at[key]; }
    });
  });
  return root;
}

/** The sample body with what is picked marked: strings, and { name, text } for a picked place. */
export function marked(value, picks) {
  const at = new Map();
  for (const p of picks) { const way = p.from === 'json' && steps(p.path); if (way) at.set(JSON.stringify(way), p.name || '?'); }
  const out = [];
  const walk = (v, path, pad) => {
    if (v !== null && typeof v === 'object') {
      const list = Array.isArray(v);
      const keys = Object.keys(v);
      out.push(list ? '[' : '{');
      keys.forEach((k, i) => {
        out.push(`${i ? ',' : ''}\n${pad}  ${list ? '' : `${JSON.stringify(k)}: `}`);
        walk(v[k], [...path, list ? Number(k) : k], `${pad}  `);
      });
      out.push(`${keys.length ? `\n${pad}` : ''}${list ? ']' : '}'}`);
      return;
    }
    const name = at.get(JSON.stringify(path));
    out.push(name ? { name, text: JSON.stringify(v) } : JSON.stringify(v));
  };
  walk(value, [], '');
  return out;
}

const fieldPicks = (picks) => picks.filter((p) => p.from === 'field' && p.path);
const fieldQuery = (picks) => fieldPicks(picks).map((p, i) => `${encodeURIComponent(p.path)}=${FIELD_SAMPLES[i % FIELD_SAMPLES.length]}`);

/** The address as a caller writes it, with the parameters the values are taken from and, for that sign-in, the key. */
export function callUrl(node, address) {
  const query = fieldQuery(node.picks || []);
  if (node.auth === 'query') query.push(`${encodeURIComponent(node.name || 'key')}=YOUR-KEY`);
  return address + (query.length ? `?${query.join('&')}` : '');
}

const quote = (t) => `'${String(t).replace(/'/g, `'\\''`)}'`; // for a POSIX shell

/** The `curl` line for the node as the form has it: placeholders for the sign-in, never a secret. */
export function curl(node, address) {
  const args = [];
  const user = node.user || 'USER';
  if (node.auth === 'basic') args.push(`-u ${quote(`${user}:PASSWORD`)}`);
  if (node.auth === 'digest') args.push(`--digest -u ${quote(`${user}:PASSWORD`)}`);
  if (node.auth === 'bearer') args.push(`-H ${quote('Authorization: Bearer YOUR-TOKEN')}`);
  if (node.auth === 'apikey') args.push(`-H ${quote(`${node.name || 'X-Api-Key'}: YOUR-KEY`)}`);
  const picks = node.picks || [];
  const body = sample(picks);
  if (body !== undefined) args.push(`-H ${quote('Content-Type: application/json')}`, `-d ${quote(JSON.stringify(body))}`);
  else if (picks.some((p) => p.from === 'text')) args.push(`-d ${quote(TEXT_SAMPLE)}`);
  return `curl -X POST ${quote(callUrl(node, address))}${args.map((a) => ` \\\n  ${a}`).join('')}`;
}

/** What the rule has of that call: [name, value or null where it is missing]. */
export function gets(node) {
  const picks = node.picks || [];
  const body = sample(picks);
  const fields = fieldPicks(picks);
  return picks.map((p) => {
    let v;
    if (p.from === 'text') v = body === undefined ? TEXT_SAMPLE : JSON.stringify(body);
    else if (p.from === 'field') { const i = fields.findIndex((x) => x.path === p.path); v = i < 0 ? undefined : FIELD_SAMPLES[i % FIELD_SAMPLES.length]; }
    else v = (steps(p.path) || [null]).reduce((at, k) => (at !== null && typeof at === 'object' ? at[k] : undefined), body);
    return [p.name || '?', ['string', 'number', 'boolean'].includes(typeof v) ? String(v) : null];
  });
}

// ---------- MQTT

const MQTT_PICKS = [{ name: 'state', from: 'json', path: 'state' }, { name: 'room', from: 'topic', path: '2' }];

/**
 * A message that `node` could get, and what the rule then has of it: { topic, body (text), gets: [[name, value or
 * null]] }. Its own values where it has some, else an example.
 */
export function message(node) {
  const picks = node.picks?.length ? node.picks : MQTT_PICKS;
  const topic = (node.topic || 'site/+/door').split('/').map((l) => (l === '+' || l === '#' ? 'a1' : l)).join('/');
  const json = sample(picks);
  const body = json === undefined ? TEXT_SAMPLE : JSON.stringify(json);
  const rows = picks.map((p) => {
    let v;
    if (p.from === 'text') v = body;
    else if (p.from === 'topic') v = p.path ? topic.split('/')[Number(p.path) - 1] : topic;
    else v = (steps(p.path) || [null]).reduce((at, k) => (at !== null && typeof at === 'object' ? at[k] : undefined), json);
    return [p.name || '?', ['string', 'number', 'boolean'].includes(typeof v) ? String(v) : null];
  });
  return { topic, body, gets: rows };
}

// ---------- the table

const HOOK_LIMITS = () => `Up to ${N.picks} values, each one line of ${N.picked} characters · body up to ${N.hookKb} KB · ${N.fromOne} requests a minute from one computer and ${N.toOne} to one address · a rule acts ${N.acts} times a minute, then pauses for a minute.`;

export const HELP = {
  hook: {
    doc: 'a-request-starts-a-rule',
    does: () => [
      { p: 'Another program or a device calls this node’s address, with **GET or POST**, and the rule starts. It gets the answer `204` at once, which says nothing about the rule.' },
      { quiet: '`401` the sign-in is wrong or missing · `404` the address is unknown or the rule is off · `429` too many requests.' },
      { quiet: 'The rule must be saved and on. The address begins as the one you opened this page with: the caller must be able to reach that name.' },
    ],
    use: (node, { address }) => [
      { h: 'How to call it' },
      ...(!address ? [{ quiet: 'The address is made when the rule is saved.' }] : [
        { snip: curl(node, address) },
        ...(!node.auth || node.auth === 'none' || node.auth === 'query' ? [{ quiet: 'Or with GET, as a plain address. A GET sends no body, so values from a JSON path or the whole body are missing then.' }, { snip: callUrl(node, address) }] : []),
      ]),
      { quiet: SIGN_SAYS[node.auth || 'none'] || '' },
      { quiet: 'Written for a Linux or macOS shell. With the certificate the service made itself, add `-k` or give the caller that certificate.' },
    ],
    values: (node) => {
      const picks = node.picks || [];
      const body = sample(picks);
      const first = picks.find((p) => p.name)?.name || 'temp';
      return [
        { h: 'Values: take something out of the request' },
        { p: 'Each value has a name and a place it is taken from.' },
        { kv: [
          ['JSON path', `a place in a JSON body, whatever its content type: names joined by dots, \`[0]\` for the first of a list, up to ${N.steps} steps`],
          ['Field', 'a parameter of the address, else a field of a form body'],
          ['Whole body', 'all the text'],
        ] },
        ...(!picks.length ? [] : body === undefined ? [{ quiet: 'The rule then has' }, { gets: gets(node) }]
          : [{ pair: [[{ quiet: 'This arrives' }, { marked: marked(body, picks) }], [{ quiet: 'The rule then has' }, { gets: gets(node) }]] }]),
        { p: [`A name is a letter, then letters, digits and \`_\`, at most ${N.pickName}. Write `, { code: `{${first}}` }, ' where a text takes places: the address, headers or body of “Send an HTTP request”, a bookmark’s headline, the text a data point is set to. “Compare” and “Change a data point” can take the value directly.'] },
        { quiet: 'Text, numbers, true and false are values; an object, a list or null is missing. An action that names a missing value is not carried out, and the run log says so. “Test” has no values.' },
      ];
    },
    limits: () => [{ lim: HOOK_LIMITS() }],
  },
  http: {
    doc: 'a-rule-sends-a-request',
    does: () => [{ p: 'Sends a **GET or POST** to an `http` or `https` address when the rule reaches it.' }],
    use: () => [
      { h: 'What it sends' },
      { p: 'In the address, the headers and the body these are filled in: `{rule}`, `{time}`, `{event}`, `{source}`, `{eventId}`, `{sourceId}`, `{sourceType}`, the names of picked values and `{point:Name}` for a data point. The server’s name in the address is written out.' },
      { p: `A request is sent once and has ${N.sendSeconds} seconds. A redirect is not followed. An answer of 200 to 299 counts as done, any other as failed with its number, in the run log.` },
      { quiet: 'A password, token or key is stored encrypted and never shown again. It is typed again when the address is changed to another server, when the sign-in is changed and when “Allow untrusted certificate” is switched on. That switch is for a device that signs its own certificate.' },
      { quiet: 'Headers, address and body are no place for secrets: every administrator can read them.' },
    ],
    limits: () => [{ lim: `Up to ${N.headers} headers · a body up to ${N.sentKb} KB.` }],
  },
  changed: {
    doc: 'data-points',
    does: () => [{ p: 'Starts when a **data point** changes: by a rule, by hand or told by its connector. A value of a Modbus device, of an MQTT topic, of a node of an OPC UA server or of an SNMP device is a data point of its connector.' }],
    use: (node) => [
      { ul: ['A number or a text is waited for to change, a switch also to go on or off.', 'A data point of a connector can also be waited for to be no longer current, or current again.'] },
      { p: ['The new value goes by the name in **Value name**: write ', { code: `{${node.name || 'value'}}` }, ' in a text or ask about it in “Compare”.'] },
      { quiet: 'The first value after the service starts or a connector is edited is no change.' },
    ],
    limits: () => [{ lim: `A rule acts ${N.acts} times a minute, all nodes together · up to ${N.devicePoints} data points of Modbus, MQTT, OPC UA and SNMP connectors together · a Modbus one is read every 1 to ${N.modbusEvery} s, an SNMP one every 1 to ${N.snmpEvery} s · an MQTT one can be old after up to ${N.mqttStale} minutes without a message · ${N.connectors} connectors of each kind.` }],
  },
  mqtt: {
    doc: 'mqtt',
    does: () => [
      { p: 'Listens to a topic of an **MQTT broker** and starts the rule at each message that comes on it. The connector is set up once under XRules, Connectors.' },
      { quiet: 'A message the broker kept (**retained**) starts nothing: it comes at every connect and says how it was, not that something happened.' },
      { quiet: 'For a value to show, compare and wait for, make a **data point** of the connector. This node is for a message that is an event, or for topics with `+` and `#`.' },
    ],
    use: () => [
      { h: 'Which topic' },
      { kv: [
        ['`site/a1/door`', 'exactly this topic'],
        ['`site/+/door`', '`+` stands for one level'],
        ['`site/#`', '`#`, only at the end, stands for the level above and all below'],
      ] },
    ],
    values: (node) => {
      const it = message(node);
      return [
        { h: 'Values: take something out of the message' },
        { kv: [['JSON path', `a place in a JSON message: names joined by dots, \`[0]\` for the first of a list, up to ${N.steps} steps`], ['Whole message', 'all the text'], ['Topic level', 'a level of the topic by its number, from 1; empty is the whole topic']] },
        { pair: [[{ quiet: 'This arrives' }, { code: `${it.topic}\n${it.body}` }], [{ quiet: 'The rule then has' }, { gets: it.gets }]] },
        { quiet: 'Text, numbers, true and false are values; an object, a list or null is missing, as is all of a message that is no text. “Test” has no values.' },
      ];
    },
    wiring: () => [{ h: 'Good to know' }, { ul: ['With QoS 1 a message may come twice.', 'What is sent while the service is not connected to the broker is not seen later.'] }],
    limits: () => [{ lim: `A topic up to ${N.mqttTopic} characters · a message with its topic up to ${N.mqttPacketKb} KB · up to ${N.picks} values of ${N.picked} characters · ${N.listened} such nodes in rules that are on, ${N.connectors} MQTT connectors · a rule acts ${N.acts} times a minute.` }],
  },
  snmpTrap: {
    doc: 'a-trap-arrives',
    does: () => [
      { p: 'Starts when a device sends an **SNMP trap**: a message it sends by itself when something happens, such as a UPS that goes on battery, a switch port that goes down or a fault it reports.' },
      { quiet: 'For a value to show, compare and wait for, make a **data point** of the connector. Informs are not answered and start nothing.' },
    ],
    use: () => [
      { h: 'What the device and this computer need' },
      { ul: ['Set the device to send its traps to this computer, at the port of the connector (usually 162), with the community of the connector.', 'The firewall of this computer must let that UDP port in.', 'Where Windows’ own “SNMP Trap” service runs, it holds port 162: stop it, or take another port.'] },
      { quiet: 'Versions 1 and 2c send the community in clear: whoever is on the way can read it and send a trap of their own.' },
    ],
    values: (node) => {
      const name = (node.picks || []).find((p) => p.name)?.name || 'port';
      return [
        { h: 'Values: take something out of the trap' },
        { p: 'Each value has a name and an OID. It takes the first variable of the trap whose OID is that one or lies under it, as text.' },
        { p: ['Write ', { code: `{${name}}` }, ' where a text takes places, or ask about it in “Compare”. `{event}` is the OID of the trap, `{source}` the name of the connector.'] },
        { quiet: 'A variable the trap does not have is missing. “Test” has no values.' },
      ];
    },
    limits: () => [{ lim: `Up to ${N.picks} values · ${N.connectors} SNMP connectors · a rule acts ${N.acts} times a minute.` }],
  },
  mqttSend: {
    doc: 'mqtt',
    does: () => [{ p: 'Sends a message to a topic of an **MQTT broker** when the rule reaches it.' }],
    use: () => [
      { h: 'What it sends' },
      { p: 'In the topic and the message these are filled in: `{rule}`, `{time}`, `{event}`, `{source}`, `{eventId}`, `{sourceId}`, `{sourceType}`, the names of picked values and `{point:Name}` for a data point. A value filled into the topic never adds a level: `/`, `+` and `#` in it become `_`.' },
      { p: `The message is sent once, with ${N.sendSeconds} seconds for it. The run log says “Sent”, or with QoS 1 “Sent and confirmed”. It is not kept to be sent later while the broker cannot be reached.` },
      { quiet: '**Retain**: the broker keeps the last message of the topic and gives it to whoever subscribes. An empty message that is kept clears it.' },
      { quiet: 'With QoS 1 the other side may get a message twice. A rule that sends to a topic it listens for would never end: it is not saved.' },
    ],
    limits: () => [{ lim: `A topic up to ${N.mqttTopic} characters · a message up to ${N.sentKb} KB · ${N.connectors} MQTT connectors · a rule acts ${N.acts} times a minute.` }],
  },
  email: {
    doc: 'email',
    does: () => [{ p: 'Sends an **email** when the rule reaches it. The mail server is set up once as a connector under XRules, Connectors.' }],
    use: () => [
      { h: 'What it sends' },
      { p: 'In the subject and the text these are filled in: `{rule}`, `{time}`, `{event}`, `{source}`, `{eventId}`, `{sourceId}`, `{sourceType}`, the names of picked values and `{point:Name}` for a data point. A recipient takes none.' },
      { p: '**Pictures** are the live pictures of the cameras, taken when the action runs: a “Wait” before it delays them. A camera with a privacy mask gives none. The email is sent without a picture that could not be had, and says why.' },
      { quiet: '**Event camera** also works for a metadata device, by the camera it is related to.' },
      { quiet: 'An email is never sent twice by itself.' },
    ],
    wiring: () => [{ h: 'Good to know' }, { ul: ['Put **Once in** before it, so that a busy event does not fill a mailbox.'] }],
    limits: () => [{ lim: `Up to ${N.recipients} recipients and ${N.pictures} pictures · a subject up to ${N.subject} characters · a text up to ${N.sentKb} KB · a connector sends at most the emails an hour set on it, up to ${N.mailsAnHour} · a rule acts ${N.acts} times a minute.` }],
  },
  metadata: {
    doc: 'metadata-arrives',
    does: () => [{ p: 'Follows a **metadata device** live and starts the rule when a packet it sends matches: an object or an event, with the conditions you set. It needs no recording.' }],
    use: () => [
      { h: 'Choose what to match' },
      { p: '**Pick from recordings…** shows what the device sent in the last days. Press a value to take it, or to ask that it is so. The pick icon of a line fills that line alone.' },
      { quiet: 'The device sends only while a rule of Milestone starts its feed.' },
    ],
    values: (node) => {
      const name = (node.picks || []).find((p) => p.name)?.name || 'plate';
      return [
        { h: 'Use a value' },
        { p: ['A value goes by its name: write ', { code: `{${name}}` }, ' in a text, ask in “Compare” about it, or keep it with “Change a data point”.'] },
        { quiet: 'Picked values stand in the run log. “Test” has no values.' },
      ];
    },
    wiring: () => [{ h: 'When it starts' }, { kv: [
      ['When it begins', `at a match when the last one was more than ${N.metaGapMs / 1000} s ago`],
      ['When a value changes', 'when the picked values are not those of the last match; the first after a start or a save is no change'],
      ['At every match', 'each packet that matches'],
    ] }],
    limits: () => [{ lim: `Up to ${N.metaWhere} conditions and ${N.picks} values · a path up to ${N.metaPath} characters and ${N.metaSteps} steps, a condition’s value ${N.metaValue} · ${N.metaDevices} different devices in rules that are on · a rule acts ${N.acts} times a minute.` }],
  },
  health: {
    doc: 'system-health',
    does: () => [
      { p: 'Watches the system and starts the rule when a problem begins, when it is over, or both:' },
      { ul: ['**A recording server does not answer**, for the minutes you set.', '**A camera has a problem**, as the system status says, for those minutes.', '**A storage has a problem**: a recording storage or archive is not available or has less free space than you set.', '**Recordings are kept too short**: a camera’s recordings are deleted before their time.', '**No new recordings**: an enabled camera has none newer than the hours you set.'] },
    ],
    values: () => [
      { h: 'What a run carries' },
      { kv: [
        ['`{state}`', '`problem` or `ok`'],
        ['`{count}`', 'how many items the run is about'],
        ['`{names}`', 'their names, the first 20 of them; `{source}` is the same text'],
        ['`{first}`', 'the first of those names'],
      ] },
      { p: '`{event}` is a sentence such as “Camera has a problem”, or “40 cameras have a problem”.' },
      { p: 'Example: “Send an email” with the subject `{event}: {names}`, behind “Once in”.' },
    ],
    wiring: () => [{ h: 'Good to know' }, { ul: [
      'Many items found in one reading are one run with the list.',
      'What is wrong already when the rule is switched on starts nothing, and its end neither.',
      'Cameras of a recording server that does not answer are not reported: watch the recording server for that.',
      'The two checks of recordings read every camera about once an hour.',
    ] }],
    limits: () => [{ lim: `Up to ${HEALTH_MOST.sources} sources · 1 to ${HEALTH_MOST.for} minutes · free space 1 to ${HEALTH_MOST.below} % · 1 to ${HEALTH_MOST.days} days · 1 to ${HEALTH_MOST.hours} hours · a rule acts ${N.acts} times a minute.` }],
  },
  only: {
    doc: 'events-and-conditions',
    does: () => [{ p: 'Lets an event through **while every condition is true**. Otherwise nothing after it runs, and the run log names the condition that stopped it.' }],
    wiring: () => [
      { h: 'How it is wired' },
      { ul: ['The **event** comes in from above.', 'A **condition** is a “Schedule”, a “Compare a data point” or “A certificate ends”. Add one with **+ condition** beside this node, and double click it to set it.'] },
      { h: 'Good to know' },
      { ul: ['A condition starts nothing: it is only looked at when an event arrives.', 'Two conditions mean both. For either one, give each its own “Only if” and join the two with “Any of”.', 'There is no “otherwise” output: add a second “Only if” with the opposite condition.', 'After a “Wait” the conditions are looked at when the wait is over.'] },
      { p: 'Example: “Motion started” → “Only if” 22:00 to 06:00 → “Add a bookmark”.' },
    ],
    limits: () => [{ lim: `Up to ${N.conditions} conditions.` }],
  },
  compare: {
    doc: 'the-nodes',
    does: () => [{ p: 'A **condition**: true while a data point is as said, or while a value the event picked is. It starts nothing and goes into an “Only if”.' }],
    use: (node) => [
      { ul: ['A number: above, below, equal to, at least or at most.', 'On or off: is on or is off.', 'A text: is exactly it.', 'A picked value can also be asked whether it is **missing**. A number is written with a decimal point; on is `on`, `true` or `1`, off is `off`, `false` or `0`.'] },
      ...(node.pick !== undefined ? [{ quiet: 'A “Test” by hand of “Data point changes” has the value of the point, and one of “System health” what counts right now. Other tests have no values, so a condition on a picked value finds it missing.' }] : []),
    ],
    limits: () => [{ lim: `A text of up to ${N.text} characters.` }],
  },
  point: {
    doc: 'data-points',
    does: () => [{ p: 'Changes a data point: counts a number up or down or sets it, switches an on/off point, or sets a text. A value of a Modbus device is a data point of its connector, and one that may be written is written to the device. A value of an MQTT topic with a **Send to** topic is sent there. A node of an OPC UA server that rules may write is written to the server, and a value of an SNMP device that rules may write is written to the device, such as a switch port to be turned off.' }],
    use: () => [
      { ul: ['**Set** takes what is written here, or a value the event picked.', 'A position is set as a whole: latitude and longitude each take a number, a picked value or a number data point.', 'A picked value must suit the data point: a number for a number, `on`, `true`, `1`, `off`, `false` or `0` for a switch. Else the action is not carried out, and the run log says so.'] },
      { quiet: 'Data points are kept by the service. A rule’s “Compare” asks about them, and you can show one on a dashboard or a map.' },
    ],
    limits: () => [{ lim: `Up to ${N.points} data points · a text of up to ${N.text} characters.` }],
  },
  all: {
    doc: 'the-nodes',
    does: (node) => [{ p: `Goes on once **every** wired event has come within **${node.within ?? 10} s**, then starts over.` }],
    wiring: () => [{ h: 'How it is wired' }, { p: 'Wire two or more events into it, each to its own input. It takes the order they come in as it is.' }, { p: 'Example: “Door opened” and “Motion started” within 10 s → “Add a bookmark”.' }, { quiet: 'A rule then has the picked values of the event that completed it.' }],
    limits: () => [{ lim: `Up to ${N.joined} inputs · 1 to ${N.within} s.` }],
  },
  any: {
    doc: 'the-nodes',
    does: () => [{ p: 'Goes on at **each** of the wired events.' }],
    wiring: () => [{ h: 'How it is wired' }, { p: 'Wire the events into it, then wire it on to what should happen for any of them.' }, { p: 'Example: an event of Milestone and a “Button” both into “Any of”, to try a rule by hand.' }],
    limits: () => [{ lim: `Up to ${N.joined} inputs.` }],
  },
  order: {
    doc: 'the-nodes',
    does: (node) => [{ p: `Goes on when the wired events come **one after the other**, from the left input to the right, within **${node.within ?? 10} s**. One out of order, or too late, starts it over.` }],
    wiring: () => [{ h: 'How it is wired' }, { p: 'The inputs are numbered: 1 is the first event.' }, { p: 'Example: 1 “Gate opened”, 2 “Car detected” within 10 s → “Add a bookmark”.' }, { quiet: 'A rule then has the picked values of the event that completed it.' }],
    limits: () => [{ lim: `Up to ${N.joined} inputs · 1 to ${N.within} s.` }],
  },
  once: {
    doc: 'the-nodes',
    does: (node) => [{ p: `Lets one event through, then lets none through for **${node.in ?? 30} s**.` }],
    wiring: () => [{ h: 'How it is wired' }, { p: 'One event in from above, on to what should not happen too often.' }, { p: 'Example: “Motion started” → “Once in” 30 s → “Add a bookmark” makes one bookmark for a run of motion.' }],
    limits: () => [{ lim: `1 to ${N.once} s.` }],
  },
  wait: {
    doc: 'the-nodes',
    does: (node) => [{ p: `Holds the event for **${node.for ?? 5} s**, then passes it on with its values.` }],
    wiring: () => [{ h: 'Good to know' }, { ul: ['Each event waits on its own; a new one does not restart the time. For that take “Quiet for”.', 'An “Only if” after it looks at its conditions when the time is over, so “wait 60 s, only if the door is still open” works.', 'Saving the rule or restarting the service forgets what is waiting.'] }],
    limits: () => [{ lim: `1 to ${N.wait} s · up to ${N.waiting} events wait at once in a rule.` }],
  },
  quiet: {
    doc: 'the-nodes',
    does: (node) => [{ p: `Holds the event until no other came for **${node.for ?? 30} s**, then passes the last one on with its values. Every new event starts the time over (a debounce).` }],
    wiring: () => [{ h: 'How it is wired' }, { p: 'Example: “Motion started” and “Motion stopped” into “Any of” → “Quiet for” 60 s → “Switch an output” off turns the light off a minute after the last motion.' }, { ul: ['While events keep coming in less than this time, nothing goes on.', 'For one at once and then none for a while take “Once in”.', 'Saving the rule or restarting the service forgets what is waiting.'] }],
    limits: () => [{ lim: `1 to ${N.quiet} s.` }],
  },
  schedule: {
    doc: 'events-and-conditions',
    does: () => [{ p: 'A **condition**: true between two times of day, on the chosen days. It starts nothing and goes into an “Only if”.' }],
    wiring: () => [{ ul: ['A time that passes midnight belongs to the day it begins on: Friday 22:00 to 06:00 lasts into Saturday morning.', 'No day chosen means every day.', 'The same time twice is the whole day.'] }],
  },
  certificates: {
    doc: 'events-and-conditions',
    does: (node) => [{ p: `A **condition**: true while a certificate of the system ends within **${node.within ?? 30} days**, is over or cannot be read. It starts nothing and goes into an “Only if”.` }],
    use: () => [
      { p: 'It looks at the addresses of **Certificate Status** on the Overview, not at OpenXClient’s own certificate. An address without encryption does not count.' },
      { p: 'It hands on `{certificates}`, a line for each address it goes on for, and `{certificateDays}`, the least days left (0 or less when one is over, `unknown` when none of them could be read).' },
      { quiet: 'The service reads the certificates once an hour while a rule that is on has this node. Until the first reading the condition is not known.' },
    ],
    limits: () => [{ lim: `1 to ${N.certificateDays} days.` }],
  },
  time: {
    doc: 'the-nodes',
    does: () => [{ p: 'Starts the rule by the clock of the server: every so many seconds or minutes, or at a time of day.' }],
    use: (node) => [{ p: node.at ? 'No day chosen means every day.' : node.seconds ? 'The seconds are counted from when the rule is saved or switched on, and from each start of the service.' : 'The minutes are counted from midnight: every 15 min starts at :00, :15, :30 and :45.' }, { quiet: 'A time that passes while the service is not running is not made up.' }],
    limits: () => [{ lim: `Every ${N.timeSecondsLeast} to ${N.timeSecondsMost} s or 1 to ${N.timeEvery} min · a rule acts ${N.acts} times a minute, then pauses for a minute.` }],
  },
  event: {
    doc: 'the-nodes',
    does: () => [{ p: 'Starts when Milestone reports the chosen event, from any source or from the chosen ones.' }],
    use: () => [{ p: 'The events that come in are listed in the log below the canvas. Press one, then **Use in a rule**, to add a node for that event and source.' }],
    limits: () => [{ lim: `Up to ${N.wallSources} sources.` }],
  },
  button: {
    doc: 'the-nodes',
    does: () => [{ p: 'Starts the rule when you press **Press** on it, here or on the canvas.' }],
    use: () => [{ p: 'The rule must be saved and on: a press is a real run. In texts `{event}` is “Button” and `{source}` the name of the node.' }, { p: 'Wire it beside an event into an “Any of” to try the rule by hand.' }],
    limits: () => [{ lim: `A press counts among the ${N.acts} runs a minute of the rule.` }],
  },
  wall: {
    doc: 'the-nodes',
    does: () => [{ p: 'Shows cameras, a view or nothing in the Viewing mode of the chosen users and user groups.' }],
    use: () => [
      { ul: ['**Cameras** with **Into cell** go into that cell and the ones after it; a grid with too few cells grows.', '**Nothing** is an empty grid; **What showed before** takes the wall’s tab away.', 'Without **For** it stays until something else is shown.'] },
      { quiet: `Everybody named with OpenXClient open sees it, with the pictures their own rights allow. It is shown at most once in ${N.shownEvery} seconds.` },
    ],
    limits: () => [{ lim: `Up to ${N.wallCameras} cameras · cell 1 to ${N.wallCell} · For ${N.forLeast} to ${N.forMost} s.` }],
  },
  bookmark: {
    doc: 'the-nodes',
    does: () => [{ p: 'Adds a bookmark on a camera, from some seconds before the run to some seconds after it.' }],
    use: () => [{ p: 'The headline may hold places such as `{rule}` or `{time}`, and the names of picked values.' }, { quiet: 'It is made with the service account.' }],
    limits: () => [{ lim: `Before and after: 0 to ${N.around} s.` }],
  },
  record: {
    doc: 'recording-a-camera',
    does: () => [{ p: 'Starts or stops the manual recording of a camera, as the record button of a client does, or records for some seconds and stops by itself.' }],
    use: () => [
      { ul: ['**Record for a while**: a run while it records makes it last until its own time is over. The stop is sent also after a restart of the service.', '**Start recording** goes on until something stops it.', '**Stop recording** ends every manual recording of the camera, also one started by hand.'] },
      { p: 'A manual recording that is on already, started by hand or with **Start recording**, is not stopped by **Record for a while**. What Milestone’s own rules record goes on in any case.' },
      { quiet: 'The camera’s setting “Stop a manual recording after” ends it earlier when its time is shorter. It is done with the service account.' },
    ],
    limits: () => [{ lim: `For: 1 to ${N.recordFor} s.` }],
  },
  playsound: {
    doc: 'the-nodes',
    does: () => [{ p: 'Plays one of your sounds on the chosen speakers.' }],
    use: () => [{ p: 'Sounds are uploaded under **XRules**, **Sounds**.' }],
    limits: () => [{ lim: `Up to ${SPEAKERS_AT_MOST} speakers.` }],
  },
  trigger: {
    doc: 'the-nodes',
    does: () => [{ p: 'Triggers a user-defined event of Milestone.' }],
    use: () => [{ p: 'Milestone’s rules and alarm definitions that use the event act on it.' }, { quiet: 'A rule cannot trigger an event that it waits for itself. It is triggered with the service account.' }],
  },
};
