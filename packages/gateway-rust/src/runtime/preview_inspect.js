// A fixed CDP function evaluated in an isolated world on the owned main frame.
// Keep selectors as arguments and never read user-entered field values.
// oxlint-disable-next-line no-unused-vars -- Chromium invokes this declaration via Runtime.callFunctionOn.
function inspectPreview(expectedUrl, requestedSelector, operation) {
  if (location.href !== expectedUrl) return null;

  const text = (value, limit = 160) => (value ?? '').slice(0, limit * 2).replace(/\s+/g, ' ').trim().slice(0, limit);
  const visible = (el) => {
    const rect = el.getBoundingClientRect();
    return rect.width > 0 && rect.height > 0
      && el.checkVisibility({ opacityProperty: true, visibilityProperty: true });
  };
  const dialogQuery = 'dialog[open], [role="dialog"], [role="alertdialog"], [aria-modal="true"]';
  const dialogTitle = (el) => text(el.getAttribute('aria-label')
    ?? document.getElementById(el.getAttribute('aria-labelledby'))?.textContent
    ?? el.querySelector('h1,h2,h3,[data-dialog-title]')?.textContent
    ?? el.innerText);
  const describe = (el) => {
    const tagName = el.localName;
    const role = text(el.getAttribute('role')) || ({ a: 'link', textarea: 'textbox' })[tagName]
      || (tagName === 'input' ? (el.type === 'checkbox' ? 'checkbox' : 'textbox') : tagName);
    const inner = text(el.innerText ?? el.textContent);
    const name = text(el.getAttribute('aria-label') ?? el.getAttribute('aria-labelledby') ?? el.getAttribute('name')
      ?? el.getAttribute('title') ?? el.getAttribute('placeholder') ?? inner);
    const id = el.id && el.id.length <= 96 ? el.id : undefined;
    const testId = el.getAttribute('data-testid');
    const selector = id ? `#${CSS.escape(id)}`
      : testId && testId.length <= 96 ? `[data-testid=${CSS.escape(testId)}]`
      : CSS.escape(tagName);
    return {
      role, tagName, name, text: inner, selector,
      inputType: tagName === 'input' ? el.type : undefined,
      selectors: [{ kind: id ? 'id' : 'css', value: id ?? selector, selector }],
      readOnly: el.readOnly === true,
      options: tagName === 'select' ? Array.from({ length: Math.min(el.options.length, 30) }, (_, index) => {
        const option = el.options[index];
        return option.value.length > 200 || option.label.length > 200 ? null
          : { value: option.value, label: text(option.textContent, 200), disabled: option.matches(':disabled') };
      }).filter(Boolean) : undefined,
      placeholder: text(el.getAttribute('placeholder')) || undefined,
      disabled: el.disabled === true || el.getAttribute('aria-disabled') === 'true',
      active: el === document.activeElement,
    };
  };
  // Keep the identity check and the effect in the same isolated-world call.
  // The page can replace a control from a focus handler, so check it again.
  let clickReview;
  if (operation?.kind === 'reviewClick' || operation?.kind === 'click') {
    // This WeakMap lives in the gateway's isolated world. A visually identical
    // replacement element does not inherit approval from the original node.
    const tickets = globalThis[Symbol.for('jait.reviewedControls')] ??= new WeakMap();
    const candidates = 'button,a[href],summary,input[type="button"],input[type="submit"],input[type="checkbox"],input[type="radio"],[role="button"]';
    const byLabel = !requestedSelector && operation.kind === 'reviewClick';
    const matches = document.querySelectorAll(byLabel ? candidates : requestedSelector);
    if (!matches.length || matches.length > 1000) return null;
    const labelOf = el => text(el.getAttribute('aria-label') || el.innerText || el.getAttribute('title'), 200);
    const labels = byLabel ? Array.from(matches).filter(el => visible(el)
      && labelOf(el) === operation.target.trim().replace(/\s+/g, ' ')) : matches;
    if (labels.length !== 1) return null;
    const el = labels[0];
    if (!(el instanceof HTMLElement) || !el.matches(candidates) || !visible(el) || !el.isConnected
        || el.matches(':disabled,[aria-disabled="true"],textarea,select,option,output')
        // A role alone cannot make a native field safe. Label activation can
        // forward the click to an unrelated (even hidden) control.
        || (el instanceof HTMLInputElement && !['button', 'submit', 'checkbox', 'radio'].includes(el.type))
        || (el instanceof HTMLButtonElement && el.type === 'reset')
        || el.closest('label')
        || el.closest('[inert], [hidden], [aria-hidden="true"]') || el.isContentEditable) return null;
    const rect = el.getBoundingClientRect();
    const hit = document.elementFromPoint(rect.x + rect.width / 2, rect.y + rect.height / 2);
    if (!hit || !el.contains(hit) || hit.closest(candidates) !== el) return null;
    const identity = describe(el);
    const expected = operation.expected;
    if (expected && (expected.documentUrl !== location.href || expected.documentTimeOrigin !== performance.timeOrigin
        || expected.tagName !== identity.tagName || expected.name !== identity.name || expected.text !== identity.text
        || (expected.inputType !== undefined && expected.inputType !== identity.inputType))) return null;
    const selector = requestedSelector || identity.selector;
    const resolved = document.querySelectorAll(selector);
    if (resolved.length !== 1 || resolved[0] !== el || !labelOf(el)) return null;
    const link = el instanceof HTMLAnchorElement;
    const submits = el.form instanceof HTMLFormElement && el.type === 'submit';
    if (el.closest('a[href]') && !link) return null;
    if (link && (el.hasAttribute('download') || el.hasAttribute('ping'))) return null;
    if (submits && Array.from(el.form.elements).some(field => field.name && !field.matches(':disabled'))) return null;
    const target = link ? el.target : submits ? (el.formTarget || el.form.target) : '';
    if ((link || submits) && ((target && target !== '_self') || document.querySelector('base[target]'))) return null;
    const destination = new URL(link ? el.href : submits ? (el.hasAttribute('formaction') ? el.formAction : el.form.action) : location.href);
    if (!['http:', 'https:'].includes(destination.protocol) || destination.origin !== location.origin
        || destination.username || destination.password || ((link || submits) && (destination.search || destination.hash))) return null;
    destination.search = ''; destination.hash = '';
    clickReview = {
      selector, documentUrl: location.href, documentTimeOrigin: performance.timeOrigin,
      label: labelOf(el), tagName: identity.tagName, name: identity.name, text: identity.text,
      type: el.getAttribute('type'), role: identity.role, kind: submits ? 'submit' : link ? 'link' : 'control',
      destination: destination.href, method: submits ? (el.formMethod || el.form.method || 'get').toUpperCase() : null,
      fields: submits ? [] : null, checked: el instanceof HTMLInputElement ? el.checked : null,
    };
    if (operation.kind === 'reviewClick') {
      tickets.set(el, operation.ticket);
    } else {
      if (tickets.get(el) !== operation.ticket || !operation.review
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
    const unique = () => {
      const matches = document.querySelectorAll(requestedSelector);
      return matches.length === 1 ? matches[0] : null;
    };
    const el = unique();
    const valid = () => {
      if (!el || !el.isConnected || location.href !== expectedUrl || !visible(el)
          || el.matches(':disabled,[aria-disabled="true"]') || el.closest('[inert]') || el.readOnly) return false;
      if (!expected) return true;
      const identity = describe(el);
      return expected.documentUrl === location.href && expected.documentTimeOrigin === performance.timeOrigin
        && expected.tagName === identity.tagName && expected.name === identity.name && expected.text === identity.text
        && (expected.inputType === undefined || el.type === expected.inputType);
    };
    if (!valid()) return null;
    if (kind === 'fill') {
      const editable = () => el instanceof HTMLTextAreaElement || (el instanceof HTMLInputElement
        && ['text', 'search', 'email', 'tel', 'url'].includes(el.type));
      if (expected?.option || !editable()) return null;
      el.focus();
      if (unique() !== el || !valid() || !editable() || document.activeElement !== el) return null;
      el.value = value;
      el.dispatchEvent(new InputEvent('input', { bubbles: true, composed: true, inputType: 'insertText', data: value }));
    } else if (kind === 'select') {
      if (!(el instanceof HTMLSelectElement)) return null;
      const options = Array.from(el.options).filter(opt => opt.value === value);
      if (options.length !== 1 || options[0].matches(':disabled')) return null;
      if (expected?.option && (expected.option.value !== value
          || expected.option.label !== text(options[0].textContent, 200))) return null;
      el.selectedIndex = options[0].index;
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
  const dialogElements = visibleElements(dialogQuery, 8);
  const dialogs = dialogElements.map((el) => ({
    ...describe(el), title: dialogTitle(el), ariaModal: el.matches(':modal,[aria-modal="true"]'),
  }));
  const dialogSet = new Set(dialogElements);
  const topLayer = [...dialogElements, ...visibleElements('body *', 256).filter((el) =>
    !dialogSet.has(el) && ['fixed', 'sticky'].includes(getComputedStyle(el).position))].slice(0, 8).map((el) => ({
    ...describe(el), reason: dialogSet.has(el) ? 'open dialog' : 'fixed or sticky overlay',
    zIndex: Number.parseInt(getComputedStyle(el).zIndex, 10) || 0,
  }));
  const page = {
    interactionApplied: Boolean(operation),
    clickReview: operation?.kind === 'reviewClick' ? clickReview : undefined,
    url: location.href,
    title: text(document.title, 512),
    text: text(document.body?.innerText, 12000),
    documentTimeOrigin: performance.timeOrigin,
    scrollPosition: { x: scrollX, y: scrollY, height: innerHeight },
    elements: visibleElements('a[href],button,input:not([type="hidden"]),textarea,select,summary,[role],[tabindex],[contenteditable="true"]', 40).map(describe),
    visualContent: { canvas: visibleElements('canvas', 1).length > 0, iframe: visibleElements('iframe', 1).length > 0 },
    activeElement: document.activeElement && !document.activeElement.matches('body,html') ? describe(document.activeElement) : null,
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
  try { element = document.querySelector(requestedSelector); } catch { /* Invalid CSS matches nothing. */ }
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
