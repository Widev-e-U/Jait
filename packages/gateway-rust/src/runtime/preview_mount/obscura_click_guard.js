// The bridge substitutes a random lexical identifier before document scripts
// run. Obscura shares the main frame's global object across named CDP worlds.
// Keep tickets off that object and capture the original operations up front.
// oxlint-disable-next-line no-unused-vars -- Referenced by the bridge-injected CDP function.
const __JAIT_CLICK_GUARD__ = (() => {
  'use strict';
  const tickets = new WeakMap();
  const remember = tickets.set.bind(tickets);
  const lookup = tickets.get.bind(tickets);
  const consume = tickets.delete.bind(tickets);
  const unbind = method => Function.prototype.call.bind(method);
  const click = unbind(HTMLElement.prototype.click);
  const bounds = unbind(Element.prototype.getBoundingClientRect);
  const checkVisibility = unbind(Element.prototype.checkVisibility);
  const contains = unbind(Element.prototype.contains);
  const closest = unbind(Element.prototype.closest);
  const matches = unbind(Element.prototype.matches);
  const queryAll = document.querySelectorAll.bind(document);
  const fromPoint = document.elementFromPoint.bind(document);
  const attribute = unbind(Element.prototype.getAttribute);
  const upper = unbind(String.prototype.toUpperCase);
  const NativeURL = URL;
  const page = document;
  const keys = Object.keys;
  const isArray = Array.isArray;
  const has = Object.hasOwn;

  // Never run page-supplied toJSON hooks on a review or pass a ticket to a
  // page-visible callback. The only nested field is a list of name/value pairs.
  function sameReview(a, b) {
    if (!a || !b) return false;
    const names = keys(a);
    if (names.length !== keys(b).length) return false;
    for (let i = 0; i < names.length; i++) {
      const key = names[i];
      if (!has(b, key)) return false;
      const x = a[key], y = b[key];
      if (key !== 'fields' || x === null) {
        if (x !== y) return false;
      } else {
        if (!isArray(x) || !isArray(y) || x.length > 100 || x.length !== y.length) return false;
        for (let j = 0; j < x.length; j++) {
          if (x[j].name !== y[j]?.name || x[j].value !== y[j]?.value) return false;
        }
      }
    }
    return true;
  }

  // Page code can shadow link.href or form.action on an individual element.
  // Check the actual attributes against the reviewed destination as well.
  function validDestination(el, control, form, review) {
    const link = matches(el, 'a[href]');
    if (link !== (review.kind === 'link')) return false;
    if (!link && review.kind !== 'submit') return true;
    if (link && review.download !== (attribute(el, 'download') !== null)) return false;
    if (!link && (!form || upper(attribute(control, 'formmethod') || attribute(form, 'method') || 'get') !== review.method)) return false;
    const target = link ? attribute(el, 'target') : attribute(control, 'formtarget') || attribute(form, 'target');
    if ((target && target !== '_self') || queryAll('base[target]').length) return false;
    const raw = link ? attribute(el, 'href') : attribute(control, 'formaction') ?? attribute(form, 'action');
    try {
      return new NativeURL(link ? raw : raw || review.documentUrl, page.baseURI).href === review.destination;
    } catch { return false; }
  }

  return Object.freeze({
    version: 1,
    queryAll,
    ready(el, candidates) {
      if (!matches(el, candidates) || matches(el, ':disabled,[aria-disabled="true"]')
          || closest(el, '[inert], [hidden], [aria-hidden="true"]')
          || !checkVisibility(el, { opacityProperty: true, visibilityProperty: true })) return false;
      const rect = bounds(el);
      if (!(rect.width > 0 && rect.height > 0)) return false;
      const hit = fromPoint(rect.x + rect.width / 2, rect.y + rect.height / 2);
      return !!hit && contains(el, hit) && closest(hit, candidates) === el;
    },
    review(el, control, form, ticket, review) {
      if (!validDestination(el, control, form, review)) return false;
      remember(el, { control, form, ticket, review });
      return true;
    },
    activate(el, control, form, ticket, review, approved, candidates) {
      const original = lookup(el);
      if (!original || original.ticket !== ticket || original.control !== control || original.form !== form
          || !sameReview(original.review, approved) || !sameReview(review, approved)
          || !this.ready(el, candidates) || !validDestination(el, control, form, review) || !consume(el)) return false;
      click(el);
      return true;
    },
  });
})();
