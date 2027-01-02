import { translationMap, mapCss, mapScript } from './matrix-map.mjs';
const escape = value => String(value).replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;');
const plain = value => escape(value).replaceAll('**', '').replaceAll('`', '')
  .replace(/\[([^\]]+)\]\(([^)]+)\)/g, '$1 <small>($2)</small>');

function table(headers, rows, id = '') {
  return `<div class="scroll"><table ${id ? `id="${id}"` : ''}><thead><tr>${headers.map(h => '<th>' + escape(h) + '</th>').join('')}</tr></thead>
  <tbody>${rows.map(row => '<tr>' + row.map(cell => '<td>' + plain(cell) + '</td>').join('') + '</tr>').join('\n')}</tbody></table></div>`;
}

// Preserve the historical comparison key without changing the socket inventory.
export function comparisonItems(items, callbacks) {
  const type = 'tool.approval-required';
  const name = 'server-to-client-candidate ' + type;
  const internal = callbacks.some(c => c.type === type && c.source === 'providers/acp-provider.ts'
    && c.emitter === 'this.provider.emitEvent');
  if (!internal || items.some(([area, key]) => area === 'WebSocket' && key === name)) return items;
  const index = items.findIndex(([area, key]) => area === 'Services'
    || (area === 'WebSocket' && key.localeCompare(name) > 0));
  const result = items.slice();
  result.splice(index < 0 ? items.length : index, 0,
    ['WebSocket', name, 'Internal provider callback', 'providers/acp-provider.ts', '—']);
  return result;
}

export function browserMatrix({ callbacks, sources, read, page, groups, state, verified, live, pending, all, breakdown }) {
  const section = heading => {
    const start = page.indexOf('## ' + heading);
    if (start < 0) throw Error('Missing ' + heading);
    const lines = [];
    for (const line of page.slice(start + 1)) {
      if (line.startsWith('## ')) break;
      if (line.startsWith('| ') && !line.includes('---')) lines.push(line.slice(1,-1).split('|').map(s => s.trim()));
    }
    return lines.length ? table(lines[0], lines.slice(1)) : '<p>' + plain(page[start + 2]) + '</p>';
  };
  const metric = (label, n, total) => `<article>${label}<strong>${n} / ${total}</strong>
    <progress value="${n}" max="${total}"></progress> ${(100*n/total).toFixed(2)}%</article>`;
  const items = groups.flatMap(([label, entries]) => entries.map(x => {
    const privateEvent = state(x) === 'private-tested';
    const tests = privateEvent ? x.exclusionTests : x.binaryTests;
    const status = privateEvent ? 'Private event'
      : state(x) === 'native-tested' ? 'Mapped' : state(x) === 'missing' ? 'Incomplete' : 'Reference only';
    return [
      label, [x.method ?? x.direction, x.path ?? x.type ?? x.name].filter(Boolean).join(' '),
      status, x.rustFile ?? x.disposition ?? '—', tests?.map(t => t.file + ' · ' + t.name).join('\n') || '—',
    ];
  }));
  const log = page[page.indexOf('## Improvement log and refresh') + 2];
  const map = translationMap({ sources, items: comparisonItems(items, callbacks), read, escape });
  const focus = pending.length ? 'Open interfaces' : 'Private events';
  const html = `<!doctype html>
<html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Jait · Rust gateway matrix</title>
<style>
*{box-sizing:border-box}body{margin:auto;max-width:1120px;padding:24px;color:#192f39;background:#fafbf9;font:15px/1.5 system-ui}
nav,section{display:flex;flex-wrap:wrap;gap:12px 20px}a,b{color:#006955}h1{font-size:clamp(26px,4vw,40px);margin:16px 0}
h2{font-size:21px;margin:32px 0 10px}article{flex:1 1 270px;padding:16px;background:#e6f3ed;border-radius:8px}
strong{display:block;font-size:26px}progress{width:72%;accent-color:#007861}article+article{background:#e8eff9}article+article progress{accent-color:#365b97}
.scroll{overflow:auto;background:white;border:1px solid #d7dfdc;border-radius:8px}table{width:100%;border-collapse:collapse;font-size:14px;text-align:left}
th,td{padding:9px 12px;border-bottom:1px solid #e3e9e7;vertical-align:top}th{background:#edf1ef;white-space:nowrap}td{white-space:pre-line;overflow-wrap:anywhere}
td:first-child{min-width:100px}td:nth-child(2){min-width:130px}tr:hover{background:#f1faf6}small{color:#54646b}input{width:min(100%,440px);padding:10px;font:inherit;margin:8px 0;border:1px solid #849792;border-radius:5px}
#inventory td:last-child{min-width:260px}#inventory td:nth-child(2){min-width:210px}#inventory th{position:sticky;top:0}
#contracts .scroll{max-height:68vh}pre{white-space:pre-wrap;overflow-wrap:anywhere;font:inherit}summary{cursor:pointer;color:#006955}
@media(max-width:600px){body{padding:14px}td,th{padding:7px}article{padding:10px}}
${mapCss}
</style>
<body><b>JAIT &nbsp; / &nbsp; ENGINEERING</b>
<h1>Rust gateway translation map</h1>
<nav><a href="#metrics">Coverage</a><a href="#open">${focus}</a><a href="#advantages">Rust advantages</a><a href="#contracts">Search interfaces</a><a href="#log">Cycle log</a></nav>
${map.html}
<h2 id="metrics">Coverage</h2>
<section>${metric('Interfaces with mapped tests',all.length-pending.length,all.length)}${metric('Verified, unchanged TypeScript files',verified,live.length)}</section>
<p>${pending.length ? '<b>' + pending.length + ' open interfaces.</b> ' : ''}${breakdown} Neither percentage measures translated lines, passing tests or readiness to switch gateways.</p>
<nav><a href="#open">${focus}</a><a href="#advantages">Rust advantages</a><a href="#source">Source reviews</a><a href="#contracts">Search interfaces</a><a href="#log">Cycle log</a></nav>
<h2>Interface coverage</h2>${section('Interface coverage')}
<h2 id="open">${focus}</h2>${section(focus)}
${pending.length ? '<h2>Private events</h2>' + section('Private events') : ''}
<h2 id="advantages">Where Rust improves on TypeScript</h2>${section('Where Rust improves on TypeScript')}
<p>Performance remains unranked until both gateways run matched workloads.</p>
<h2 id="source">Source reviews</h2><p>${plain(page[4])}</p>${section('Source coverage')}
<div id="contracts"><h2>Interface inventory</h2>
<label>Filter by contract, status, file or test<br><input type="search" placeholder="Try persona or reference only"></label> <output>${items.length} results</output>
${table(['Surface','Contract','Status','Rust file','Binary evidence'],items,'inventory')}</div>
<h2 id="log">Improvement log</h2><pre>${plain(log)}</pre>
<p>Snapshot generated with <code>node packages/gateway-rust/tooling/matrix.mjs</code>. Reopen the latest file after each cycle.</p>
<script>
${mapScript}
const rows = Array.from(document.querySelectorAll('#inventory tbody tr'));
document.querySelector('input').oninput = event => {
  const query = event.target.value.trim().toLowerCase();
  let count = 0;
  for (const row of rows) {
    row.hidden = !row.textContent.toLowerCase().includes(query);
    if (!row.hidden) count++;
  }
  document.querySelector('output').value = count + ' results';
};
</script></body></html>\n`;
  return { html, progress: map.progress };
}
