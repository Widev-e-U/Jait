/** Test boundary fixtures only; Rust owns the scenarios and assertions. */
import { selectVisibleBrowserPage } from '../../../packages/gateway/src/surfaces/browser.ts';
import { clickWithVisibleCursor, guardedFieldAction, type CursorPage } from '../../../packages/gateway/src/surfaces/browser-cursor.cjs';

type PageState = { id: string; visible?: boolean; focused?: boolean; closed?: boolean; fails?: boolean };
type Call = {
  op: string;
  pages?: PageState[];
  fallback?: string;
  selectors?: string[];
  noPointer?: boolean;
  noBox?: boolean;
  cancelled?: boolean;
  cancelDuringMove?: boolean;
  waitError?: string;
  clickError?: string;
  fieldOperation?: "fill" | "select";
  guardCount?: number;
  guardMatches?: boolean[];
};

const clickGuard = { documentUrl: 'https://example.test/', documentTimeOrigin: 1, tagName: 'button', name: 'Save', text: 'Save' };

export async function dispatch(call: Call) {
  if (call.op === 'browsercontrol.visible') {
    const inspected: string[] = [];
    const pages = (call.pages ?? []).map(state => ({
      id: state.id,
      isClosed: () => !!state.closed,
      evaluate: async () => {
        inspected.push(state.id);
        if (state.fails) throw new Error('Tab is navigating');
        return { visible: !!state.visible, focused: !!state.focused };
      },
    }));
    const fallback = pages.find(page => page.id === call.fallback);
    if (!fallback) throw new Error('Missing fallback fixture');
    return { selected: (await selectVisibleBrowserPage(pages, fallback)).id, inspected };
  }
  if (call.op === 'browsercontrol.fieldguard') {
    const events: string[] = [];
    const handle = {
      evaluate: async () => { events.push('check'); return call.guardMatches?.[0] ?? true; },
      fill: async () => { events.push('fill'); },
      selectOption: async () => { events.push('select'); },
      dispose: async () => { events.push('dispose'); },
    };
    const page = { locator: () => ({ count: async () => call.guardCount ?? 1, elementHandle: async () => handle }) } as unknown as CursorPage;
    const controller = new AbortController();
    if (call.cancelled) controller.abort();
    try {
      await guardedFieldAction(page, '#field', 'value', call.fieldOperation ?? 'fill', controller.signal, { documentUrl: 'https://example.test/', documentTimeOrigin: 1, tagName: 'input', name: 'Field', text: '' });
      return { events, error: null };
    } catch (error) { return { events, error: error instanceof Error ? error.message : String(error) }; }
  }
  if (call.op === 'browsercontrol.guard') {
    const events: string[] = [];
    let checks = 0;
    const handle = {
      evaluate: async () => { events.push('check'); return (call.guardMatches ?? [true, true])[checks++] ?? false; },
      click: async () => { events.push('click'); },
      dispose: async () => { events.push('dispose'); },
    };
    const page = {
      locator: () => ({ count: async () => call.guardCount ?? 1, elementHandle: async () => handle }),
      click: async () => { events.push('unprotected-click'); },
      evaluate: async () => undefined,
    } as unknown as CursorPage;
    try {
      await clickWithVisibleCursor(page, '#target', undefined, clickGuard);
      return { events, error: null };
    } catch (error) { return { events, error: error instanceof Error ? error.message : String(error) }; }
  }
  if (call.op !== 'browsercontrol.cursor') throw new Error('Unknown browser control operation');
  const events: Record<string, unknown>[] = [];
  const controller = new AbortController();
  if (call.cancelled) controller.abort();
  const click = async (selector: string) => {
    events.push({ op: 'click', selector });
    if (call.clickError) throw new Error(call.clickError);
  };
  const page: CursorPage = {
    click,
    evaluate: async <T>() => undefined as T,
    ...(call.noPointer ? {} : {
      mouse: { move: async (x: number, y: number) => {
        events.push({ op: 'move', x, y });
        if (call.cancelDuringMove) controller.abort();
      } },
      locator: (selector: string) => {
        const prepare = () => {
          const point = call.noBox || call.waitError ? null : { x: 100, y: 50 };
          if (point) events.push({ op: 'cursor', selector, ...point });
          return { point, opensNewTab: false };
        };
        return {
          count: async () => 1,
          elementHandle: async () => ({
            evaluate: async <T>(_fn: (...args: any[]) => T, guard?: typeof clickGuard) =>
              (guard ? true : prepare()) as T,
            click: async () => click(selector),
            dispose: async () => {},
          }),
          first: () => ({
            waitFor: async () => {
              events.push({ op: 'wait', selector });
              if (call.waitError) throw new Error(call.waitError);
            },
            evaluate: async <T>() => prepare() as T,
          }),
        };
      },
    }),
  };
  try {
    for (const selector of call.selectors ?? ['#sign-in']) {
      await clickWithVisibleCursor(page, selector, controller.signal, call.cancelDuringMove ? clickGuard : undefined);
    }
    return { events, error: null };
  } catch (error) {
    return { events, error: error instanceof Error ? error.message : String(error) };
  }
}
