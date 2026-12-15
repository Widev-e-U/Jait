// A fixed CDP function evaluated in an isolated world on the owned main frame.
// Keep selectors as arguments and never read user-entered field values.
function inspectPreview(expectedUrl, requestedSelector) {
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
    const name = text(el.getAttribute('aria-label') ?? el.getAttribute('name')
      ?? el.getAttribute('title') ?? el.getAttribute('placeholder') ?? inner);
    const id = el.id && el.id.length <= 96 ? el.id : undefined;
    const testId = el.getAttribute('data-testid');
    const selector = id ? `#${CSS.escape(id)}`
      : testId && testId.length <= 96 ? `[data-testid=${CSS.escape(testId)}]`
      : CSS.escape(tagName);
    return {
      role, tagName, name, text: inner, selector,
      selectors: [{ kind: id ? 'id' : 'css', value: id ?? selector, selector }],
      placeholder: text(el.getAttribute('placeholder')) || undefined,
      disabled: el.disabled === true || el.getAttribute('aria-disabled') === 'true',
      active: el === document.activeElement,
    };
  };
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
