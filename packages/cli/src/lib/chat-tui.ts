import { Readable } from "node:stream";
import {
  Container, Editor, Loader, Markdown, ProcessTerminal, Spacer, Text, TuiMainScreen,
  matchesKey, truncateToWidth, visibleWidth,
} from "@earendil-works/pi-tui";
import type { AutocompleteItem, MarkdownTheme, ProgramStatus } from "@earendil-works/pi-tui";

interface ChatContext {
  sessionId: string;
  provider?: string;
  model?: string;
}

interface ChatTuiOptions {
  context: ChatContext;
  clean: (text: string) => string;
  completions: (prefix: string) => Promise<AutocompleteItem[]>;
  interrupt: () => void;
}

function style(code: string): (text: string) => string {
  if (process.env.NO_COLOR !== undefined) return (text) => text;
  return (text) => `\x1b[${code}m${text}\x1b[0m`;
}

export function createChatTui({ context, clean, completions, interrupt }: ChatTuiOptions) {
  const terminal = new ProcessTerminal();
  const tui = new TuiMainScreen(terminal);
  const input = new Readable({ objectMode: true, read() {} });
  const accent = style("38;5;141");
  const muted = style("38;5;245");
  const border = style("38;5;103");
  const cyan = style("38;5;117");
  const code = style("38;5;186");
  const userBackground = style("48;5;236");
  const markdownTheme: MarkdownTheme = {
    heading: accent, link: cyan, linkUrl: muted, code, codeBlock: code,
    codeBlockBorder: border, quote: muted, quoteBorder: border, hr: border,
    listBullet: accent, bold: style("1"), italic: style("3"),
    strikethrough: style("9"), underline: style("4"),
  };
  const transcript = new Container();
  const statusArea = new Container();
  const editor = new Editor(tui, {
    borderColor: border,
    selectList: { selectedPrefix: accent, selectedText: accent, description: muted, scrollInfo: muted, noMatch: muted },
  }, { paddingX: 1 });
  const loader = new Loader(tui, accent, muted, "Working…");
  loader.stop();
  let working = false;
  let response: Markdown | undefined;
  let responseText = "";
  const footer = {
    invalidate() {},
    render(width: number) {
      const singleLine = (text: string) => clean(text).replace(/\s/gu, " ");
      const model = singleLine([context.provider, context.model].filter(Boolean).join(" / ") || "gateway default");
      const directory = singleLine(process.cwd());
      const session = clean(`Session ${context.sessionId}`);
      const right = truncateToWidth(model, Math.floor(width / 2));
      const left = truncateToWidth(session, Math.max(0, width - visibleWidth(right) - 1));
      const gap = width - visibleWidth(left) - visibleWidth(right);
      return [muted(truncateToWidth(directory, width)), muted(`${left}${" ".repeat(gap)}${right}`)];
    },
  };

  tui.addChild(new Text(accent("Jait"), 1, 0));
  tui.addChild(new Text(muted("/help for commands · Tab to complete"), 1, 0));
  tui.addChild(new Spacer(1));
  tui.addChild(transcript);
  tui.addChild(statusArea);
  tui.addChild(editor);
  tui.addChild(footer);
  tui.setFocus(editor);

  editor.setAutocompleteProvider({
    triggerCharacters: ["/"],
    async getSuggestions(lines, cursorLine, cursorCol) {
      const prefix = lines[cursorLine]?.slice(0, cursorCol) ?? "";
      if (cursorLine !== 0 || !/^\/(?:[a-z0-9-]*|skill\s+[a-z0-9-]*)$/iu.test(prefix)) return null;
      const items = await completions(prefix);
      return items.length ? { items, prefix } : null;
    },
    applyCompletion(lines, cursorLine, cursorCol, item, prefix) {
      const index = cursorCol - prefix.length;
      const line = lines[cursorLine] ?? "";
      const insert = `${item.value}${line[cursorCol] === " " ? "" : " "}`;
      const updated = [...lines];
      updated[cursorLine] = `${line.slice(0, index)}${insert}${line.slice(cursorCol)}`;
      return { lines: updated, cursorLine, cursorCol: index + insert.length };
    },
  });
  editor.onSubmit = (message) => {
    editor.disableSubmit = true;
    input.push(message);
  };
  tui.addInputListener((key) => {
    if (matchesKey(key, "ctrl+c")) {
      if (!editor.disableSubmit && editor.getText()) editor.setText("");
      else interrupt();
      return { consume: true };
    }
    if (matchesKey(key, "escape") && working && !editor.isShowingAutocomplete()) {
      interrupt();
      return { consume: true };
    }
    if (matchesKey(key, "ctrl+d") && !editor.getText() && !editor.disableSubmit) {
      interrupt();
      return { consume: true };
    }
  });

  const preview = (value: string) => {
    responseText = value;
    if (!response && value) {
      response = new Markdown("", 1, 0, markdownTheme, undefined, { renderLatex: false });
      transcript.addChild(response);
    }
    response?.setText(value);
    tui.requestRender();
  };
  const finish = () => {
    if (response && !responseText) transcript.removeChild(response);
    if (response && responseText) transcript.addChild(new Spacer(1));
    response = undefined;
    responseText = "";
    working = false;
    loader.stop();
    statusArea.clear();
    editor.disableSubmit = false;
    tui.requestRender();
  };
  return {
    input,
    start() { tui.start(); },
    reportProgramStatus(status: Omit<ProgramStatus, "app">) {
      terminal.setProgramStatus({ ...status, app: "jait" });
    },
    close() { loader.stop(); input.push(null); tui.stop(); },
    prompt(value: ChatContext) {
      context = value;
      editor.disableSubmit = false;
      tui.requestRender();
    },
    status(value: string) {
      transcript.addChild(new Text(muted(value), 1, 0));
      tui.requestRender();
    },
    begin(message: string) {
      transcript.addChild(new Text(clean(message), 1, 1, userBackground));
      transcript.addChild(new Spacer(1));
      working = true;
      loader.setMessage("Working… · Esc to cancel");
      statusArea.addChild(loader);
      loader.start();
      tui.requestRender();
    },
    updateActivity(value: string) { loader.setMessage(value); },
    preview,
    finish,
  };
}
