// A fixed CDP function evaluated on the owned main frame.
// Keep selectors as arguments and never read user-entered field values.
// oxlint-disable-next-line no-unused-vars -- Chromium invokes this declaration via Runtime.callFunctionOn.
function inspectPreview(expectedUrl, requestedSelector, operation) {
  'use strict';
  if (location.href !== expectedUrl) return null;
  let guard = null;
  if (operation?.kind === 'reviewClick' || operation?.kind === 'click') {
    if (typeof operation.ticket !== 'string' || !operation.ticket) return null;
    // The Obscura bridge supplies a lexical reference. Missing or invalid
    // preloads must never fall back to Chromium's isolated-world storage.
    try {
      const provided = /* JAIT_CLICK_GUARD */ null;
      if (provided !== null) {
        guard = provided[0];
        if (guard?.version !== 1) return null;
      }
    } catch { return null; }
  }
  const queryAll = guard ? guard.queryAll : query => document.querySelectorAll(query);
  const cssEscape = value => typeof globalThis.CSS?.escape === 'function'
    ? CSS.escape(value)
    : value.replace(/^[0-9]|[^a-zA-Z0-9_]/gu, c => '\\' + c.codePointAt(0).toString(16) + ' ');

  // Normalize first, then slice (as TS normalize+slice call sites do):
  // pre-slicing could cut away real content behind long whitespace runs.
  const text = (value, limit = 160) => (value ?? '').replace(/\s+/g, ' ').trim().slice(0, limit);
  const visible = (el) => {
    const rect = el.getBoundingClientRect();
    return rect.width > 0 && rect.height > 0
      && el.checkVisibility({ opacityProperty: true, visibilityProperty: true });
  };
  const dialogQuery = 'dialog[open], [role="dialog"], [role="alertdialog"], [aria-modal="true"]';
  const dialogTitle = (el) => text(el.getAttribute('aria-label')
    ?? document.getElementById(el.getAttribute('aria-labelledby') ?? '')?.textContent
    ?? el.querySelector('h1,h2,h3,[data-dialog-title]')?.textContent
    ?? el.innerText, 200);
  const controls = 'a,button,input:not([type="hidden"]),textarea,select,summary,[role],[tabindex],[onclick],[contenteditable="true"]';
  const identityOf = (el) => {
    const tagName = el.localName;
    const role = el.getAttribute('role') ?? ({ a: 'link', textarea: 'textbox' })[tagName]
      ?? (tagName === 'input' ? (el.type === 'checkbox' ? 'checkbox' : 'textbox') : tagName);
    const inner = text(el.innerText ?? el.textContent, 200);
    const name = text(el.getAttribute('aria-label') ?? el.getAttribute('aria-labelledby') ?? el.getAttribute('name')
      ?? el.getAttribute('title') ?? el.getAttribute('placeholder') ?? inner, 200);
    return { tagName, role, inner, name };
  };
  const quote = (value) => value.replace(/"/g, '\\"');
  const roleSelector = (role, name) => 'role=' + role + '[name="' + quote(name) + '"]';
  // Snapshot role selectors are data, not CSS. Resolve by the exact identity
  // used to produce them, without interpolating page text into a CSS query.
  const uniqueTarget = (selector) => {
    if (!selector.startsWith('role=')) {
      try {
        const matches = queryAll(selector);
        return matches.length === 1 ? matches[0] : null;
      } catch { return null; }
    }
    const candidates = queryAll(controls);
    if (candidates.length > 10000) return null;
    let found = null;
    for (const candidate of candidates) {
      const { role, name } = identityOf(candidate);
      if (!name || roleSelector(role, name) !== selector) continue;
      if (found) return null;
      found = candidate;
    }
    return found;
  };
  const describe = (el, identity = identityOf(el)) => {
    const { tagName, role, inner, name } = identity;
    const id = el.id && el.id.length <= 96 ? el.id : undefined;
    const testId = el.getAttribute('data-testid');
    // Mirror TS buildSelectors so fast-click can prefer stable identities
    // (testId, then id, then role) over the bare-tag fallback above.
    const suggestions = [];
    const pushSel = (kind, value, sel) => {
      if (!value || !sel || suggestions.some((item) => item.selector === sel)) return;
      suggestions.push({ kind, value: text(value, 200), selector: sel });
    };
    const fieldName = el.getAttribute('name');
    const placeholderAttr = el.getAttribute('placeholder');
    if (role && name) pushSel('role', `${role}:${name}`, roleSelector(role, name));
    if (fieldName) pushSel('name', fieldName, `${tagName}[name="${quote(fieldName)}"]`);
    if (placeholderAttr) pushSel('placeholder', placeholderAttr, `${tagName}[placeholder=${cssEscape(placeholderAttr)}]`);
    if (testId) pushSel('testId', testId, `[data-testid="${quote(testId)}"]`);
    if (id) pushSel('id', id, `#${cssEscape(id)}`);
    const css = id
      ? `#${cssEscape(id)}`
      : testId
        ? `${tagName}[data-testid="${quote(testId)}"]`
        : `${tagName}${fieldName ? `[name="${quote(fieldName)}"]` : ''}`;
    pushSel('css', css, css);
    // Mirror TS serializeElement: the primary selector is the first
    // suggestion (textarea prefers id, then placeholder, then name),
    // and select/tab/radio/checkbox elements carry a selected value.
    const selector = (tagName === 'textarea'
      ? suggestions.find((item) => item.kind === 'id')
        ?? suggestions.find((item) => item.kind === 'placeholder')
        ?? suggestions.find((item) => item.kind === 'name')
      : undefined)?.selector ?? suggestions[0]?.selector;
    const selectedValue = tagName === 'select'
      ? text(Array.from(el.selectedOptions ?? []).map((option) => option.textContent ?? option.value ?? '').join(', '), 200)
      : role === 'tab' || role === 'radio' || role === 'checkbox'
        ? String(el.getAttribute('aria-selected') === 'true' || el.getAttribute('aria-checked') === 'true' || el.checked === true)
        : undefined;
    return {
      role, tagName, name, text: inner, selector,
      id: el.getAttribute('id') ?? undefined,
      testId: el.getAttribute('data-testid') ?? undefined,
      value: selectedValue,
      selected: el.selected === true || el.checked === true || el.getAttribute('aria-selected') === 'true',
      inputType: tagName === 'input' ? String(el.type ?? 'text').toLowerCase() : undefined,
      selectors: suggestions,
      readOnly: el.readOnly === true,
      options: tagName === 'select' ? Array.from(el.options).slice(0, 30).map((option) => ({
        value: String(option.value).slice(0, 200),
        label: text(option.textContent, 200),
        disabled: option.disabled === true || option.parentElement?.disabled === true,
      })) : undefined,
      placeholder: text(el.getAttribute('placeholder')) || undefined,
      disabled: el.disabled === true || el.getAttribute('aria-disabled') === 'true',
      active: el === document.activeElement,
    };
  };
  if (operation?.kind === 'fastClickSnapshot') {
    if (typeof operation.target !== 'string') return null;
    const normalizeMatch = (value) => value.toLocaleLowerCase().replace(/[^\p{L}\p{N}]+/gu, ' ').trim();
    const intent = ` ${normalizeMatch(operation.target)} `;
    const clickRoles = new Set(['button', 'link', 'checkbox', 'radio', 'menuitem', 'menuitemcheckbox', 'menuitemradio', 'switch', 'tab']);
    const elements = [];
    for (const el of document.querySelectorAll('a,button,input,[role],[onclick],[tabindex]')) {
      if (!(el instanceof HTMLElement) || el.matches(':disabled,[aria-disabled="true"]')) continue;
      const identity = identityOf(el);
      const { tagName, role, name, inner } = identity;
      if (!clickRoles.has(role.toLowerCase()) && tagName !== 'button' && tagName !== 'a') continue;
      const label = name || inner;
      if (label.length >= 200) continue;
      const match = normalizeMatch(label);
      if (!match || !intent.includes(` ${match} `) || !visible(el)) continue;
      const { selectors } = describe(el, identity);
      elements.push({ tagName, role, name, text: inner, selectors });
      // A 32nd visible match lets the gateway reject overflow and ambiguity.
      if (elements.length === 32) break;
    }
    return { page: {
      interactionApplied: true,
      url: location.href,
      documentTimeOrigin: performance.timeOrigin,
      elements,
    }, target: null };
  }
  // Keep the identity check and the effect in the same call.
  // The page can replace a control from a focus handler, so check it again.
  if (operation?.kind === 'reviewClick' || operation?.kind === 'click') {
    // Only Chromium has a truly separate JavaScript world for this script.
    const tickets = guard ? null : (globalThis[Symbol.for('jait.reviewedControls')] ??= new WeakMap());
    const candidates = 'button,a[href],summary,input[type="button"],input[type="submit"],input[type="reset"],input[type="image"],input[type="checkbox"],input[type="radio"],label,[role="button"]';
    if (!requestedSelector) return null;
    const el = uniqueTarget(requestedSelector);
    const labelOf = el => text(
      el.getAttribute('aria-label')
        || el.innerText
        || (el instanceof HTMLInputElement && ['button', 'submit', 'reset'].includes(el.type)
          ? el.value || el.getAttribute('value')
          : el instanceof HTMLInputElement && el.type === 'image'
            ? el.getAttribute('alt')
            : null)
        || el.getAttribute('title')
        // TS describeClick falls back to the tag name so an unlabeled
        // control still gets a reviewable label instead of a refusal.
        || el.tagName,
      200,
    );
    if (!(el instanceof HTMLElement) || !el.matches(candidates) || !visible(el) || !el.isConnected
        || el.matches(':disabled,[aria-disabled="true"],textarea,select,option,output')
        // A role alone cannot make a native field safe.
        || (el instanceof HTMLInputElement && !['button', 'submit', 'reset', 'image', 'checkbox', 'radio'].includes(el.type))
        || (el instanceof HTMLLabelElement && (!el.control || !(el.control instanceof HTMLElement)
          || !el.control.matches(candidates) || !visible(el.control) || !el.control.isConnected
          || el.control.matches(':disabled,[aria-disabled="true"]')
          || (el.control instanceof HTMLInputElement
            && !['checkbox', 'radio', 'button', 'submit', 'reset', 'image'].includes(el.control.type))))
        || el.closest('[inert], [hidden], [aria-hidden="true"]') || el.isContentEditable) return null;
    let rect = el.getBoundingClientRect();
    // TS prepareCursorClick: scroll the target into view first when any
    // part of it lies outside the viewport, then hit-test the fresh rect.
    if (rect.bottom < 0 || rect.right < 0 || rect.top > innerHeight || rect.left > innerWidth
      || rect.top < 0 || rect.left < 0 || rect.bottom > innerHeight || rect.right > innerWidth) {
      el.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
      rect = el.getBoundingClientRect();
    }
    const hit = document.elementFromPoint(rect.x + rect.width / 2, rect.y + rect.height / 2);
    if (!hit || !el.contains(hit) || hit.closest(candidates) !== el) return null;
    const identity = describe(el);
    const expected = operation.expected;
    if (expected && (expected.documentUrl !== location.href || expected.documentTimeOrigin !== performance.timeOrigin
        || expected.tagName !== identity.tagName || expected.name !== identity.name || expected.text !== identity.text
        // TS matchesGuard: a falsy guard inputType (absent, null, "")
        // skips the type check entirely.
        || (expected.inputType && expected.inputType !== identity.inputType))) return null;
    const selector = requestedSelector;
    if (uniqueTarget(selector) !== el || !labelOf(el)) return null;
    const link = el instanceof HTMLAnchorElement;
    // A label's default action activates its associated control.
    const control = el instanceof HTMLLabelElement ? el.control : el;
    if (control.closest('[inert], [hidden], [aria-hidden="true"]') || control.isContentEditable) return null;
    const form = control.form instanceof HTMLFormElement ? control.form : null;
    const submits = form && ['submit', 'image'].includes(control.type);
    if (el.closest('a[href]') && !link) return null;
    const fields = submits ? Array.from(form.elements).filter(field => field.name && !field.matches(':disabled')).slice(0, 100).map(field => {
      const kind = String(field.type ?? '').toLowerCase();
      const privateValue = /password|hidden|file/.test(kind) || /password|token|secret|auth|otp|card|cvv/i.test(`${field.name} ${field.autocomplete ?? ''}`);
      const value = privateValue ? '[protected]' : ['checkbox', 'radio'].includes(kind) && !field.checked ? '[unchecked]' : String(field.value ?? '').slice(0, 1000);
      return { name: field.name.slice(0, 200), value };
    }) : null;
    const target = link ? el.target : submits ? (control.formTarget || form.target) : '';
    if ((link || submits) && ((target && target !== '_self') || document.querySelector('base[target]'))) return null;
    const destination = new URL(link ? el.href : submits ? (control.hasAttribute('formaction') ? control.formAction : form.action) : location.href);
    if (!['http:', 'https:'].includes(destination.protocol)
        || destination.username || destination.password) return null;
    const clickReview = {
      selector, documentUrl: location.href, documentTimeOrigin: performance.timeOrigin,
      label: labelOf(el), tagName: identity.tagName, name: identity.name, text: identity.text,
      type: el.getAttribute('type'), role: identity.role, kind: submits ? 'submit' : link ? 'link' : 'control',
      destination: destination.href, method: submits ? (control.getAttribute('formmethod') || form.method || 'get').toUpperCase() : null,
      fields, download: link && el.hasAttribute('download'),
      checked: control instanceof HTMLInputElement ? control.checked : null,
      activatedTag: control.localName, activatedType: control.type ?? null,
    };
    if (operation.kind === 'reviewClick') {
      // Approval consumes only this review. A full snapshot here would
      // scan the page twice and could expose unrelated content.
      if (location.href !== expectedUrl) return null;
      if (guard) {
        if (!guard.ready(el, candidates)) return null;
        if (!guard.review(el, control, form, operation.ticket, clickReview)) return null;
      } else {
        tickets.set(el, { ticket: operation.ticket, control, form });
      }
      return { page: { url: location.href, interactionApplied: true, clickReview }, target: null };
    } else if (guard) {
      return guard.activate(el, control, form, operation.ticket, clickReview, operation.review, candidates)
        ? { clickApplied: true } : null;
    } else {
      const prior = tickets.get(el);
      if (!prior || prior.ticket !== operation.ticket || prior.control !== control || prior.form !== form || !operation.review
          || !Object.keys(clickReview).every(key => JSON.stringify(operation.review[key]) === JSON.stringify(clickReview[key]))) return null;
      tickets.delete(el);
      el.click();
      // The signed-off action is complete. Capture the resulting document
      // separately, since navigation can invalidate this execution context.
      return { clickApplied: true };
    }
  } else if (operation?.kind === 'scroll') {
    if (!Number.isFinite(operation.x) || !Number.isFinite(operation.y)) return null;
    window.scrollTo({ left: operation.x, top: operation.y, behavior: 'instant' });
  } else if (operation) {
    const { kind, value, expected } = operation;
    if (!requestedSelector || typeof value !== 'string') return null;
    const unique = () => uniqueTarget(requestedSelector);
    const el = unique();
    const valid = () => {
      if (!el || !el.isConnected || location.href !== expectedUrl || !visible(el)
          || el.matches(':disabled,[aria-disabled="true"]') || el.closest('[inert]') || el.readOnly) return false;
      if (!expected) return true;
      const identity = describe(el);
      return expected.documentUrl === location.href && expected.documentTimeOrigin === performance.timeOrigin
        && expected.tagName === identity.tagName && expected.name === identity.name && expected.text === identity.text
        && (!expected.inputType || el.type === expected.inputType);
    };
    if (!valid()) return null;
    if (kind === 'fill') {
      const editable = () => operation.password === true
        ? el instanceof HTMLInputElement && el.type === 'password'
        : el instanceof HTMLTextAreaElement || (el instanceof HTMLInputElement
          && ['text', 'search', 'email', 'tel', 'url', 'number'].includes(el.type));
      if (expected?.option || !editable()) return null;
      el.focus();
      if (unique() !== el || !valid() || !editable() || document.activeElement !== el) return null;
      // Set through the native prototype setter so framework value
      // trackers (React controlled inputs) observe the change, as with
      // Playwright's fill; fall back to plain assignment if unavailable.
      const proto = el instanceof HTMLTextAreaElement
        ? window.HTMLTextAreaElement.prototype
        : window.HTMLInputElement.prototype;
      const setter = Object.getOwnPropertyDescriptor(proto, 'value')?.set;
      if (setter) setter.call(el, value); else el.value = value;
      el.dispatchEvent(new InputEvent('input', {
        bubbles: true, composed: true, inputType: 'insertText', data: operation.password ? null : value,
      }));
      // A page may copy the field into a label or validation message on input.
      // Acknowledge the fill without reading back the changed document.
      if (operation.password) {
        if (location.href !== expectedUrl) return null;
        return { page: { url: location.href, documentTimeOrigin: performance.timeOrigin, interactionApplied: true }, target: null };
      }
    } else if (kind === 'select') {
      if (!(el instanceof HTMLSelectElement)) return null;
      const options = Array.from(el.options).filter(opt => opt.value === value);
      if (options.length !== 1 || options[0].matches(':disabled')) return null;
      // TS matchesGuard: the recorded (pre-action) option must still
      // exist and be enabled; the newly selected value may differ.
      if (expected?.option && !Array.from(el.options).some(opt => opt.value === expected.option.value
          && text(opt.textContent, 200) === expected.option.label
          && !opt.disabled && !opt.parentElement?.disabled)) return null;
      // Native prototype setter, as in the fill branch above, so
      // framework value trackers on controlled selects observe the change.
      const selectSetter = Object.getOwnPropertyDescriptor(
        window.HTMLSelectElement.prototype, 'value')?.set;
      if (selectSetter) selectSetter.call(el, value); else el.selectedIndex = options[0].index;
      el.dispatchEvent(new Event('input', { bubbles: true, composed: true }));
      el.dispatchEvent(new Event('change', { bubbles: true }));
    } else return null;
  }
  if (location.href !== expectedUrl) return null;
  const visibleElements = (query, limit) => {
    const selected = [];
    const matches = document.querySelectorAll(query);
    for (let index = 0; index < Math.min(matches.length, 1000) && selected.length < limit; index++) {
      if (visible(matches[index])) selected.push(matches[index]);
    }
    return selected;
  };
  const dialogElements = visibleElements(dialogQuery, 10);
  const dialogs = dialogElements.map((el) => ({
    ...describe(el), title: dialogTitle(el), ariaModal: el.matches(':modal,[aria-modal="true"]'),
    open: el.hasAttribute('open') || el.getAttribute('aria-hidden') !== 'true',
  }));
  const dialogSet = new Set(dialogElements);
  // Sample the viewport, including the edges where late-mounted consent
  // banners commonly appear. Bound both the hit stacks and ancestor walks.
  const layers = dialogElements.slice(0, 6);
  const checked = new Set(dialogElements);
  if (innerWidth > 0 && innerHeight > 0) {
    points: for (const fy of [0.98, 0.02, 0.5, 0.18, 0.34, 0.66, 0.82]) {
      for (const fx of [0.5, 0.17, 0.83]) {
        if (layers.length >= 6 || checked.size >= 256) break points;
        const hits = document.elementsFromPoint(innerWidth * fx, innerHeight * fy);
        for (const hit of hits.slice(0, 12)) {
          for (let el = hit; el && el !== document.body && el !== document.documentElement; el = el.parentElement) {
            if (layers.length >= 6 || checked.size >= 256) break points;
            if (checked.has(el)) break;
            checked.add(el);
            const style = getComputedStyle(el);
            if ((style.position === 'fixed' || style.position === 'sticky')
                && style.pointerEvents !== 'none' && visible(el)) layers.push(el);
          }
        }
      }
    }
  }
  const topLayer = layers.map((el) => ({
    ...describe(el), reason: dialogSet.has(el) ? 'open dialog' : 'fixed or sticky overlay',
    zIndex: Number.parseInt(getComputedStyle(el).zIndex, 10) || 0,
  }));
  const page = {
    interactionApplied: Boolean(operation),
    url: location.href,
    title: text(document.title, 512),
    text: text(document.body?.innerText, 12000),
    documentTimeOrigin: performance.timeOrigin,
    scrollPosition: { x: scrollX, y: scrollY, height: innerHeight },
    elements: visibleElements(controls, 40).map(el => describe(el)),
    visualContent: { canvas: visibleElements('canvas', 1).length > 0, iframe: visibleElements('iframe', 1).length > 0 },
    activeElement: document.activeElement && !document.activeElement.matches('body,html') ? { ...describe(document.activeElement), type: document.activeElement.getAttribute('type') ?? undefined, isContentEditable: document.activeElement.isContentEditable === true } : null,
    dialogs,
    obstruction: {
      hasModal: dialogs.some((dialog) => dialog.ariaModal), dialogCount: dialogs.length,
      activeDialogTitle: dialogs[0]?.title ?? null, topLayer,
      notes: [dialogs.length ? `${dialogs.length} dialog(s) visible.` : 'No visible dialogs detected.',
        topLayer.length ? 'Top-layer obstruction diagnostics are heuristic and should be confirmed with a hit test when an action fails.'
          : 'No likely top-layer blockers detected from static DOM inspection.'],
    },
  };
  if (!requestedSelector) return { page, target: null };
  let element;
  try {
    element = requestedSelector.startsWith('role=')
      ? uniqueTarget(requestedSelector)
      : document.querySelector(requestedSelector);
  } catch { /* Invalid CSS matches nothing. */ }
  if (!element) return { page, target: { selector: requestedSelector, found: false } };
  const rect = element.getBoundingClientRect();
  const hit = document.elementFromPoint(
    Math.min(Math.max(rect.left + rect.width / 2, 0), innerWidth - 1),
    Math.min(Math.max(rect.top + rect.height / 2, 0), innerHeight - 1),
  );
  const intercepted = hit && hit !== element && !element.contains(hit) ? hit : null;
  const dialog = element.closest(dialogQuery);
  return { page, target: {
    ...describe(element), found: true, visible: visible(element),
    offscreen: rect.bottom < 0 || rect.right < 0 || rect.top > innerHeight || rect.left > innerWidth,
    obscured: Boolean(intercepted),
    obstructionReason: intercepted ? 'Another element is receiving pointer hits at the target center point.' : undefined,
    interceptedBy: intercepted ? { ...describe(intercepted), reason: 'hit-test interceptor' } : null,
    inDialog: Boolean(dialog), dialogTitle: dialog ? dialogTitle(dialog) : null,
  } };
}
