import { browserMatrix } from './matrix-html.mjs';
import { readFileSync, writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { collectProgress, gatewaySourcePaths } from './progress.mjs';

const root = fileURLToPath(new URL('../../../', import.meta.url));
const read = path => readFileSync(root + path, 'utf8');
const api = JSON.parse(read('packages/gateway-rust/docs/api-inventory.json'));
const ledger = JSON.parse(read('packages/gateway-rust/native-coverage.json'));
const rows = new Map(ledger.components.map(c => [c.reference, c.status]));
const { native_ledger: audit } = collectProgress(root);
const drift = new Set(audit.credited_reference_drift);
const areas = new Map();
const sources = [];
for (const path of gatewaySourcePaths(root)) {
  const name = path.replace(/^packages\/gateway\/(src\/)?/, '').split('/');
  const area = name.length > 1 ? name[0] : 'Top level';
  if (!areas.has(area)) areas.set(area, []);
  const status = drift.has(path) ? 'changed' : rows.get(path) ?? 'unmapped';
  areas.get(area).push(status);
  sources.push([area, path, status]);
}
const groups = [['HTTP', api.http], ['WebSocket', api.ws], ['Services', api.services]];
const all = groups.flatMap(([, entries]) => entries);
const state = item => item.rustStatus ?? item.status;
const pending = all.filter(x => state(x) !== 'native-tested');
const line = cells => '| ' + cells.join(' | ') + ' |';
function counts(values, keys) {
  const result = keys.map(key => values.filter(v => v === key).length);
  if (result.reduce((a, b) => a + b, 0) !== values.length) throw Error('Unknown matrix status');
  return result;
}
const live = [...areas.values()].flat();
const verified = live.filter(status => status === 'verified').length;
const page = [
  '# Jait gateway migration matrix', '',
  '**' + (all.length - pending.length) + ' of ' + all.length + ' interfaces have mapped Rust tests.** ' +
    pending.length + ' remain open.', '',
  '**' + verified + ' of ' + live.length + ' live TypeScript files (' +
    (100 * verified / live.length).toFixed(2) + '%) have a verified ledger entry and an unchanged fingerprint.** ' +
    'The ledger covers ' + audit.total + ' files and marks ' + audit.recorded_verified +
    ' verified. Review ' + drift.size + ' changed references before counting them again.', '',
  'Test mappings and source reviews measure different things. Neither proves tests pass, measures lines translated or establishes readiness to switch gateways.', '',
  '## Interface coverage', '',
  line(['Surface', 'TS entries', 'Test mapped', 'Reference only', 'Missing or incomplete', 'Mapped %']),
  '|---|---:|---:|---:|---:|---:|',
];
for (const [label, entries] of [...groups, ['**Total**', all]]) {
  const tally = counts(entries.map(state), ['native-tested', 'native-untested', 'missing']);
  page.push(line([label, entries.length, ...tally, entries.length ? (100 * tally[0] / entries.length).toFixed(2) : '—']));
}
page.push('', 'Each [inventory entry](../packages/gateway-rust/docs/api-inventory.md) has equal weight. WebSocket candidates are included. Rust-only scanner hits receive no credit.', '',
  '## Open interfaces', '', line(['Surface', 'Contract', 'Next check']), '|---|---|---|');
for (const x of pending) {
  page.push(line([x.method ?? x.direction ?? 'Service', '`' + (x.path ?? x.type ?? x.name) + '`',
    x.type === 'resource.worker-changed' && x.clientOnly
      ? 'Windows desktop IPC triggers node.hello. The binary verified node.updated and terminal denial on all three sharing changes while the notification stayed off both sockets.'
      : x.type === 'chat.shutdown'
        ? 'Internal recovery checkpoint. Binary tests verified recovery and exclusion from replay and socket hydration. No TypeScript broadcast found.'
        : x.name === 'utcpConfiguredConnections'
        ? 'Rust reviews up to sixteen approved and sixteen unapproved saved public HTTPS manuals in file order. The isolated binary tests cover vault-backed JSON and OpenAPI GETs with a Bearer prefix. TypeScript also visits enabled rows past those limits. The service still needs a Rust integration test for the inventory mapping.'
        : state(x) === 'missing' ? 'Review TS behavior and implement gaps' : 'Verify with a black-box test']));
}
page.push('', '## Source coverage', '',
  'Live TypeScript files grouped by directory. “Verified” is a [ledger label](../packages/gateway-rust/native-coverage.json) with an unchanged TS fingerprint. Changed entries need fresh review. Unreviewed entries have a ledger row awaiting review. Unmapped files lack a ledger row.', '',
  line(['Area', 'Live', 'Verified', 'Changed', 'Implemented', 'Partial', 'Absent', 'Unreviewed', 'Unmapped']), '|---|---:|---:|---:|---:|---:|---:|---:|---:|');
for (const [label, values] of [...Array.from(areas).sort(), ['**Total**', live]]) {
  page.push(line([label, values.length, ...counts(values, ['verified', 'changed', 'implemented', 'partial', 'absent', 'unreviewed', 'unmapped'])]));
}
page.push('', '## Where Rust improves on TypeScript', '',
  '| Behavior | TypeScript | Rust | Evidence |', '|---|---|---|---|',
  '| Archived projects | [Listing](../packages/gateway/src/services/projects.ts#L126) accepts membership at the requested status. | [Listing](../packages/gateway-rust/src/services/projects.rs#L327) limits member access to active projects while preserving owner access. This agrees with the active membership rule. | [Archived list assertion](../packages/gateway-rust/tests/binary_project_membership.rs#L704) |',
  '| Activity recipients | [Member IDs](../packages/gateway/src/services/projects.ts#L273) concatenate owner and member IDs. | [SQL UNION](../packages/gateway-rust/src/services/projects.rs#L537) deduplicates overlapping IDs. | [Binary activity test](../packages/gateway-rust/tests/binary_ws_messages.rs#L2539) confirms one message per authorized client for an owner with a stored membership. |',
  '', 'Performance remains unranked until [matched workloads](gateway-rust-capacity.md) establish a difference.', '',
  '## Improvement log and refresh', '', read('packages/gateway-rust/docs/improvement-log.md').trim(), '',
  'The [all-green counter](../packages/gateway-rust/docs/matrix-green.json) tracks tested advantages. The [mapping counter](../packages/gateway-rust/docs/matrix-progress.json) tracks interface test mappings. Run from the repository root. Regenerate after reviewed changes and use `--check` to detect a stale page. Keep failed gates visible in the log. Follow the [replacement gates](gateway-rust-replacement-board.md#coverage-claim-gate) before claiming coverage.', '',
  '```sh', 'node packages/gateway-rust/tooling/api-inventory.mjs --check',
  'node packages/gateway-rust/tooling/matrix.mjs', 'node packages/gateway-rust/tooling/matrix.mjs --check',
  'bun run test:gateway:rust --preflight', 'node tests/contract/run.mjs coverage', '```', '');
const path = 'docs/gateway-rust-matrix.md';
const progressPath = 'packages/gateway-rust/docs/matrix-progress.json';
const progress = JSON.stringify({
  completed: all.length - pending.length,
  total: all.length,
  unit: 'interfaces with mapped tests',
}, null, 2) + '\n';
const htmlPath = 'docs/gateway-rust-matrix.html';
const { html, progress: green } = browserMatrix({ sources, read, page, groups, state, verified, live, pending, all });
const greenPath = 'packages/gateway-rust/docs/matrix-green.json';
const greenOutput = JSON.stringify(green, null, 2) + '\n';
page.splice(3, 0, '', '**All-green goal · ' + green.completed + '/' + green.total + ' squares.** Each green square requires a completed, tested advantage over TypeScript. Source files, interfaces and comparisons overlap.');
const output = page.join('\n');
if (process.argv.includes('--check')) {
  if (read(greenPath) !== greenOutput) throw Error('Stale ' + greenPath);
  if (read(htmlPath) !== html) throw Error('Stale ' + htmlPath);
  if (read(progressPath) !== progress) throw Error('Stale ' + progressPath);
  if (read(path) !== output) throw Error('Stale ' + path);
} else {
  writeFileSync(root + greenPath, greenOutput);
  writeFileSync(root + htmlPath, html);
  writeFileSync(root + path, output);
  writeFileSync(root + progressPath, progress);
}
console.log(page[2]);
