import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { createContext, runInContext, runInNewContext } from 'node:vm';
import { collectPageSnapshot } from '../../gateway/src/surfaces/browser-cursor.cjs';

const source = readFileSync(new URL('../src/runtime/preview_inspect.js', import.meta.url), 'utf8');

// Exercise the exact function embedded in the Rust binary. Count DOM operations
// instead of timing a mock, which cannot measure Chromium layout or CDP latency.
function fixture() {
  const work = { bodyScans: 0, textReads: 0, probes: 0, styles: 0, clicks: 0 };
  class HTMLElement {
    constructor(id, localName = 'div', position = 'static', parentElement = null) {
      Object.assign(this, { id, localName, tagName: localName.toUpperCase(), position, parentElement, innerText: id, isConnected: true });
    }
    getBoundingClientRect() { return { x: 5, y: 5, left: 5, top: 5, bottom: 25, right: 65, width: 60, height: 20 }; }
    getAttribute(name) { return name === 'id' ? this.id : this.attrs?.[name] ?? null; }
    hasAttribute(name) { return this.getAttribute(name) !== null; }
    checkVisibility() { return true; }
    contains(el) { return el === this; }
    matches(query) {
      const parts = query.split(',');
      return parts.includes(this.localName)
        || (this.localName === 'a' && this.hasAttribute('href') && parts.includes('a[href]'));
    }
    closest(query) { return this.matches(query) ? this : null; }
    click() { work.clicks++; }
    focus() { document.activeElement = this; }
    dispatchEvent(event) { (this.events ??= []).push(event.type); }
  }
  const button = new HTMLElement('go', 'button');
  const banner = new HTMLElement('cookie-banner', 'div', 'fixed');
  banner.getBoundingClientRect = () => ({ x: 0, y: 600, left: 0, top: 600, bottom: 800, right: 1000, width: 1000, height: 200 });
  const dismiss = new HTMLElement('dismiss', 'button', 'static', banner);
  const frame = new HTMLElement('other-origin', 'iframe');
  Object.defineProperty(frame, 'contentDocument', { get() { assert.fail('entered a child frame'); } });
  const document = {
    title: 'Checkout',
    controls: [button],
    body: { get innerText() { work.textReads++; return 'Checkout'; } },
    covered: false,
    querySelectorAll(query) {
      if (query === 'body *') {
        work.bodyScans++;
        return [...Array(26_000).fill(new HTMLElement('item')), banner];
      }
      if (query.replaceAll(' ', '').startsWith('a,button,input')) return this.controls;
      if (query === '#go') return [button];
      if (query === 'iframe') return [frame];
      return [];
    },
    querySelector(query) { return query === '#go' ? button : null; },
    elementsFromPoint(_x, y) {
      work.probes++;
      return y >= 600 ? [dismiss, banner, this.body] : [frame, this.body];
    },
    elementFromPoint() { return this.covered ? frame : this.controls[0]; },
  };
  const href = 'https://fixture.invalid/';
  const globals = {
    document, location: new URL(href), performance: { timeOrigin: 1 }, URL, CSS: { escape: String }, Element: HTMLElement,
    HTMLElement, HTMLInputElement: class extends HTMLElement {}, HTMLLabelElement: class {},
    HTMLTextAreaElement: class extends HTMLElement {}, HTMLSelectElement: class extends HTMLElement {},
    Event, InputEvent: Event,
    HTMLFormElement: class {}, HTMLAnchorElement: class extends HTMLElement {},
    innerWidth: 1000, innerHeight: 800, scrollX: 0, scrollY: 0,
    getComputedStyle(el) {
      work.styles++;
      return { position: el.position, zIndex: '10', pointerEvents: 'auto' };
    },
  };
  globals.window = globals;
  const inspect = runInNewContext(source + '\ninspectPreview', globals);
  return {
    document, work, button, HTMLElement, globals,
    inspect: (operation, selector = operation ? '#go' : null) => inspect(href, selector, operation),
    reference: () => runInNewContext('(' + collectPageSnapshot.toString() + ')()', globals),
  };
}

const preload = readFileSync(new URL('../src/runtime/preview_mount/obscura_click_guard.js', import.meta.url), 'utf8');

function obscuraFixture(init = preload) {
  const page = fixture();
  const context = createContext(page.globals);
  const marker = '/* JAIT_CLICK_GUARD */ null';
  assert.equal(source.split(marker).length, 2);
  const binding = '__jait_0123456789abcdef0123456789abcdef';
  const run = script => runInContext(script, context);
  if (init) run(init.replace('__JAIT_CLICK_GUARD__', binding));
  // Match Runtime.callFunctionOn. No helper is registered on the page global.
  const call = () => run('(\n' + source.replace(marker, '[' + binding + ']') + '\n)');
  return {
    ...page, run,
    inspect: (operation, selector = '#go') => call()(page.globals.location.href, selector, operation),
  };
}

test('Obscura rejects missing and invalid preloads without writing to the page global', () => {
  for (const preloadSource of ['', 'const __JAIT_CLICK_GUARD__ = null;', 'const __JAIT_CLICK_GUARD__ = {};']) {
    const { inspect, run, work } = obscuraFixture(preloadSource);
    assert.equal(inspect({ kind: 'reviewClick', ticket: 'invalid' }), null);
    assert.equal(inspect({ kind: 'click', ticket: 'invalid', review: {} }), null);
    assert.equal(run("Symbol.for('jait.reviewedControls') in globalThis"), false);
    assert.equal(work.clicks, 0);
  }
});

test('Obscura keeps reviews private and uses a ticket once despite changed page globals', () => {
  const { inspect, run, work, button, document } = obscuraFixture();
  assert.equal(run("Object.getOwnPropertyNames(globalThis).some(k => k.startsWith('__jait_'))"), false);
  run(`
    globalThis[Symbol.for('jait.reviewedControls')] = {
      set() { throw new Error('page received a review'); },
      get() { throw new Error('page received a ticket'); },
    };
    WeakMap.prototype.set = WeakMap.prototype.delete = WeakMap.prototype.get =
      () => { throw new Error('mutated method used'); };
    document.querySelectorAll = () => [];
    JSON.stringify = () => 'same';
  `);
  button.click = () => assert.fail('page click override invoked');
  const review = inspect({ kind: 'reviewClick', ticket: 'private' }).page.clickReview;
  const click = { kind: 'click', ticket: 'private', review: { ...review } };
  assert.equal(inspect({ ...click, ticket: 'other' }), null);
  assert.equal(inspect({ ...click, review: { ...review, label: 'Changed' } }), null);
  document.covered = true;
  document.elementFromPoint = () => button;
  assert.equal(inspect(click), null);
  assert.equal(work.clicks, 0);
  document.covered = false;
  assert.equal(inspect(click).clickApplied, true);
  assert.equal(inspect(click), null);
  assert.equal(work.clicks, 1);
});

test('Obscura binds the reviewed element to its document and latest ticket', () => {
  const { inspect, work, document, HTMLElement } = obscuraFixture();
  const selector = 'role=button[name="go"]';
  const review = inspect({ kind: 'reviewClick', ticket: 'earlier' }, selector).page.clickReview;
  const current = inspect({ kind: 'reviewClick', ticket: 'newer' }, selector).page.clickReview;
  const click = { kind: 'click', ticket: 'newer', review: current };
  assert.equal(inspect({ ...click, ticket: 'earlier', review }, selector), null);
  assert.equal(obscuraFixture().inspect(click, selector), null);
  document.controls[0] = new HTMLElement('go', 'button');
  assert.equal(inspect(click, selector), null);
  assert.equal(work.clicks, 0);
});

test('Obscura rechecks link attributes when a page shadows the destination getter', () => {
  const { inspect, work, document, globals } = obscuraFixture();
  const link = new globals.HTMLAnchorElement('read', 'a');
  document.controls[0] = link;
  document.baseURI = globals.location.href;
  link.href = 'https://fixture.invalid/start';
  link.attrs = { href: '/start' };
  const selector = 'role=link[name="read"]';
  const review = inspect({ kind: 'reviewClick', ticket: 'link' }, selector).page.clickReview;
  link.attrs.href = '/changed';
  assert.equal(inspect({ kind: 'click', ticket: 'link', review }, selector), null);
  assert.equal(inspect({ kind: 'reviewClick', ticket: 'new' }, selector), null);
  assert.equal(work.clicks, 0);
});

test('snapshot suggestions escape identifiers on engines without CSS.escape', () => {
  const { globals, button, inspect } = fixture();
  delete globals.CSS;
  button.id = '0 a"';
  const id = inspect().page.elements[0].selectors.find(item => item.kind === 'id');
  assert.equal(id.selector, '#\\30 \\20 a\\22 ');
});

test('snapshot finds a late cookie banner with bounded viewport work', t => {
  const { inspect, work } = fixture();
  const { page } = inspect();
  t.diagnostic(JSON.stringify(work));
  assert.equal(page.obstruction.topLayer.length, 1);
  assert.equal(page.obstruction.topLayer[0].id, 'cookie-banner');
  assert.equal(page.visualContent.iframe, true);
  assert.equal(work.bodyScans, 0);
  assert.ok(work.probes > 0 && work.probes <= 21);
  assert.ok(work.styles <= 5, 'repeated viewport hits should share style checks');
});

test('click review skips the page scan and preserves hit testing and single-use approval', t => {
  const { document, inspect, work } = fixture();
  const { page } = inspect({ kind: 'reviewClick', ticket: 'original' });
  t.diagnostic(JSON.stringify(work));
  assert.equal(page.clickReview.kind, 'control');
  assert.deepEqual(work, { bodyScans: 0, textReads: 0, probes: 0, styles: 0, clicks: 0 });
  const click = { kind: 'click', review: page.clickReview, ticket: 'original' };
  assert.equal(inspect({ ...click, ticket: 'wrong' }), null);
  document.covered = true;
  assert.equal(inspect(click), null);
  document.covered = false;
  assert.equal(inspect(click).clickApplied, true);
  assert.equal(inspect(click), null);
  assert.equal(work.clicks, 1);
});

test('both collectors find the same banner, iframe and control on the same fixture', t => {
  const rust = fixture();
  const ts = fixture();
  const page = rust.inspect().page;
  const reference = ts.reference();
  for (const result of [page, reference]) {
    assert.equal(result.obstruction.topLayer[0].id, 'cookie-banner');
    assert.equal(result.visualContent.iframe, true);
    assert.equal(result.elements[0].name, 'go');
    assert.equal(result.text, 'Checkout');
  }
  t.diagnostic(JSON.stringify({ rust: rust.work, typescript: ts.work }));
  assert.ok(rust.work.probes < ts.work.probes);
});

test('role selectors from snapshots work for diagnostics and a single reviewed click', () => {
  const { inspect, button, work, document, HTMLElement } = fixture();
  button.id = '';
  button.innerText = 'Save "draft"';
  const selector = inspect().page.elements[0].selector;
  assert.ok(selector.startsWith('role=button'));
  assert.equal(inspect(null, selector).target.found, true);
  const review = { kind: 'reviewClick', ticket: 'grant' };
  const duplicate = new HTMLElement('', 'button');
  duplicate.innerText = button.innerText;
  document.controls.push(duplicate);
  assert.equal(inspect(review, selector), null);
  document.controls.pop();
  const { page } = inspect(review, selector);
  const click = { kind: 'click', review: page.clickReview, ticket: 'grant' };
  document.controls.push(duplicate);
  assert.equal(inspect(click, selector), null);
  document.controls.pop();
  assert.equal(inspect(click, selector).clickApplied, true);
  assert.equal(inspect(click, selector), null);
  assert.equal(work.clicks, 1);
});

test('a late label can be selected without returning unrelated page text or controls', () => {
  const { inspect, button, work, document, HTMLElement } = fixture();
  document.controls = Array.from({ length: 60 }, (_, i) => new HTMLElement('Extra ' + i, 'button'));
  button.innerText = 'Save draft';
  document.controls.push(button);
  const { page } = inspect({ kind: 'fastClickSnapshot', target: 'Click Save draft' }, null);
  assert.equal(page.elements.length, 1);
  assert.equal(page.elements[0].name, 'Save draft');
  assert.equal(page.text, undefined);
  assert.equal(work.probes + work.textReads + work.bodyScans, 0);
});

test('snapshot role selectors allow filling a text field but reject replacements and passwords', () => {
  const { globals, document, inspect } = fixture();
  const field = new globals.HTMLInputElement('email', 'input');
  field.type = 'email';
  document.controls = [field];
  const selector = inspect().page.elements[0].selector;
  const fill = { kind: 'fill', value: 'sample@example.test' };
  const result = inspect(fill, selector);
  assert.equal(field.value, fill.value);
  assert.deepEqual(field.events, ['input']);
  assert.ok(!JSON.stringify(result).includes(fill.value));
  field.type = 'password';
  assert.equal(inspect(fill, selector), null);
  field.type = 'email';
  field.focus = () => { document.controls = [new globals.HTMLInputElement('email', 'input')]; };
  assert.equal(inspect(fill, selector), null);
  assert.deepEqual(field.events, ['input']);
});

test('a select with 200 choices exposes a bounded list and accepts a unique enabled value', () => {
  const { globals, document, inspect, HTMLElement } = fixture();
  const select = new globals.HTMLSelectElement('city', 'select');
  select.options = Array.from({ length: 200 }, (_, index) =>
    Object.assign(new HTMLElement('city-' + index, 'option'), { index, value: String(index) }));
  document.controls = [select];
  const { selector, options } = inspect().page.elements[0];
  assert.equal(options.length, 30);
  const choice = { kind: 'select', value: '199' };
  assert.equal(inspect(choice, selector).page.interactionApplied, true);
  assert.equal(select.selectedIndex, 199);
  assert.deepEqual(select.events, ['input', 'change']);
  select.options[199].matches = query => query === ':disabled';
  assert.equal(inspect(choice, selector), null);
  select.options[3].value = '199';
  assert.equal(inspect(choice, selector), null);
  assert.deepEqual(select.events, ['input', 'change']);
});

test('password mode fills only a stable password field without returning its value', () => {
  const { globals, document, inspect } = fixture();
  const field = new globals.HTMLInputElement('login', 'input');
  field.type = 'password';
  document.controls = [field];
  const selector = inspect().page.elements[0].selector;
  const fill = { kind: 'fill', value: 'sample-password', password: true };
  const inputEvents = [];
  globals.InputEvent = class extends Event {
    constructor(type, options) { super(type, options); inputEvents.push(options.data); }
  };
  Object.defineProperty(document.body, 'innerText', { get() { return field.value; } });
  const result = inspect(fill, selector);
  assert.deepEqual(inputEvents, [null]);
  assert.equal(result.page.text, undefined);
  assert.equal(result.page.interactionApplied, true);
  assert.equal(field.value, fill.value);
  assert.deepEqual(field.events, ['input']);
  assert.ok(!JSON.stringify(result).includes(fill.value));
  field.value = '';
  field.focus = () => { field.type = 'text'; };
  assert.equal(inspect(fill, selector), null);
  for (const type of ['text', 'file', 'hidden', 'email']) {
    field.type = type;
    assert.equal(inspect(fill, selector), null, type);
  }
  field.type = 'password';
  field.readOnly = true;
  assert.equal(inspect(fill, selector), null);
  field.readOnly = false;
  document.controls.push(Object.assign(new globals.HTMLInputElement('login', 'input'), { type: 'password' }));
  assert.equal(inspect(fill, selector), null);
  assert.deepEqual(inputEvents, [null]);
  assert.equal(field.value, '');
  assert.deepEqual(field.events, ['input']);
});
