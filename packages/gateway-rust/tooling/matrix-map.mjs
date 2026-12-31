import { createHash } from 'node:crypto';

import { readFileSync } from 'node:fs';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

function scopedChecks(reviews, read) {
  const pins = JSON.parse(readFileSync(new URL('./review-scopes.json', import.meta.url), 'utf8'));
  const sources = Object.create(null);
  const checks = [];
  const indexes = new Map();
  for (const { item, files, test, exclusionTest } of reviews) {
    const scopes = pins[item] ?? {};
    for (const [path, scope] of Object.entries(scopes)) {
      if (files[path] !== scope.original) continue;
      if (path.includes('/tests/') && !scope.functions.every(fn => fn === test || fn === exclusionTest)) continue;
      if (!/^packages\/gateway-rust\/.*\.rs$/.test(path)
          || path.includes('..') || path.includes('\\')) throw Error('Invalid review scope: ' + path);
      const source = read(path);
      if (createHash('sha256').update(source).digest('hex') === files[path]) continue;
      sources[path] ??= source;
      indexes.set(item + '\0' + path, checks.length);
      checks.push([path, scope, files[path]]);
    }
  }
  if (!checks.length) return () => undefined;
  const script = fileURLToPath(new URL('./review_scope.py', import.meta.url));
  const results = JSON.parse(execFileSync('python3', ['-B', script], {
    input: JSON.stringify({ sources, checks }), encoding: 'utf8',
  }));
  return (item, path) => results[indexes.get(item + '\0' + path)];
}

export function translationMap({ sources, items, read, escape }) {
  const reviews = JSON.parse(read('packages/gateway-rust/docs/matrix-reviews.json'));
  const labels = { red: 'Not translated', blue: 'In progress', green: 'Finished and better than TypeScript' };
  const cells = [
    ['Comparisons', 'Archived project access', 'blue', 'Review archived project access again.'],
    ['Comparisons', 'Activity recipients', 'blue', 'Rust removes duplicate IDs in SQL. Delivery still needs a binary comparison.'],
    ...sources.map(([area, path, status]) => [area, path, status === 'absent' ? 'red' : 'blue',
      'Source review · ' + status + '. ' + ({
        verified: 'Verified parity alone does not establish an advantage.',
        absent: 'No translation recorded in the source ledger.',
        changed: 'The TypeScript source changed after review.',
        unreviewed: 'Ledger entry awaiting translation review.',
        unmapped: 'No ledger entry yet. Translation status needs review.',
        partial: 'Only part of this source is implemented.',
        implemented: 'Implementation recorded. Verification is pending.',
      })[status]]),
    ...items.map(([surface, name, status, file, tests]) => [surface, name,
      status === 'Incomplete' && file === '—' ? 'red' : 'blue',
      [status, file, tests].filter(v => v !== '—').join(' · ')]),
  ];
  const scoped = scopedChecks(reviews, read);
  const seen = new Set();
  for (const { item, advantage, test, execution, files, exclusionTest } of reviews) {
    const matches = cells.filter(([area, name]) => area + ' · ' + name === item);
    if (matches.length !== 1 || seen.has(item)) throw Error('Ambiguous or missing review: ' + item);
    seen.add(item);
    const cell = matches[0];
    const index = cells.indexOf(cell);
    const source = sources[index - 2];
    const route = items[index - 2 - sources.length];
    const paths = Object.keys(files);
    if (!advantage || !test || !execution || !paths.some(p => p.startsWith('packages/gateway/'))
        || !paths.some(p => p.startsWith('packages/gateway-rust/src/') || p.startsWith('packages/gateway-rust/crates/'))
        || !paths.some(p => p.startsWith('packages/gateway-rust/tests/'))
        || paths.some(p => !/^packages\/gateway(-rust)?\//.test(p) || p.includes('..'))) {
      throw Error('Incomplete comparison: ' + item);
    }
    const current = paths.every(path => scoped(item, path) ?? createHash('sha256').update(read(path)).digest('hex') === files[path]);
    const privateEvent = route?.[2] === 'Private event';
    const mappedTest = expected => route[4].split('\n').some(entry => {
      const [file, name, extra] = entry.split(' · ');
      const path = 'packages/gateway-rust/' + file;
      return extra === undefined && name === expected && file.startsWith('tests/')
        && Object.hasOwn(files, path) && read(path).includes('fn ' + name + '(');
    });
    const excluded = privateEvent && exclusionTest && exclusionTest !== test && mappedTest(exclusionTest);
    const covered = (!source || (source[2] === 'verified' && files[source[1]]))
      && (privateEvent ? excluded : !exclusionTest && (!route || (route[2] === 'Mapped' && mappedTest(test))));
    if (current && covered && paths.some(p => p.includes('/tests/') && read(p).includes('fn ' + test + '('))) {
      cell[2] = 'green';
      cell[3] = (privateEvent ? 'Private event · ' : '') + advantage + ' Verified by ' + test + ' · ' + execution;
    } else {
      cell[3] += ' Comparison needs fresh verification.';
    }
  }
  const progress = { completed: cells.filter(c => c[2] === 'green').length, total: cells.length, unit: 'green squares' };
  const attr = text => escape(text).replaceAll('"', '&quot;');
  const legend = Object.entries(labels).map(([color,label]) =>
    `<button data-filter="${color}" aria-pressed="false"><i class="${color}"></i>${label} <b>${cells.filter(c=>c[2]===color).length}</b></button>`).join('');
  const blocks = ['Comparisons','Source files','Interfaces'].map((title,i) => {
    const group = [cells.slice(0,2), cells.slice(2,2+sources.length), cells.slice(2+sources.length)][i];
    return `<div class="block"><h3>${title} <small>${group.length}</small></h3><div class="squares">${group.map(([area,name,color,note]) =>
      `<button tabindex="-1" class="cell ${color}" data-info="${attr(note)}" data-label="${labels[color]}" title="${attr(area+' · '+name)}" aria-label="${attr(name+' · '+labels[color])}"></button>`).join('')}</div></div>`;
  }).join('');
  const html = `<div id="map">
  <h2>All-green goal · ${progress.completed} / ${progress.total} squares</h2>
  <progress aria-label="All-green goal" max="${progress.total}" value="${progress.completed}"></progress>
  <span>${progress.total-progress.completed} remaining</span><div class="legend"><button data-filter="all" aria-pressed="true">All</button>${legend}</div>
  <div class="mapbody"><div class="plots">${blocks}</div>
  <aside><small>SELECTED SQUARE</small><h3 id="cellName"></h3><b id="cellStatus"></b><p id="cellNote"></p>
  <hr>Choose a square for details. Use arrow keys to move. Use the colors above to filter the map. Blue includes parity awaiting evidence of an improvement.</aside></div>
  <p>Each square represents one item in its group. Files and interfaces overlap. Their counts measure different things.</p></div>`;
  return { html, progress };
}

export const mapCss = `
#map{margin-bottom:26px}#map progress{accent-color:#079556;width:max(45%,calc(100% - 155px))}.legend,.squares{display:flex;flex-wrap:wrap;gap:4px}.legend{gap:7px;margin:12px 0 18px}
button{cursor:pointer;color:inherit;font:inherit}.legend button{background:white;border:1px solid #ccd7da;padding:7px 10px;border-radius:6px;display:flex;align-items:center;gap:7px;font-size:14px}
.legend [aria-pressed=true]{border-color:#163848;background:#163848;color:white}.legend b{color:inherit}
i,.cell{display:block;width:14px;aspect-ratio:1;border:0;border-radius:3px;padding:0}
.cell{width:21px}.cell[hidden],.block[hidden]{display:none}
.red{background:#de3947}.green{background:#079556}.blue{background:#3374dc}
.cell:hover,.cell:focus-visible,.cell[aria-current=true]{outline:2px solid #102932;outline-offset:1px}
.mapbody{display:grid;grid-template-columns:minmax(0,1fr) 300px;gap:24px;align-items:start}
.plots,aside{background:white;border:1px solid #dae2e4;border-radius:10px;padding:18px}
aside{position:sticky;top:14px;overflow-wrap:anywhere;font-size:14px}aside small{letter-spacing:.1em}hr{border:none;border-top:1px solid #dae2e4;margin:16px 0}
h3{margin:0 0 10px;font-size:16px}h3 small{font-weight:400;margin-left:6px}.block:not([hidden])~.block{margin-top:22px}
#cellName{margin-top:8px}#cellStatus{display:flex;align-items:center;gap:6px;color:inherit}#cellStatus i{flex:none}
@media(max-width:760px){.mapbody{display:flex;flex-direction:column;gap:8px}.plots{padding:10px;width:100%}.cell{width:24px}aside{width:100%;order:-1;top:0;max-height:30vh;overflow:auto;box-shadow:0 4px 14px #14304912;padding:10px}aside small,aside hr{display:none}aside p{margin:4px 0}#cellName{margin:0 0 3px}}
`;

export const mapScript = `
const map = document.querySelector('#map');
const cells = Array.from(map.querySelectorAll('.cell'));
let selected;
function showCell(cell) {
  if (!cell || selected === cell) return;
  selected?.removeAttribute('aria-current');
  if (selected) selected.tabIndex = -1;
  selected = cell;
  cell.tabIndex = 0;
  cell.setAttribute('aria-current','true');
  map.querySelector('#cellName').textContent = cell.title;
  const swatch = document.createElement('i');
  swatch.className = cell.classList[1];
  map.querySelector('#cellStatus').replaceChildren(swatch, cell.dataset.label);
  map.querySelector('#cellNote').textContent = cell.dataset.info;
  map.querySelector('aside').scrollTop = 0;
}
for (const event of ['focusin','click','mouseover']) {
  map.addEventListener(event, e => showCell(e.target.closest('.cell')));
}
map.querySelectorAll('[data-filter]').forEach(button => button.onclick = () => {
  const color = button.dataset.filter;
  map.querySelectorAll('[data-filter]').forEach(b => b.setAttribute('aria-pressed',String(b===button)));
  for (const cell of cells) cell.hidden = color !== 'all' && !cell.classList.contains(color);
  for (const block of map.querySelectorAll('.block')) {
    const count = block.querySelectorAll('.cell:not([hidden])').length;
    block.hidden = !count;
    block.querySelector('small').textContent = count;
  }
  showCell(cells.find(c => !c.hidden));
});
map.addEventListener('keydown', event => {
  if (!event.target.matches('.cell')) return;
  const visible = cells.filter(c => !c.hidden);
  const pos = visible.indexOf(event.target);
  const columns = Math.max(1, Math.floor((event.target.parentElement.clientWidth+4)/(event.target.offsetWidth+4)));
  const delta = {ArrowLeft:-1, ArrowRight:1, ArrowUp:-columns, ArrowDown:columns}[event.key];
  if (!delta) return;
  event.preventDefault();
  visible[Math.min(visible.length-1,Math.max(0,pos+delta))].focus();
});
showCell(cells[0]);
`;
