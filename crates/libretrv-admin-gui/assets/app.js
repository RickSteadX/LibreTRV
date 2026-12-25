// trv-admin-gui's page: one card per admin method, grouped in tabs, and a log of every call's
// JSON result. Everything goes through POST /api/call, which sends it to trvd's admin socket as
// trvctl would. Text from trvd is only ever put in the page as text, never as HTML.
'use strict';

const TOKEN = document.querySelector('meta[name="trv-token"]').content;
let META = null;
// The methods trvd's socket serves to this page (admin.role): every one on the admin socket, the
// moderation ones on the moderator socket; null when trvd does not say.
let ALLOWED = null;

// ----- calls -------------------------------------------------------------------------------

async function api(method, params, opts = {}) {
  const body = { method };
  if (params !== undefined) body.params = params;
  if (opts.confirmed) body.confirmed = true;
  let reply;
  try {
    const res = await fetch('/api/call', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'X-TRV-Token': TOKEN },
      body: JSON.stringify(body),
      credentials: 'same-origin',
      cache: 'no-store',
    });
    reply = await res.json();
  } catch (error) {
    reply = { ok: false, error: { category: 'network', message: String(error) } };
  }
  if (!opts.quiet) logEntry(method, params, reply);
  return reply;
}

// What the log shows of a request: no Glyph id, no chat line.
function shownParams(params) {
  if (params === undefined) return undefined;
  const copy = JSON.parse(JSON.stringify(params));
  if (copy && copy.glyph_account_id !== undefined) copy.glyph_account_id = '***';
  if (copy && copy.action && copy.action.text !== undefined) copy.action.text = '(chat line not shown)';
  if (copy && typeof copy.text === 'string') copy.text = `(${copy.text.length} characters)`;
  return copy;
}

// ----- DOM helpers -------------------------------------------------------------------------

function el(tag, attrs = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(attrs)) {
    if (value === undefined || value === null || value === false) continue;
    if (key === 'class') node.className = value;
    else if (key.startsWith('on')) node.addEventListener(key.slice(2), value);
    else if (value === true) node.setAttribute(key, '');
    else node.setAttribute(key, String(value));
  }
  for (const child of children.flat()) {
    if (child === undefined || child === null || child === false || child === '') continue;
    node.append(child instanceof Node ? child : document.createTextNode(String(child)));
  }
  return node;
}

function logEntry(method, params, reply) {
  const time = new Date().toLocaleTimeString();
  const shown = shownParams(params);
  const entry = el('div', { class: reply.ok ? 'entry' : 'entry error' },
    el('div', { class: 'head' }, el('span', { class: 'time' }, time), el('strong', {}, method),
      shown === undefined ? '' : el('span', {}, JSON.stringify(shown))));
  if (reply.ok) {
    entry.append(el('pre', {}, JSON.stringify(reply.result, null, 2)));
  } else {
    const error = reply.error || {};
    entry.append(el('div', { class: 'msg' }, `${error.category || 'error'}: ${error.message || ''}`));
  }
  const entries = document.getElementById('entries');
  entries.prepend(entry);
  while (entries.children.length > 200) entries.lastChild.remove();
}

function table(rows, columns, onPick) {
  const head = el('tr', {}, columns.map(([title]) => el('th', {}, title)));
  const body = rows.map((row) => el('tr', { class: onPick ? 'pick' : undefined, onclick: onPick ? () => onPick(row) : undefined },
    columns.map(([, cell]) => {
      const value = cell(row);
      return el('td', {}, value instanceof Node ? value : (value === undefined || value === null ? '-' : String(value)));
    })));
  return el('table', {}, el('thead', {}, head), el('tbody', {}, body));
}

// ----- context and lists -------------------------------------------------------------------

const ctx = {
  account: () => document.getElementById('ctx-account').value.trim(),
  world: () => document.getElementById('ctx-world').value.trim(),
  puppet: () => document.getElementById('ctx-puppet').value.trim(),
};

function setContext(kind, value) {
  document.getElementById(`ctx-${kind}`).value = value;
  document.querySelectorAll(`input[data-kind="${kind}"]`).forEach((input) => { input.value = value; });
}

function fillList(id, options) {
  const list = document.getElementById(id);
  list.replaceChildren(...options.map(([value, label]) => el('option', { value }, label)));
}

async function refreshLists() {
  const [accounts, worlds, puppets, mobs, status] = await Promise.all([
    api('account.list', undefined, { quiet: true }),
    api('world.list', undefined, { quiet: true }),
    api('puppet.list', undefined, { quiet: true }),
    api('mob.list', undefined, { quiet: true }),
    api('status', undefined, { quiet: true }),
  ]);
  if (accounts.ok) fillList('dl-accounts', accounts.result.map((a) => [String(a.id), a.label || '']));
  if (worlds.ok) fillList('dl-worlds', worlds.result.map((w) => [w.name, `#${w.id} ${w.kind}`]));
  if (puppets.ok) fillList('dl-puppets', puppets.result.map((p) => [String(p.id), `account #${p.account}, world #${p.world}`]));
  if (mobs.ok) fillList('dl-mobs', mobs.result.mobs.map((m) => [m, '']));
  const server = document.getElementById('server');
  if (status.ok) {
    const s = status.result;
    server.textContent = `trvd ${s.version}, up ${s.uptime_s} s, ${s.sessions.length} online`;
  } else {
    server.textContent = `trvd: ${(status.error || {}).message || 'no answer'}`;
  }
}

// ----- fields ------------------------------------------------------------------------------
//
// A field is {name, label, type, optional, value, options, help}. Its input gives a value, or
// undefined when left empty (an optional field is then left out of the params).

const REF_LISTS = { account: 'dl-accounts', world: 'dl-worlds', puppet: 'dl-puppets', mob: 'dl-mobs', prefab: 'dl-prefabs' };

// A reference: a number for digits, otherwise the text (a name).
function ref(text) {
  return /^\d+$/.test(text) ? Number(text) : text;
}

function makeField(spec) {
  const label = el('span', {}, spec.label || spec.name, spec.optional ? el('span', { class: 'opt' }, ' (optional)') : '');
  const read = buildInput(spec);
  return { node: el('label', { class: 'field', title: spec.help }, label, read.node), spec, read: read.read };
}

function options(spec) {
  const list = typeof spec.options === 'string' ? META[spec.options] : spec.options;
  return list || [];
}

function number(input, integer) {
  const text = input.value.trim();
  if (text === '') return undefined;
  const value = Number(text);
  if (!Number.isFinite(value) || (integer && !Number.isInteger(value))) throw new Error(`${input.name || 'a field'}: "${text}" is not ${integer ? 'a whole number' : 'a number'}`);
  return value;
}

function buildInput(spec) {
  const type = spec.type || 'text';
  if (type in REF_LISTS) {
    const value = spec.value !== undefined ? spec.value : (ctx[type] ? ctx[type]() : '');
    const input = el('input', { list: REF_LISTS[type], 'data-kind': type, value, placeholder: spec.placeholder || (type === 'prefab' ? 'prefab path' : 'id or name'), autocomplete: 'off' });
    return { node: input, read: () => {
      const text = input.value.trim();
      if (text === '') return undefined;
      return type === 'prefab' || type === 'mob' ? text : ref(text);
    } };
  }
  if (type === 'ref') {
    const input = el('input', { value: spec.value || '', placeholder: spec.placeholder || 'id or name', autocomplete: 'off' });
    return { node: input, read: () => (input.value.trim() === '' ? undefined : ref(input.value.trim())) };
  }
  if (type === 'text') {
    const input = el('input', { value: spec.value || '', placeholder: spec.placeholder || '', autocomplete: 'off' });
    return { node: input, read: () => (input.value.trim() === '' ? undefined : input.value.trim()) };
  }
  if (type === 'int' || type === 'float') {
    const input = el('input', { inputmode: 'decimal', value: spec.value !== undefined ? spec.value : '', placeholder: spec.placeholder || '', name: spec.name });
    return { node: input, read: () => number(input, type === 'int') };
  }
  if (type === 'bool') {
    const input = el('input', { type: 'checkbox', checked: !!spec.value });
    return { node: input, read: () => input.checked };
  }
  if (type === 'file') {
    const input = el('input', { type: 'file' });
    return { node: input, read: async () => {
      const file = input.files[0];
      return file ? { name: file.name, text: await file.text() } : undefined;
    } };
  }
  if (type === 'select') {
    const choices = options(spec);
    const select = el('select', {}, spec.optional ? el('option', { value: '' }, '(leave out)') : '',
      choices.map((choice, index) => el('option', { value: spec.indexed ? String(index) : choice, selected: choice === spec.value }, spec.indexed ? `${index} ${choice}` : choice)));
    if (spec.onchange) select.addEventListener('change', () => spec.onchange(select.value));
    return { node: select, read: () => {
      if (select.value === '') return undefined;
      return spec.indexed ? Number(select.value) : select.value;
    } };
  }
  if (type === 'vec3' || type === 'ivec3' || type === 'ivec2') {
    const axes = type === 'ivec2' ? ['x', 'z'] : ['x', 'y', 'z'];
    const inputs = axes.map((axis) => el('input', { placeholder: axis, inputmode: 'decimal', name: `${spec.name}.${axis}` }));
    const integer = type !== 'vec3';
    return { node: el('span', { class: 'row' }, inputs), read: () => {
      const values = inputs.map((input) => number(input, integer));
      if (values.every((v) => v === undefined)) return undefined;
      if (values.some((v) => v === undefined)) throw new Error(`${spec.label || spec.name}: give every coordinate or none`);
      return values;
    } };
  }
  if (type === 'stats') {
    const rows = el('div', {});
    const add = () => {
      if (rows.children.length >= META.limits.given_stats_max) return;
      const stat = el('select', {}, META.stats.map((name) => el('option', { value: name }, name)));
      const amount = el('input', { placeholder: 'amount (rolled)', inputmode: 'decimal', name: 'amount' });
      const row = el('div', { class: 'stats-row' }, stat, amount, el('button', { type: 'button', class: 'small', onclick: () => row.remove() }, 'x'));
      row.readStat = () => {
        const given = { stat: stat.value };
        const value = number(amount, false);
        if (value !== undefined) given.amount = value;
        return given;
      };
      rows.append(row);
    };
    const node = el('div', {}, rows, el('button', { type: 'button', class: 'small', onclick: add }, '+ stat'));
    return { node, read: () => {
      const stats = [...rows.children].map((row) => row.readStat());
      return stats.length ? stats : undefined;
    } };
  }
  throw new Error(`unknown field type ${type}`);
}

// ----- cards -------------------------------------------------------------------------------
//
// A card is {title, method, note, fields, build(values) -> params, confirm, after(reply, card),
// wide}. Without build, the params are the values given. A destructive method (META.destructive)
// asks first and is sent with "confirmed": true; a method that takes its own `confirm` gets it.

const NEEDS_CONFIRM_PARAM = ['world.reset', 'world.regen', 'account.reset_profile', 'account.restore', 'account.delete', 'import.skip'];

function card(spec) {
  if (ALLOWED && !ALLOWED.has(spec.method)) return '';
  const fields = (spec.fields || []).map(makeField);
  const extra = el('div', {});
  const output = el('div', {});
  const holder = { extraFields: [], output, extra };
  const destructive = META.destructive.includes(spec.method);
  const run = async () => {
    let params;
    try {
      const values = {};
      for (const field of [...fields, ...holder.extraFields]) {
        const value = await field.read();
        if (value === undefined) {
          if (!field.spec.optional) throw new Error(`${field.spec.label || field.spec.name} is needed`);
          continue;
        }
        values[field.spec.name] = value;
      }
      params = spec.build ? spec.build(values) : (Object.keys(values).length ? values : undefined);
      if (NEEDS_CONFIRM_PARAM.includes(spec.method)) params = { ...params, confirm: true };
    } catch (error) {
      logEntry(spec.method, undefined, { ok: false, error: { category: 'form', message: error.message } });
      return;
    }
    let confirmed = false;
    if (destructive || spec.confirm) {
      const isDry = (spec.method === 'import.apply' && params && params.dry_run)
        || ((spec.method === 'gear.restat' || spec.method === 'account.reclaim_names') && !(params && params.apply));
      if (!isDry) {
        const question = typeof spec.confirm === 'function' ? spec.confirm(params) : (spec.confirm || `Run ${spec.method}? It cannot be undone.`);
        if (!window.confirm(`${question}\n\n${JSON.stringify(shownParams(params))}`)) return;
        confirmed = true;
      }
    }
    const reply = await api(spec.method, params, { confirmed });
    if (spec.after) spec.after(reply, holder);
  };
  if (spec.extra) spec.extra(holder);
  return el('div', { class: spec.wide ? 'card wide' : 'card' },
    el('h3', {}, spec.title, ' ', el('span', { class: 'method' }, spec.method)),
    spec.note ? el('p', { class: 'note' }, spec.note) : '',
    fields.map((field) => field.node),
    extra,
    el('button', { type: 'button', class: destructive ? 'go danger' : 'go', onclick: run }, spec.button || 'Run'),
    output);
}

function info(title, text) {
  return el('div', { class: 'card' }, el('h3', {}, title), el('p', { class: 'note' }, text));
}

const account = (extra = {}) => ({ name: 'account', type: 'account', ...extra });
const world = (extra = {}) => ({ name: 'world', type: 'world', ...extra });
const puppet = (extra = {}) => ({ name: 'puppet', type: 'puppet', ...extra });

function show(holder, node) {
  holder.output.replaceChildren(node);
}

// ----- telemetry ---------------------------------------------------------------------------
//
// trvd's telemetry holds no player, account, address or health, so its tables show all of it.

const WINDOWS = ['1h', '24h', '7d', '30d', 'all'];
const windowField = (value = '24h') => ({ name: 'window', type: 'select', options: WINDOWS, value });

function outcomes(out) {
  return Object.entries(out || {}).map(([outcome, n]) => `${outcome} ${n}`).join(', ');
}

function callsTable(rows) {
  return table(rows, [['Conn', (r) => r.role], ['Kind', (r) => r.kind], ['Name', (r) => r.name], ['F4', (r) => r.f4],
    ['Area', (r) => r.area], ['Expects', (r) => (r.officially_answered ? `${r.expects}, official` : r.expects)],
    ['Count', (r) => r.n], ['Outcomes', (r) => outcomes(r.out)], ['Reasons', (r) => outcomes(r.reasons)], ['Last', (r) => r.last]]);
}

function issuesTable(rows) {
  return table(rows, [['Class', (r) => r.class], ['Key', (r) => r.key], ['Count', (r) => r.n], ['First', (r) => r.first], ['Last', (r) => r.last]]);
}

function summaryNode(report) {
  const s = report.summary;
  const ms = (ns) => (ns === null || ns === undefined ? '-' : `${(ns / 1e6).toFixed(2)} ms`);
  const secs = (value) => (value === null || value === undefined ? '-' : `${value} s`);
  const peaks = Object.entries(s.peak_players || {}).map(([world, peak]) => `${world} ${peak}`).join(', ');
  return el('div', {},
    el('p', { class: 'note' }, `From ${report.from || 'the first record'} to ${report.to}: ${s.runs} run(s), ${s.minutes} minutes in ${s.records} record(s).`),
    el('p', { class: 'note' }, `Sessions ${s.sessions} (length p50 ${secs(s.session_p50_s)}, p90 ${secs(s.session_p90_s)}); think p99 ${ms(s.think_p99_ns)} (worst thread ${ms(s.think_p99_worst_ns)}); crash suspects ${s.crash_suspects}; stalls ${s.stalls}; desyncs ${s.desyncs}.`),
    peaks ? el('p', { class: 'note' }, `Most players in one world: ${peaks}.`) : '',
    el('p', { class: 'note' }, `${s.unanswered} call kind(s) left unanswered; the first ${s.top_unanswered.length}, those the official server answered first:`),
    callsTable(s.top_unanswered),
    el('p', { class: 'note' }, 'Top issues:'),
    issuesTable(s.top_issues));
}

function histTable(hist) {
  return table(Object.entries(hist || {}), [['Histogram', ([name]) => name], ['Count', ([, h]) => h.count],
    ['Mean', ([, h]) => (h.count ? Math.round(h.sum / h.count) : '-')], ['Max', ([, h]) => h.max]]);
}

// One card of telemetry.report: its section, a window and `fields`, drawn by `draw`.
function telemetryCard(title, section, note, fields, draw) {
  return card({
    title, method: 'telemetry.report', note, fields: [windowField(), ...fields], wide: true,
    build: (v) => ({ section, ...v }),
    after: (reply, holder) => { if (reply.ok) show(holder, draw(reply.result)); },
  });
}

// ----- tabs --------------------------------------------------------------------------------

const TABS = {
  Server: () => [
    card({ title: 'Status', method: 'status', after: (reply, holder) => {
      if (!reply.ok) return;
      const s = reply.result;
      show(holder, el('div', {},
        el('p', { class: 'note' }, `trvd ${s.version}, profile ${s.build_profile || '-'}, roles ${s.roles.join(', ')}, up ${s.uptime_s} s`),
        table(s.sessions, [['Account', (r) => `#${r.account.id} ${r.account.label || ''}`], ['World', (r) => r.world], ['Since', (r) => r.connected_since]])));
    } }),
    card({ title: 'Audit log', method: 'audit.tail', fields: [
      { name: 'n', label: 'rows', type: 'int', value: 20 },
      { name: 'action_prefix', label: 'action prefix', optional: true, placeholder: 'e.g. world.' },
    ], after: (reply, holder) => {
      if (!reply.ok) return;
      show(holder, table(reply.result, [['When', (r) => r.ts], ['uid', (r) => r.actor_uid], ['Action', (r) => r.action], ['Target', (r) => r.target], ['Note', (r) => r.note]]));
    }, wide: true }),
    card({ title: 'Reload', method: 'server.reload', button: 'Reload', confirm: 'Read trvd.yaml and the data files again?',
      note: 'The keys that may change live take effect, the others are listed as taking a restart; the worlds made from now on run with the new data files; a patched client build is let in.' }),
    card({ title: 'World thread', method: 'server.metrics', note: 'How busy the thread that runs every world was since trvd started, and on what, and what each world sent its players. It only reads.' }),
    card({ title: 'Network', method: 'server.net', note: 'The bytes each player\'s connections moved on the wire (both ways, after deflate and framing), their rate, round trip and resent share, the totals and the budget (network.budget). It only reads.', after: (reply, holder) => {
      if (!reply.ok) return;
      const r = reply.result;
      const budget = r.budget ? `; budget ${r.budget.used} of ${r.budget.bytes} B this ${r.budget.period}, projected ${r.budget.projected} B` : '';
      const rtt = (p) => (p.rtt_ms == null ? '-' : p.rtt_ms.toFixed(0));
      const resent = (p) => (p.retransmit_percent == null ? '-' : p.retransmit_percent.toFixed(1));
      show(holder, el('div', {},
        el('p', { class: 'note' }, `since start in ${r.total.inbound} B, out ${r.total.outbound} B; ${r.day} (UTC) in ${r.today.inbound} B, out ${r.today.outbound} B${budget}`),
        table(r.players, [['Account', (p) => `#${p.account.id} ${p.account.label || ''}`], ['World', (p) => p.world], ['In B', (p) => p.bytes.inbound], ['Out B', (p) => p.bytes.outbound], ['Out B/s', (p) => p.rate.outbound], ['RTT ms', rtt], ['Resent %', resent]])));
    }, wide: true }),
    card({ title: 'Server state', method: 'server.state', note: 'The maintenance lock, the message of the day, a shutdown counting down and the open spam reports. It only reads.' }),
    card({ title: 'Announce', method: 'server.say', fields: [{ name: 'text', label: 'line' }, world({ optional: true })],
      note: 'A system line in every player\'s chat, or in one world\'s.' }),
    card({ title: 'Message of the day', method: 'server.motd', fields: [{ name: 'text', label: 'line', optional: true, help: 'empty: cleared' }],
      note: 'The line every player reads in chat at login.' }),
    card({ title: 'Maintenance lock', method: 'server.lock', fields: [{ name: 'on', label: 'locked', type: 'bool' }],
      note: 'Locked, only staff (privilege 400 or more) and admin.chat_accounts log in; everyone else reads "The servers are temporarily locked". Kept over a restart; players online stay.' }),
    card({ title: 'Shutdown', method: 'server.shutdown', fields: [{ name: 'seconds', type: 'int', optional: true, value: 300 },
      { name: 'restart', type: 'bool' }, { name: 'cancel', label: 'call a countdown off', type: 'bool' }],
      confirm: 'Count down to a stop of trvd (or call the countdown off)? Every player reads the official lines; logins lock at the last minute.',
      note: 'restart: trvd exits with status 75, which systemd\'s Restart=on-failure starts again.' }),
    card({ title: 'Backup', method: 'server.backup', note: 'A checked copy of the database while trvd runs, into store.backup_dir; the newest store.backup_keep are kept. docs/runbooks/backups.md restores one.' }),
    info('Config check', 'trvd check-config is a trvd command, not an admin method: run "trvd --config PATH check-config" on the server.'),
  ],

  Telemetry: () => [
    telemetryCard('Summary', 'summary', 'trvd\'s telemetry in short: the client calls it left unanswered, its top issues, sessions and think times. It only reads.', [], summaryNode),
    telemetryCard('Calls', 'calls', 'Every client call by kind, with its outcomes and trvd\'s reasons, and the requests the client waits on with their answers. Unanswered: no arm, no decode, not served, read and dropped, cancelled by default, or never answered.', [
      { name: 'unanswered', label: 'unanswered only', type: 'bool' },
      { name: 'all', label: 'also the calls never seen', type: 'bool' },
    ], (r) => el('div', {}, callsTable(r.calls),
      el('p', { class: 'note' }, 'Requests the client waits on:'),
      table(r.replies, [['Asked', (x) => x.ask], ['Answered', (x) => x.answered], ['Refused', (x) => x.refused], ['Late', (x) => x.late], ['Never', (x) => x.never], ['Max ms', (x) => x.ms.max]]),
      r.unseen.length ? el('pre', {}, `Never seen in the window (${r.unseen.length}):\n${r.unseen.join('\n')}`) : '')),
    telemetryCard('Issues', 'issues', 'Potential issues by class: refusals, errors, panics, pressure, desyncs, disconnects and crash risks, with their samples.', [],
      (r) => el('div', {}, issuesTable(r.issues),
        Object.entries(r.samples).map(([kind, samples]) => el('pre', {}, `${samples.length} sample(s) of ${kind}:\n${samples.map((x) => JSON.stringify(x)).join('\n')}`)))),
    telemetryCard('Usage', 'usage', 'What players use, summed across players: feature areas, abilities, acts, worlds, biomes, classes, dungeons and the Tower (player time in minutes), then the histograms.', [],
      (r) => el('div', {}, table(r.usage, [['What', (x) => x.what], ['Key', (x) => x.key], ['World', (x) => x.world],
        ['Count', (x) => (x.what.endsWith('_s') ? `${Math.floor(x.n / 60)} min` : x.n)], ['Peak', (x) => x.peak]]), histTable(r.hist))),
    card({ title: 'Export', method: 'telemetry.export', fields: [windowField('7d')], wide: true,
      note: 'All of it as one JSON document to hand on: times to the hour, runs numbered, nothing that names a player, an account or an address. trvctl telemetry export -o FILE writes it to a file.',
      after: (reply, holder) => {
        if (!reply.ok) return;
        const text = JSON.stringify(reply.result, null, 2);
        const copy = el('button', { type: 'button', class: 'small', onclick: () => navigator.clipboard.writeText(text) }, 'Copy');
        show(holder, el('div', {}, copy, el('pre', {}, text)));
      } }),
  ],

  Accounts: () => [
    card({ title: 'Accounts', method: 'account.list', after: (reply, holder) => {
      if (!reply.ok) return;
      show(holder, table(reply.result, [['Id', (r) => r.id], ['Name', (r) => r.label], ['Login', (r) => r.login || ''], ['Client id (masked)', (r) => r.masked_glyph_id], ['Allowed', (r) => r.allowed], ['Import', (r) => r.import_state]],
        (r) => setContext('account', String(r.id))));
    }, wide: true, note: 'Click a row to make it the current account.' }),
    card({ title: 'Show account', method: 'import.status', fields: [account()] }),
    card({ title: 'Privilege', method: 'account.privilege', fields: [account(), { name: 'level', type: 'select', options: 'privileges' }],
      note: 'staff (400) can open community chests; player is 100.' }),
    card({ title: 'All collections', method: 'account.collections', fields: [account(), { name: 'mode', type: 'select', options: 'collections_modes' }],
      note: 'A test switch: all owns every collectable but the recipes and the badges play earns; earned, the default, is what the game gives every player and what the account earned. Its own collectables are kept either way.' }),
    card({ title: 'Reset profile', method: 'account.reset_profile', fields: [account()],
      confirm: 'Wipe this account\'s profile? Its next login starts from the generic profile (a snapshot is kept).' }),
    card({ title: 'Profile snapshots', method: 'account.snapshots', fields: [account()], note: 'The copies the store took before an import, a reset or a restore.' }),
    card({ title: 'Restore a snapshot', method: 'account.restore', fields: [account(), { name: 'snapshot', type: 'int' }],
      confirm: 'Put this account\'s profile back as the snapshot holds it? The profile it replaces is snapshotted first. Refused while it is online.' }),
    card({ title: 'Export account', method: 'account.export', fields: [account()], note: 'Everything the store holds of the account but its login secrets, as JSON; the export is audited.' }),
    card({ title: 'Delete account', method: 'account.delete', fields: [account()],
      confirm: 'Erase this account for good? Its profile, items, logins and name go; the ledgers keep its bare id. Refused while it is online.' }),
    card({ title: 'Economy flow', method: 'economy.flow', fields: [account(), { name: 'item', type: 'prefab', optional: true }, { name: 'limit', type: 'int', optional: true }],
      note: 'The account\'s newest item and currency moves, newest first. A world\'s moves show once it saved them.' }),
    card({ title: 'Allow a Glyph account', method: 'account.allow', fields: [
      { name: 'glyph_account_id', label: 'Glyph id' }, { name: 'display_name', label: 'name', optional: true }] }),
    card({ title: 'Deny', method: 'account.deny', fields: [account()], confirm: 'Take this account off the allow-list?' }),
    card({ title: 'Pending logins', method: 'account.pending' }),
    card({ title: 'Allow pending', method: 'account.allow_pending', fields: [
      { name: 'token', label: 'pending token' }, { name: 'display_name', label: 'name', optional: true }] }),
    card({ title: 'Import: arm', method: 'import.arm', fields: [account()], note: 'Refused: this build has no import relay.' }),
    card({ title: 'Import: cancel', method: 'import.cancel', fields: [account()] }),
    card({ title: 'Import: apply', method: 'import.apply', fields: [account(),
      { name: 'mode', type: 'select', options: 'merge_modes' },
      { name: 'include_cornerstone', label: 'cornerstones', type: 'bool' },
      { name: 'dry_run', label: 'dry run', type: 'bool', value: true }] }),
    card({ title: 'Import: skip', method: 'import.skip', fields: [account()], confirm: 'Mark this account imported with an empty profile?' }),
  ],

  'Sign-up': () => [
    card({ title: 'Auth', method: 'auth.status', note: 'The auth mode (trvd.yaml auth.mode), the sign-up rules in force, the key exchange, and how many logins, waiting sign-ups and live tickets there are.' }),
    card({ title: 'Sign-up switch', method: 'auth.signup', fields: [
      { name: 'mode', type: 'select', options: ['invite', 'open', 'off'] },
      { name: 'approval', label: 'approve each sign-up', type: 'bool' }],
      note: 'A player signs up at its first login: a new login name and password in the game\'s login window, then its code in the box that opens. invite: an invite code is needed; open: anyone, no code; off: nobody, though setup codes still work. The switch is kept over trvd.yaml\'s auth.signup and auth.approval. Waiting sign-ups show under Accounts, Pending logins, as signup-<id>; Allow pending approves one.' }),
    card({ title: 'Make an invite', method: 'invite.create', fields: [
      { name: 'uses', type: 'int', value: 1 },
      { name: 'days', type: 'int', optional: true, value: 7, help: 'empty: no end' },
      { name: 'note', optional: true, placeholder: 'who it is for' },
      account({ name: 'inviter', optional: true })],
      note: 'The code is shown this once; trvd keeps only its digest. With an inviter, each account it signs up is the inviter\'s referral, counted toward its Refer-A-Friend badge once that player reaches mastery 20.' }),
    card({ title: 'Make a redeem code', method: 'redeem.create', fields: [
      { name: 'items', optional: true, placeholder: 'item/crafting/flux:500, item/...' },
      { name: 'template', label: 'or template', optional: true, placeholder: 'tome_flux' },
      { name: 'text', optional: true, placeholder: 'SpecialCampaignItem' },
      { name: 'uses', type: 'int', value: 1, help: 'players, each once' },
      { name: 'days', type: 'int', optional: true, value: 14, help: 'empty: no end' },
      { name: 'code', optional: true, placeholder: 'made when empty' },
      { name: 'note', optional: true }],
      build: (v) => ({ ...v, items: (v.items || '').split(',').map((s) => s.trim()).filter((s) => s).map((s) => { const at = s.lastIndexOf(':'); return at > 0 ? { item: s.slice(0, at), count: Number(s.slice(at + 1)) } : { item: s, count: 1 }; }) }),
      note: 'A player types /redeem and the code in chat; its claim waits in the Claims window, once a player. Listed and revoked with the invites. Shown this once.' }),
    card({ title: 'Invites, setup and redeem codes', method: 'invite.list', wide: true, after: (reply, holder) => {
      if (!reply.ok) return;
      show(holder, table(reply.result, [['Id', (r) => r.id], ['Kind', (r) => r.kind], ['Account', (r) => r.account || (r.inviter ? `by ${r.inviter}` : '')], ['Left', (r) => r.uses_left], ['Used', (r) => r.uses], ['Ends', (r) => r.expires_at || 'never'], ['Live', (r) => r.live], ['Note', (r) => r.note || '']]));
    } }),
    card({ title: 'Revoke a code', method: 'invite.revoke', fields: [{ name: 'id', type: 'int' }], confirm: 'Make this code stop working?' }),
    card({ title: 'Setup or reset code', method: 'account.setup_code', fields: [account(), { name: 'days', type: 'int', optional: true, value: 7, help: 'empty: no end' }],
      note: 'A one-use code for an existing account: a Glyph-era account\'s first login, or a forgotten password\'s reset. Its player types a login name (its own, or a new one) and a new password in the game\'s login window, then this code in the box that opens. It keeps its profile. Shown this once.' }),
    card({ title: 'Live tickets', method: 'auth.sessions', fields: [account({ optional: true })], wide: true, after: (reply, holder) => {
      if (!reply.ok) return;
      show(holder, table(reply.result, [['Id', (r) => r.id], ['Account', (r) => r.account], ['Address', (r) => r.address || '-'], ['Issued', (r) => r.issued_at], ['Expires', (r) => r.expires_at], ['First used', (r) => r.first_used_at || '-']]));
    } }),
    card({ title: 'Issue a ticket', method: 'auth.ticket', fields: [account()],
      note: 'auth.mode libre: a ticket trvd signs for the account, bound to no address, for a test client\'s -T file. It logs in as the account until it expires: keep it like a password.' }),
    card({ title: 'Revoke tickets', method: 'auth.revoke', fields: [account()], confirm: 'Revoke every ticket of this account and end its session? It logs in again with its password.' }),
  ],

  Moderation: () => [
    card({ title: 'Ban', method: 'account.ban', fields: [account(), { name: 'reason' }, { name: 'minutes', type: 'int', optional: true, help: 'empty: for good' }],
      confirm: 'Ban this account? A player online leaves at once; its logins show the official "Your account has been banned" text.' }),
    card({ title: 'Unban', method: 'account.unban', fields: [account()] }),
    card({ title: 'Mute', method: 'account.mute', fields: [account(), { name: 'reason' }, { name: 'minutes', type: 'int', optional: true, help: 'empty: for good' },
      { name: 'channel', type: 'select', options: ['say', 'world', 'global', 'club', 'whisper'], optional: true }],
      note: 'The player reads chat but its lines are refused ("allowed to listen to this channel, but not speak"); every kind of chat, or the one chosen.' }),
    card({ title: 'Unmute', method: 'account.unmute', fields: [account()] }),
    card({ title: 'Kick', method: 'session.kick', fields: [account(), { name: 'to', type: 'select', options: ['off', 'hub'] }, { name: 'line', optional: true, placeholder: 'the official kick line when empty' }],
      confirm: 'Kick this player? It reads the line, then is logged off or sent to the hub; it may come back at once.' }),
    card({ title: 'Rename', method: 'account.rename', fields: [account(), { name: 'name', optional: true, placeholder: 'empty with the next login box' },
      { name: 'next_login', label: 'player chooses at next login', type: 'bool' }],
      confirm: 'Rename this player? A player online is logged off to come back under the new name.',
      note: 'The game\'s name rules: 3 to 19 letters, digits or _, held by no other account in any letter case. With "player chooses", the name is freed and the name box opens at its next login.' }),
    card({ title: 'Reclaim unused names', method: 'account.reclaim_names', fields: [{ name: 'days', type: 'int', value: 365 },
      { name: 'apply', label: 'free them (else list only)', type: 'bool' }], wide: true,
      confirm: 'Free the names of every account not logged in for that long? Their players choose a new name at their next login.',
      after: (reply, holder) => {
        if (!reply.ok) return;
        show(holder, table(reply.result.accounts, [['Id', (r) => r.id], ['Name', (r) => r.label || '']]));
      }, note: 'The official "Name Reclaim" freed names unused for over a year. 30 days at least.' }),
    card({ title: 'History', method: 'account.sanctions', fields: [account()], wide: true, after: (reply, holder) => {
      if (!reply.ok) return;
      const r = reply.result;
      show(holder, el('div', {},
        el('p', { class: 'note' }, `${r.reports_open} spam report(s) open against it, ${r.reports_all} in all`),
        table(r.sanctions, [['Id', (x) => x.id], ['Kind', (x) => (x.channel ? `${x.kind} (${x.channel})` : x.kind)], ['Made', (x) => x.created_at],
          ['Ends', (x) => (x.kind === 'kick' ? '-' : x.ends_at || 'for good')], ['In force', (x) => x.in_force], ['Lifted', (x) => x.lifted_at || ''], ['Reason', (x) => x.reason]])));
    } }),
    card({ title: 'Spam reports', method: 'reports.list', fields: [{ name: 'all', label: 'resolved too', type: 'bool' }], wide: true, after: (reply, holder) => {
      if (!reply.ok) return;
      show(holder, table(reply.result, [['Id', (x) => x.id], ['Filed', (x) => x.created_at], ['Reporter', (x) => `#${x.reporter.id} ${x.reporter.label || ''}`],
        ['Reported', (x) => `#${x.reported.id} ${x.reported.label || ''}`], ['Open against', (x) => x.against_open], ['Outcome', (x) => x.outcome || 'open']],
        (x) => setContext('account', String(x.reported.id))));
    }, note: 'The chat menu\'s Report Spam; the line itself is not kept. Click a row to make the reported player the current account.' }),
    card({ title: 'Resolve a report', method: 'reports.resolve', fields: [{ name: 'id', type: 'int' }, { name: 'outcome', placeholder: 'what came of it' }] }),
    card({ title: 'Record', method: 'account.record', fields: [account()], wide: true, after: (reply, holder) => {
      if (!reply.ok) return;
      const r = reply.result;
      const label = (a) => `#${a.id} ${a.label || ''}`;
      show(holder, el('div', {},
        el('p', { class: 'note' }, `Last login ${r.last_login || 'never'}${r.online_in ? `; online in ${r.online_in}` : ''}. ${r.reports_open} spam report(s) open against it, ${r.reports_all} in all.`),
        table(r.sanctions, [['Id', (x) => x.id], ['Kind', (x) => (x.channel ? `${x.kind} (${x.channel})` : x.kind)], ['Made', (x) => x.created_at],
          ['Ends', (x) => (x.kind === 'kick' ? '-' : x.ends_at || 'for good')], ['In force', (x) => x.in_force], ['Reason', (x) => x.reason]]),
        table(r.notes, [['Note', (x) => x.id], ['Written', (x) => x.created_at], ['By', (x) => x.author], ['Text', (x) => x.text]]),
        el('p', { class: 'note' }, r.address_days ? `Accounts that logged in from one of its addresses in the last ${r.address_days} days:` : 'No login addresses are kept (admin.address_days: 0).'),
        table(r.alts, [['Alt', (x) => label(x.account)], ['Shared addresses', (x) => x.shared], ['Last seen', (x) => x.last_seen]], (x) => setContext('account', String(x.account.id)))));
    }, note: 'Sanctions, reports, notes and alts in one place; no address is shown. Click an alt to make it the current account.' }),
    card({ title: 'Note', method: 'account.note', fields: [account(), { name: 'text', placeholder: 'for the other admins and moderators' }] }),
    card({ title: 'Trade block', method: 'account.trade_block', fields: [account(), { name: 'reason' }, { name: 'minutes', type: 'int', optional: true, help: 'empty: for good' }],
      note: 'No trading post, trade or Marketplace listing or buy; the player is told "your account has been blocked from trading" ($PleaseContactCSForSupport), and a trade it is in ends.' }),
    card({ title: 'Trade unblock', method: 'account.trade_unblock', fields: [account()] }),
    card({ title: 'Deny an address', method: 'access.deny', fields: [{ name: 'network', optional: true, placeholder: '192.0.2.7 or 192.0.2.0/24' }, account({ optional: true, help: 'or every address it logged in from' }),
      { name: 'reason' }, { name: 'minutes', type: 'int', optional: true, help: 'empty: for good' }],
      confirm: 'Refuse every connection from there? Players online from it are logged off.', note: 'A network, or an account\'s login addresses (kept admin.address_days).' }),
    card({ title: 'Lift an address ban', method: 'access.undeny', fields: [{ name: 'id', type: 'int' }] }),
    card({ title: 'Address bans', method: 'access.denied', fields: [{ name: 'all', label: 'lifted and ended too', type: 'bool' }], wide: true, after: (reply, holder) => {
      if (!reply.ok) return;
      show(holder, table(reply.result, [['Id', (x) => x.id], ['Network', (x) => x.network], ['Account', (x) => (x.account ? `#${x.account.id} ${x.account.label || ''}` : '-')],
        ['Ends', (x) => x.ends_at || 'for good'], ['In force', (x) => x.in_force], ['Lifted', (x) => x.lifted_at || ''], ['Reason', (x) => x.reason]]));
    } }),
    card({ title: 'Who am I', method: 'admin.role', note: 'This page\'s role on trvd\'s socket (admin, or moderator on admin.mod_socket) and the methods it may call.' }),
  ],

  Players: () => [
    card({ title: 'Who is online', method: 'status', button: 'Show', wide: true, after: async (reply, holder) => {
      if (!reply.ok) return;
      const rows = await Promise.all(reply.result.sessions.map(async (session) => {
        const where = await api('player.where', { account: session.account.id }, { quiet: true });
        return { session, where: where.ok ? where.result : null };
      }));
      show(holder, table(rows, [
        ['Account', (r) => `#${r.session.account.id} ${r.session.account.label || ''}`],
        ['World', (r) => (r.where ? `${r.where.world_name} (#${r.where.world})` : r.session.world)],
        ['Position', (r) => (r.where ? r.where.position.map((v) => v.toFixed(1)).join(', ') : '-')],
        ['Players / mobs there', (r) => (r.where ? `${r.where.players} / ${r.where.mobs}` : '-')],
        ['Since', (r) => r.session.connected_since]],
      (r) => setContext('account', String(r.session.account.id))));
    }, note: 'Click a row to make it the current account.' }),
    card({ title: 'Where is a player', method: 'player.where', fields: [account()] }),
    card({ title: 'Run a ! command', method: 'player.command', fields: [account(), { name: 'line', placeholder: '!probe ore 3 2' }],
      note: 'An online player runs a chat command line as its admin would in chat: !drop, !probe, !stamp, !unstamp, !pickup, !blueprints and the rest (!help lists them).' }),
    card({ title: 'Claims', method: 'claims.list', fields: [account()] }),
    card({ title: 'Counters', method: 'metrics.show', fields: [account()], note: 'The counters that are not 0, as of now.' }),
    card({ title: 'Set a counter', method: 'metrics.set', fields: [account(), { name: 'metric', placeholder: 'BoxesOpened' }, { name: 'value', type: 'int' }],
      note: 'A KPlayerMetric name or number, or DragonSouls and a dragon (DragonSouls4). A player in a world sees it at once.' }),
    card({ title: 'Badges', method: 'badges.list', fields: [account()], note: 'Each badge group: the highest tier paid, whether one waits in Claims, and the next goal.' }),
    card({ title: 'Pay a badge tier', method: 'badges.grant', fields: [account(), { name: 'group', placeholder: 'boxesopened_badge' }, { name: 'rank', type: 'int' }],
      note: 'Pays the group\'s next tier as play would, waiting in Claims when the bag is full. Any other tier is refused.' }),
    card({ title: 'Titles', method: 'titles.list', fields: [account()], note: 'The titles owned, where each is worn, and the name colours held until their expiry.' }),
    card({ title: 'Give or take titles', method: 'titles.grant', fields: [account(), { name: 'title', optional: true, placeholder: 'metric_enemykills_1 or all' },
      { name: 'colour', type: 'int', optional: true, placeholder: '1 Loyalty to 9 FishyBlue' }, { name: 'days', type: 'int', optional: true, placeholder: '7' }, { name: 'remove', type: 'bool' }],
      note: 'A title of the world\'s TitleService and a name colour, given or taken (remove). A player in a world sees it at once.' }),
    card({ title: 'Adventures', method: 'adventures.show', fields: [account()], note: 'Those held with their progress and goal, those done, and today\'s counts by category.' }),
    card({ title: 'Give an adventure', method: 'adventures.grant', fields: [account(), { name: 'id', placeholder: 'adv_geode_gabbro_interact_critter' }],
      note: 'As its giver would, under the client\'s limits. The player must be in a world.' }),
    card({ title: 'Complete an adventure', method: 'adventures.complete', fields: [account(), { name: 'id', placeholder: 'adv_geode_gabbro_interact_critter' }],
      note: 'One the player holds, paid as play would (nothing past the day\'s cap).' }),
    card({ title: 'Golden thread', method: 'goldenthread.show', fields: [account()], note: 'The Qubesly quests: the step held, how many are done, and whether the tutorial is pending.' }),
    card({ title: 'Set the golden thread', method: 'goldenthread.set', fields: [account(), { name: 'step', placeholder: '09' }],
      note: 'Marks every step up to this one done and holds the next (the whole thread at the last). A step id or its number.', confirm: 'Move this player\'s golden thread?' }),
    card({ title: 'Reset the golden thread', method: 'goldenthread.reset', fields: [account()],
      note: 'Gives the thread back from the hub step, as a new account begins it.', confirm: 'Give this player\'s golden thread back from its start?' }),
    card({ title: 'Leaderboard', method: 'boards.show', fields: [{ name: 'board', type: 'int', placeholder: '3' }, { name: 'last', label: 'last period', type: 'bool' }],
      note: 'Each player\'s rank, name and score in this period, or the one that ended last. Shadow Tower boards are -1 to -18, in seconds.' }),
    card({ title: 'Clear a leaderboard', method: 'boards.clear', fields: [{ name: 'board', type: 'int' }, account({ optional: true })],
      note: 'Removes this period\'s scores, every player\'s or one\'s. A board of a counter is set with Set a counter; the mastery and power rank boards, of stored values, are refused.', confirm: 'Remove these scores of this period?' }),
    card({ title: 'Gift to every account', method: 'claims.grant_all', fields: [{ name: 'items', placeholder: 'item/crafting/flux:500, item/...' }, { name: 'text', optional: true, placeholder: 'GiftFromOperationsTeam' }, { name: 'days', type: 'int', optional: true }],
      build: (v) => ({ ...v, items: v.items.split(',').map((s) => s.trim()).filter((s) => s).map((s) => { const at = s.lastIndexOf(':'); return at > 0 ? { item: s.slice(0, at), count: Number(s.slice(at + 1)) } : { item: s, count: 1 }; }) }),
      confirm: 'Give every allowed account this claim?', note: 'One claim of up to 10 stacks for every allowed account, waiting until it expires (14 days without days).' }),
    card({ title: 'Give a claim', method: 'claims.grant', fields: [account(), { name: 'key', optional: true, placeholder: 'tome_flux' }, { name: 'item', label: 'or item', optional: true, placeholder: 'item/crafting/flux' }, { name: 'count', type: 'int', optional: true }, { name: 'text', optional: true, placeholder: 'GiftFromTrove' }],
      note: 'It waits in the Claims window until the player claims it. Name a template or an item.' }),
    card({ title: 'Star Bar', method: 'daily.set', fields: [account(), { name: 'stars', type: 'int', optional: true }, { name: 'fills', type: 'int', optional: true }, { name: 'new_day', label: 'new day', type: 'bool' }, { name: 'login_day', label: 'New Player day', type: 'int', optional: true }],
      note: 'Shows the Star Bar on today; a value sets it. A new day starts it anew, as at 11:00 UTC. A New Player day 1 to 7 waits to be opened; 0 starts the seven anew.' }),
    card({ title: 'Tome bars', method: 'tome.set', fields: [account(), { name: 'charge', type: 'int', optional: true }, { name: 'auto', label: 'auto-use charge', type: 'int', optional: true }, { name: 'clear', label: 'wake sleeping tomes', type: 'bool' }],
      note: 'Shows the tome bars in this week; a value sets it.' }),
    card({ title: 'Rested pool', method: 'rested.set', fields: [account(), { name: 'minutes', type: 'int', optional: true }],
      note: 'Shows the rested pool: its minutes, its step\'s Experience Gain and whether the player\'s world pauses it; minutes set it, at most its full size.' }),
    card({ title: 'Clubs', method: 'club.list', note: 'Every live club: its members, invites and world.' }),
    card({ title: 'Club', method: 'club.show', fields: [{ name: 'club', placeholder: 'id or name' }], note: 'Members by account and rank (1 Invited to 8 Master), and each rank\'s permission ids.' }),
    card({ title: 'Disband a club', method: 'club.disband', fields: [{ name: 'club', placeholder: 'id or name' }],
      note: 'As its Master would: every member is told. Its rows and its world stay in the store.', confirm: 'Disband this club for all its members?' }),
    card({ title: 'Restat stored gear', method: 'gear.restat', fields: [{ name: 'apply', label: 'write the changes', type: 'bool' }],
      note: 'Pieces from Radiant up stored below the official values, raised to them. Without "write" a dry run lists them. A run is refused while anyone plays.',
      confirm: 'Raise every stored piece below the official values? Players\' items change.' }),
    card({ title: 'Detached clubs', method: 'club.detached', button: 'Show', note: 'Every disbanded club the store keeps: its world and the filled slots of its chests.' }),
    card({ title: 'Restore a club', method: 'club.restore', fields: [{ name: 'club', type: 'int' }, account({ name: 'master' })],
      note: 'A disbanded club live again under this Master, its world, chests and name as they were.' }),
    card({ title: 'Purge a club', method: 'club.purge', fields: [{ name: 'club', type: 'int' }],
      note: 'A disbanded club and its world deleted for good. Refused while a chest of it holds an item, or its world is loaded.', confirm: 'Delete this club and its world for good?' }),
    card({ title: 'Garden', method: 'garden.list', fields: [account()] }),
    card({ title: 'Age a garden', method: 'garden.age', fields: [account(), { name: 'hours', type: 'int' }], note: 'Moves every time of a standing garden back; it grows within a second.' }),
    card({ title: 'Set crafting skill', method: 'crafting.skill', fields: [account(), { name: 'profession', placeholder: 'gardening' }, { name: 'skill', type: 'int' }] }),
    card({ title: 'Finished trades', method: 'trade.history', fields: [{ ...account(), optional: true }, { name: 'limit', type: 'int', optional: true }],
      note: 'The newest finished trades, of one account or all: the two accounts and what each gave.' }),
    card({ title: 'Trades at posts', method: 'trade.list', button: 'Show', note: 'Each trading post in use: how many wait at it, and each trade\'s two accounts, states and offered stacks.' }),
    card({ title: 'Marketplace listings', method: 'market.list', fields: [account({ optional: true }), { name: 'state', type: 'select', options: ['open', 'expired', 'sold', 'revoked'], optional: true }],
      build: (values) => values, note: 'By seller, then slot; an open listing past its end shows as expired.' }),
    card({ title: 'Cancel a listing', method: 'market.cancel', fields: [{ name: 'listing', placeholder: 'its 36-character id' }],
      note: 'An open listing only. Its seller claims the stack back from the slot, with the fee.' }),
    card({ title: 'Grant XP', method: 'xp.grant', fields: [account(), { name: 'amount', type: 'int' }, { name: 'class', optional: true, placeholder: 'active class' }] }),
    card({ title: 'Set class level', method: 'level.set', fields: [account(), { name: 'level', type: 'int' }, { name: 'class', optional: true, placeholder: 'active class' }] }),
    card({ title: 'Set subclass', method: 'subclass.set', fields: [account(), { name: 'class', placeholder: 'knight' }, { name: 'subclass', optional: true, placeholder: 'none' }],
      note: 'Both classes owned; empty clears it. Nothing is paid.' }),
    card({ title: 'Progression', method: 'progression.show', fields: [account()], note: 'Each system: upgrades held, nodes unlocked, claims paid. The star chart is standard.' }),
    card({ title: 'Set a progression node', method: 'progression.set', fields: [account(), { name: 'system', value: 'standard' }, { name: 'node', placeholder: 'gl.pve.b.0' },
      { name: 'action', type: 'select', options: ['unlock', 'upgrade', 'clear'] }],
      note: 'No cost, no claim; clear ends the upgrades under it too.' }),
    card({ title: 'Grant mastery XP', method: 'mastery.grant', fields: [account(), { name: 'amount', type: 'int' }] }),
    card({ title: 'Set mastery level', method: 'mastery.set', fields: [account(), { name: 'level', type: 'int' }] }),
    card({ title: 'Grant credits or cubits', method: 'wallet.grant', fields: [account(), { name: 'currency', type: 'select', options: 'currencies' }, { name: 'amount', type: 'int' }],
      note: 'An amount below 0 takes them back, never past 0.' }),
    card({ title: 'Grant a store product', method: 'store.grant', fields: [account(), { name: 'product', optional: true, placeholder: 'TROVE_SOLARION_FLARE_PACK' }, { name: 'entitlement', label: 'or named list', optional: true, placeholder: 'TROVE_PATRON' }],
      note: 'As a purchase gives it: classes not switched to, items and credits, all or nothing. Name a product or a named list.' }),
  ],

  Items: () => {
    const pickedNote = el('span', { class: 'picked' });
    const pick = (row) => {
      document.querySelectorAll('input[data-kind="prefab"]').forEach((input) => { input.value = row.prefab; });
      pickedNote.textContent = `picked ${row.prefab}`;
    };
    return [
      card({ title: 'Find an item', method: 'item.search', wide: true, fields: [
        { name: 'query', label: 'words of its name' },
        { name: 'kind', type: 'select', options: 'item_search_kinds' },
        { name: 'limit', type: 'int', value: 50, optional: true }],
      after: (reply, holder) => {
        if (!reply.ok) return;
        fillList('dl-prefabs', reply.result.matches.map((m) => [m.prefab, m.name || '']));
        show(holder, el('div', {}, el('p', { class: 'note' }, `${reply.result.total} match(es); click one to pick it for the grants below. `, pickedNote),
          table(reply.result.matches, [['Name', (r) => r.name], ['Prefab', (r) => r.prefab], ['Rarity', (r) => r.rarity_name], ['Type', (r) => r.item_type], ['Category', (r) => r.category]], pick)));
      } }),
      card({ title: 'Grant an item', method: 'inventory.grant', fields: [account(), { name: 'prefab', type: 'prefab' }, { name: 'count', type: 'int', value: 1 }] }),
      card({ title: 'Grant gear', method: 'gear.grant', note: 'Leave the prefab out for a random loot piece (of the type, if given). Whatever is left out is rolled.', fields: [
        account(),
        { name: 'prefab', type: 'prefab', optional: true },
        { name: 'item_type', label: 'random of type', type: 'select', options: 'gear_types', optional: true },
        { name: 'rarity', type: 'select', options: 'rarities', indexed: true, optional: true },
        { name: 'level', type: 'int', optional: true, placeholder: `0 to ${META.limits.gear_level_max}` },
        { name: 'stats', type: 'stats', optional: true },
        { name: 'style', optional: true },
        { name: 'unchecked', label: 'force', type: 'bool', help: 'Skip trvd\'s checks of the values given (--force)' }] }),
      card({ title: 'Grant a gem', method: 'gem.grant', note: 'A gem named, or one of an element and size. Whatever is left out is rolled.', fields: [
        account(),
        { name: 'prefab', type: 'prefab', optional: true },
        { name: 'element', type: 'select', options: 'gem_elements', optional: true },
        { name: 'size', type: 'select', options: 'gem_sizes', optional: true },
        { name: 'ability', optional: true, placeholder: 'empowered gem ability' },
        { name: 'tier', type: 'int', optional: true },
        { name: 'level', type: 'int', optional: true },
        { name: 'stats', type: 'stats', optional: true },
        { name: 'unchecked', label: 'force', type: 'bool', help: 'Skip trvd\'s checks of the values given (--force)' }] }),
      card({ title: 'Inventory', method: 'inventory.list', fields: [account()], wide: true, after: (reply, holder) => {
        if (!reply.ok) return;
        show(holder, table(reply.result.slots || [], [['Container', (r) => r.container], ['Slot', (r) => r.slot], ['Prefab', (r) => r.prefab], ['Count', (r) => r.count]]));
      } }),
      card({ title: 'Remove from a slot', method: 'inventory.remove', fields: [account(),
        { name: 'container', type: 'select', options: 'containers' }, { name: 'slot', type: 'int' },
        { name: 'count', type: 'int', optional: true, placeholder: 'whole stack' }],
      confirm: 'Take this item away for good?' }),
    ];
  },

  Collections: () => [
    card({ title: 'Collections', method: 'collection.list', fields: [account(), { name: 'kind', type: 'select', options: 'collection_kinds', optional: true }], wide: true,
      note: 'The all-collections switch (Accounts), then per kind how many the account owns and those it owns of its own, the game\'s defaults marked.' }),
    card({ title: 'Grant', method: 'collection.grant', note: 'One collectable by prefab, or every one of a kind.', fields: [account(),
      { name: 'prefab', type: 'prefab', optional: true }, { name: 'kind', type: 'select', options: 'collection_kinds', optional: true }] }),
    card({ title: 'Remove', method: 'collection.remove', fields: [account(),
      { name: 'prefab', type: 'prefab', optional: true }, { name: 'kind', type: 'select', options: 'collection_kinds', optional: true }],
    confirm: 'Take these collectables away?' }),
  ],

  Worlds: () => [
    card({ title: 'Worlds', method: 'world.list', wide: true, note: 'Click a row to make it the current world.', after: (reply, holder) => {
      if (!reply.ok) return;
      show(holder, table(reply.result, [['Id', (r) => r.id], ['Name', (r) => r.name], ['Kind', (r) => r.kind], ['Tier', (r) => r.tier], ['Players', (r) => r.players],
        ['PvP', (r) => r.pvp], ['Protection', (r) => r.protection], ['Areas', (r) => r.areas], ['Seed', (r) => r.seed]],
      (r) => setContext('world', r.name)));
    } }),
    card({ title: 'Hourly challenge', method: 'challenge.show', note: 'The runs on now and where, the next scheduled start and the rotation.' }),
    card({ title: 'Start a challenge', method: 'challenge.start', fields: [{ name: 'key', placeholder: 'candy_quest' }, { name: 'minutes', type: 'int', optional: true, placeholder: '20' }],
      note: 'Runs a challenge of the rotation now, for 1 to 120 minutes, in every hub and adventure world, new ones too. Players of TRV mastery 10 and up take part.' }),
    card({ title: 'Stop the challenge', method: 'challenge.stop', note: 'Ends the run on now in every world; a scheduled one stays off until its own end.' }),
    card({ title: 'PvP matches', method: 'pvp.show', note: 'The PvP matches on now: their phase, players, kills and deaths.' }),
    card({ title: 'Open a PvP match', method: 'pvp.open', fields: [{ name: 'mode', placeholder: 'dm_10, dm_2, teamdm_3v3, teamdm_5v5' },
      { name: 'map', optional: true, placeholder: 'e_g_pvp_arena[teekaym]' }, { name: 'kills', type: 'int', optional: true }, { name: 'minutes', type: 'int', optional: true, placeholder: '5' }],
      note: 'A match on a PvP map of the dungeon archive; the hub stands its mode\'s portal while its lobby takes players (TRV mastery 10).' }),
    card({ title: 'Teleport a player', method: 'world.tp', note: 'To another world (a world change), or within its world to a point (the spawn without one).',
      fields: [account(), world(), { name: 'position', type: 'vec3', optional: true }] }),
    card({ title: 'Assign next logins', method: 'world.assign', note: 'Leave the world out for the hub.', fields: [account(), world({ optional: true })] }),
    card({ title: 'Create a world', method: 'world.create', note: 'A name, or a tier of an adventure world.', fields: [
      { name: 'name', optional: true }, { name: 'kind', type: 'select', options: 'world_kinds', value: 'adventure' },
      { name: 'seed', type: 'int', optional: true }, { name: 'tier', type: 'int', optional: true }] }),
    card({ title: 'PvP', method: 'world.pvp', fields: [world(), { name: 'enabled', label: 'on', type: 'bool' }] }),
    card({ title: 'Protection', method: 'world.protection', fields: [world(), { name: 'enabled', label: 'on', type: 'bool', value: true }] }),
    card({ title: 'Zone at a column', method: 'world.zone', fields: [world(), { name: 'x', type: 'int' }, { name: 'z', type: 'int' }] }),
    card({ title: 'Dungeons', method: 'world.dungeons', fields: [world()] }),
    card({ title: 'Place a dungeon', method: 'world.dungeon_place', note: 'At a column, or near the spawn.', fields: [world(), { name: 'kit' }, { name: 'at', type: 'ivec2', optional: true }] }),
    card({ title: 'Place an object', method: 'world.place_object', fields: [world(), { name: 'prefab', type: 'prefab' }, { name: 'at', type: 'ivec3' },
      { name: 'rotation', type: 'int', optional: true, placeholder: '0 to 3 quarter turns' }] }),
    card({ title: 'Cornerstone import', method: 'cornerstone.import', note: 'A trv-cornerstone/1 file into a player\'s slot, which its next claim raises; refused while that slot stands.',
      fields: [account(), { name: 'file', type: 'file' }, { name: 'slot', type: 'int', optional: true, placeholder: '0 to 3; the selected slot without it' }],
      build: (v) => ({ account: v.account, name: v.file.name, text: v.file.text, ...(v.slot === undefined ? {} : { slot: v.slot }) }) }),
    card({ title: 'Protected areas', method: 'world.areas', fields: [world()] }),
    card({ title: 'Protect a box', method: 'world.protect', fields: [world(), { name: 'min', type: 'ivec3' }, { name: 'max', type: 'ivec3' }, { name: 'label', optional: true }],
      build: (v) => ({ world: v.world, aabb: { min: v.min, max: v.max }, ...(v.label ? { label: v.label } : {}) }) }),
    card({ title: 'Unprotect', method: 'world.unprotect', fields: [world(), { name: 'area_id', label: 'area id', type: 'int' }], confirm: 'Remove this protected area?' }),
    card({ title: 'Reset block edits', method: 'world.reset', fields: [world()], confirm: 'Discard every block edit of this world?' }),
    card({ title: 'Regenerate', method: 'world.regen', note: 'An adventure world\'s ground anew, with another seed: its edits and dungeons go.', fields: [world(), { name: 'seed', type: 'int', optional: true }],
      confirm: 'Regenerate this world? Its block edits and placed dungeons go, and its players load it again.' }),
  ],

  Mobs: () => [
    card({ title: 'Mobs', method: 'mob.list', after: (reply, holder) => {
      if (!reply.ok) return;
      fillList('dl-mobs', reply.result.mobs.map((m) => [m, '']));
      show(holder, el('p', { class: 'note' }, `${reply.result.available ? 'Spawnable' : 'Not spawnable here (no install prefabs)'}: ${reply.result.mobs.join(', ')}`));
    } }),
    card({ title: 'Spawn beside a player', method: 'mob.spawn', note: 'As the player\'s own !spawn would. A puppet can stand in for a player.', fields: [
      account(), { name: 'mob', type: 'mob', placeholder: 'spider' }, { name: 'count', type: 'int', value: 1, placeholder: `1 to ${META.limits.mob_spawn_max}` }] }),
    card({ title: 'Titan beside a player', method: 'mob.titan', note: 'A Shadow Tower floor\'s Titan, as an admin\'s own !titan would.', fields: [
      account(), { name: 'floor', type: 'int', value: 1, placeholder: 'from 1' }, { name: 'difficulty', type: 'select', options: 'tower_difficulties', optional: true }] }),
    card({ title: 'Despawn', method: 'mob.despawn', note: 'Every spawned mob of the player\'s world.', fields: [account()], confirm: 'Remove every spawned mob of this world?' }),
    card({ title: 'Kill near a player', method: 'mob.kill', note: 'Each as a hit of the player\'s would: its kill, its loot, a boss\'s dungeon cleared.', fields: [
      account(), { name: 'reach', label: 'reach (blocks)', type: 'float', optional: true, placeholder: '32' }, { name: 'bosses', label: 'a dungeon\'s bosses alone', type: 'bool' }],
      confirm: 'Kill these mobs?' }),
    card({ title: 'Tower room run', method: 'tower.run', note: 'The player into a Shadow Tower run of one kit\'s room then a floor\'s Pinnacle, as the dungeon sweep plays them; each room\'s plan and checks.', fields: [
      account(), { name: 'kit', placeholder: 'shadowdungeon_titan' }, { name: 'floor', type: 'int', value: 1, placeholder: 'from 1' },
      { name: 'difficulty', type: 'select', options: 'tower_difficulties', optional: true }, { name: 'seed', type: 'int', optional: true }] }),
  ],

  Puppets: () => [
    card({ title: 'Puppets', method: 'puppet.list', wide: true, note: 'Click a row to make it the current puppet.', after: (reply, holder) => {
      if (!reply.ok) return;
      show(holder, table(reply.result, [['Id', (r) => r.id], ['Account', (r) => r.account], ['Entity', (r) => r.entity], ['World', (r) => r.world], ['Visible', (r) => r.visible], ['Mode', (r) => r.mode],
        ['Position', (r) => (r.position || []).map((v) => v.toFixed(1)).join(', ')], ['Health', (r) => (r.health_percent === null || r.health_percent === undefined ? '-' : `${r.health_percent.toFixed(1)}%`)]],
      (r) => setContext('puppet', String(r.id))));
    } }),
    card({ title: 'Add a puppet', method: 'puppet.add', note: 'Plays an allowed account that is in no world.', fields: [account(), world({ optional: true }),
      { name: 'name', optional: true }, { name: 'visible', type: 'bool' }] }),
    card({ title: 'Status', method: 'puppet.status', fields: [puppet()] }),
    card({ title: 'Remove', method: 'puppet.remove', fields: [puppet()], confirm: 'Take this puppet out of its world?' }),
    actCard(),
    card({ title: 'Chat', method: 'puppet.act', note: 'A chat line to the real players of its world. The log does not show it.', fields: [puppet(),
      { name: 'text', label: 'line' }, { name: 'channel', type: 'select', options: 'chat_channels' }],
    build: (v) => ({ puppet: v.puppet, action: { kind: 'say', text: v.text, channel: v.channel } }) }),
    card({ title: 'Load test', method: 'bench.set', note: 'Fills a world with players trvd plays itself, to see how many it bears. Again without a world changes how many; 0 stops it.', fields: [
      { name: 'players', type: 'int', value: 16, placeholder: `0 to ${META.limits.bench_players_max}` }, world({ optional: true }),
      { name: 'activity', type: 'select', options: 'bench_activities', optional: true }, { name: 'hidden', label: 'hidden from players', type: 'bool' },
      { name: 'minutes', type: 'int', optional: true, placeholder: '30' }] }),
    card({ title: 'Load test: how it goes', method: 'bench.show', fields: [{ name: 'seconds', type: 'int', optional: true, placeholder: '10' }] }),
    card({ title: 'Load test: stop', method: 'bench.stop' }),
  ],
};

// What each puppet action takes, beside its kind.
const ACTION_FIELDS = {
  goto: [{ name: 'x', type: 'float' }, { name: 'y', type: 'float' }, { name: 'z', type: 'float' }],
  teleport: [{ name: 'x', type: 'float' }, { name: 'y', type: 'float' }, { name: 'z', type: 'float' }],
  face: [{ name: 'yaw_degrees', label: 'yaw (degrees)', type: 'float' }],
  attack: [{ name: 'seconds', type: 'float', value: 2 }],
  follow: [{ name: 'entity', label: 'entity id or player', type: 'ref' }],
  spawn: [{ name: 'mob', type: 'mob' }, { name: 'count', type: 'int', value: 1 }],
  titan: [{ name: 'floor', type: 'int', value: 1 }, { name: 'difficulty', type: 'select', options: 'tower_difficulties', optional: true }],
  say: [{ name: 'text', label: 'line' }, { name: 'channel', type: 'select', options: 'chat_channels' }],
  emote: [{ name: 'emote', type: 'select', options: 'emotes' }],
  class: [{ name: 'class', placeholder: 'class file stem' }],
  wander: [{ name: 'radius', type: 'float', value: 8 }],
  equip: [{ name: 'prefab', type: 'prefab' }],
  world: [{ name: 'world', type: 'world' }],
  style: [{ name: 'style' }],
  unstyle: [{ name: 'style' }],
  costume: [{ name: 'costume' }],
  uncostume: [{ name: 'costume' }],
  choose: [{ name: 'collection', type: 'select', options: 'collection_kinds' }, { name: 'prefab', type: 'prefab' }],
  unchoose: [{ name: 'collection', type: 'select', options: 'collection_kinds' }, { name: 'prefab', type: 'prefab' }],
};

function actCard() {
  let holderRef = null;
  const setKind = (kind) => {
    if (!holderRef) return;
    holderRef.extraFields = (ACTION_FIELDS[kind] || []).map(makeField);
    holderRef.extra.replaceChildren(...holderRef.extraFields.map((field) => field.node));
  };
  return card({
    title: 'Act', method: 'puppet.act',
    fields: [puppet(), { name: 'kind', label: 'action', type: 'select', options: 'puppet_actions', onchange: setKind }],
    extra: (holder) => { holderRef = holder; setKind('goto'); },
    build: (v) => {
      const { puppet: id, kind, ...rest } = v;
      return { puppet: id, action: { kind, ...rest } };
    },
  });
}

// ----- start -------------------------------------------------------------------------------

function openTab(name) {
  document.querySelectorAll('#tabs button').forEach((button) => button.classList.toggle('active', button.textContent === name));
  document.getElementById('panel').replaceChildren(...TABS[name]());
}

async function start() {
  const res = await fetch('/api/meta', { headers: { 'X-TRV-Token': TOKEN }, credentials: 'same-origin', cache: 'no-store' });
  META = await res.json();
  const role = await api('admin.role', undefined, { quiet: true });
  if (role.ok) ALLOWED = new Set(role.result.methods);
  const nav = document.getElementById('tabs');
  for (const name of Object.keys(TABS)) nav.append(el('button', { type: 'button', onclick: () => openTab(name) }, name));
  document.getElementById('clear').addEventListener('click', () => document.getElementById('entries').replaceChildren());
  document.getElementById('refresh').addEventListener('click', refreshLists);
  for (const kind of ['account', 'world', 'puppet']) {
    document.getElementById(`ctx-${kind}`).addEventListener('change', (event) => setContext(kind, event.target.value.trim()));
  }
  openTab('Server');
  refreshLists();
}

start();
