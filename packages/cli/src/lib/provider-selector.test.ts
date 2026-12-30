import { stripVTControlCharacters } from "node:util";
import { describe, expect, test, vi } from "vitest";
import type { TUI } from "@earendil-works/pi-tui";
import { ChatGateway, type ChatModelEntry, type ChatProviderEntry, type ChatSessionSummary } from "./chat-gateway.js";
import {
  ModeSelectorComponent,
  ProviderModelFlowComponent,
  SessionSelectorComponent,
  type ProviderSelectionResult,
} from "./provider-selector.js";

function fakeTui(rows = 40): TUI {
  return {
    terminal: { rows },
    requestRender: vi.fn(),
  } as unknown as TUI;
}

const PROVIDERS: ChatProviderEntry[] = [
  {
    id: "jait",
    name: "Jait",
    description: "Native Jait agent loop",
    installed: true,
    available: true,
    modes: ["supervised", "full-access"],
    nodeId: "gateway",
    nodeName: "Gateway",
    recentReplies: 5,
  },
  {
    id: "codex",
    name: "Codex",
    description: "OpenAI Codex CLI",
    installed: true,
    available: true,
    modes: ["supervised", "full-access"],
    nodeId: "gateway",
    nodeName: "Gateway",
    recentReplies: 2,
  },
  {
    id: "auto",
    name: "Auto",
    description: "Automatic routing",
    installed: true,
    available: true,
    modes: ["supervised", "full-access"],
    nodeId: "gateway",
    nodeName: "Gateway",
    recentReplies: 0,
  },
  {
    id: "claude-code",
    name: "Claude Code",
    description: "Anthropic CLI",
    installed: true,
    available: false,
    unavailableReason: "Login required",
    modes: ["supervised", "full-access"],
    nodeId: "gateway",
    nodeName: "Gateway",
    recentReplies: 0,
  },
];

const MODELS_BY_PROVIDER: Record<string, ChatModelEntry[]> = {
  codex: [
    {
      id: "gpt-5.4",
      name: "GPT-5.4",
      isDefault: true,
      reasoningEffortSupported: true,
      supportedReasoningEfforts: [
        { reasoningEffort: "low", description: "Fast responses" },
        { reasoningEffort: "medium", description: "Balanced" },
        { reasoningEffort: "high", description: "Deep reasoning" },
      ],
    },
    {
      id: "gpt-5-mini",
      name: "GPT-5 Mini",
      reasoningEffortSupported: false,
    },
  ],
  jait: [
    {
      id: "deepseek-v4.1-flash",
      name: "DeepSeek V4.1 Flash",
      group: "Ollama",
      reasoningEffortSupported: true,
    },
    {
      id: "gpt-4o",
      name: "GPT-4o",
      group: "OpenAI",
      reasoningEffortSupported: false,
    },
  ],
  auto: [],
};

async function flushMicrotasks(): Promise<void> {
  await Promise.resolve();
  await Promise.resolve();
  await new Promise((resolve) => setTimeout(resolve, 0));
}

describe("ProviderModelFlowComponent", () => {
  test("walks through Provider → Model → Reasoning mode in one interactive flow", async () => {
    const onSelect = vi.fn<(selection: ProviderSelectionResult) => void>();
    const onCancel = vi.fn();
    const selector = new ProviderModelFlowComponent({
      tui: fakeTui(),
      initialStep: "provider",
      loadProviders: async () => PROVIDERS,
      loadModels: async (id) => MODELS_BY_PROVIDER[id] ?? [],
      onSelect,
      onCancel,
    });
    await flushMicrotasks();

    // Filter to Codex and confirm Step 1.
    for (const ch of "codex") selector.handleInput(ch);
    selector.handleInput("\r");
    await flushMicrotasks();

    // Step 2: GPT-5.4 (default, reasoning-capable) is highlighted first; confirm.
    const modelRender = selector.render(100).join("\n");
    expect(modelRender).toContain("GPT-5.4");
    expect(modelRender).toContain("mode");
    selector.handleInput("\r");
    await flushMicrotasks();

    // Step 3: Reasoning effort list appears (Default, Low, Medium, High). Move down to "High" (index 3) and confirm.
    const effortRender = selector.render(100).join("\n");
    expect(effortRender).toContain("Reasoning mode");
    expect(effortRender).toContain("High");
    selector.handleInput("\x1b[B"); // Low
    selector.handleInput("\x1b[B"); // Medium
    selector.handleInput("\x1b[B"); // High
    selector.handleInput("\r");

    expect(onCancel).not.toHaveBeenCalled();
    expect(onSelect).toHaveBeenCalledWith(expect.objectContaining({
      provider: "codex",
      providerName: "Codex",
      model: "gpt-5.4",
      modelName: "GPT-5.4",
      reasoningEffort: "high",
    }));
  });

  test("shows names and groups while keeping routed IDs searchable and selectable", async () => {
    const id = "jait://ollama/office/owner%2Fbeam%3Acloud";
    const gateway = new ChatGateway(new URL("https://example.test/"), "test-token");
    const fetch = vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(Response.json({
      models: [
        { id, name: "Beam Cloud", group: "Office · Ollama" },
        { id: "jait://ollama/home/owner%2Fbeam%3Acloud", name: "Beam Cloud", group: "Home · Ollama" },
        { id: "jait://ollama/local/owner%2Fbeam%3Acloud" },
      ],
    }));
    const onSelect = vi.fn();
    const selector = new ProviderModelFlowComponent({
      tui: fakeTui(),
      initialStep: "model",
      currentProvider: "jait",
      loadProviders: async () => PROVIDERS,
      loadModels: (provider) => gateway.listModels(provider),
      onSelect,
      onCancel: vi.fn(),
    });
    try {
      await flushMicrotasks();
      const rows = selector.render(90).join("\n");
      expect(rows).toContain("Beam Cloud");
      expect(rows).toContain("Office · Ollama");
      expect(rows).toContain("Home · Ollama");
      expect(rows).toContain("owner/beam:cloud");
      expect(rows).not.toContain("jait://");
      for (const ch of "ollama/office") selector.handleInput(ch);
      selector.handleInput("\r");
      expect(onSelect).toHaveBeenCalledWith(expect.objectContaining({ model: id, modelName: "Beam Cloud" }));
    } finally {
      fetch.mockRestore();
    }
  });

  test("safely formats restored routes, including aliases, malformed escapes and hidden controls", () => {
    const gateway = new ChatGateway(new URL("https://example.test/"), "test-token");
    const id = "jait://ollama/local/owner%2Fbeam%3Acloud%23max";
    expect(gateway.modelDisplayName(id, id)).toBe("owner/beam:cloud#max");
    expect(gateway.modelDisplayName("jait://ollama/local/%1B%5B31mbeam%0A%2D%20test%2Dtoken")).toBe("beam - [redacted]");
    expect(gateway.modelDisplayName("jait://ollama/local/qwen%zz")).toBe("qwen%zz");
    expect(gateway.modelDisplayName("gpt-4o")).toBe("gpt-4o");
  });

  test("skips reasoning step when selected model does not support reasoning effort", async () => {
    const onSelect = vi.fn<(selection: ProviderSelectionResult) => void>();
    const selector = new ProviderModelFlowComponent({
      tui: fakeTui(),
      initialStep: "model",
      currentProvider: "jait",
      loadProviders: async () => PROVIDERS,
      loadModels: async (id) => MODELS_BY_PROVIDER[id] ?? [],
      onSelect,
      onCancel: vi.fn(),
    });
    await flushMicrotasks();

    for (const ch of "gpt-4o") selector.handleInput(ch);
    selector.handleInput("\r");

    expect(onSelect).toHaveBeenCalledWith(expect.objectContaining({
      provider: "jait",
      model: "gpt-4o",
      reasoningEffort: undefined,
    }));
  });

  test("skips model and mode steps when provider exposes no selectable models", async () => {
    const onSelect = vi.fn<(selection: ProviderSelectionResult) => void>();
    const selector = new ProviderModelFlowComponent({
      tui: fakeTui(),
      initialStep: "provider",
      loadProviders: async () => PROVIDERS,
      loadModels: async (id) => MODELS_BY_PROVIDER[id] ?? [],
      onSelect,
      onCancel: vi.fn(),
    });
    await flushMicrotasks();

    for (const ch of "auto") selector.handleInput(ch);
    selector.handleInput("\r");
    await flushMicrotasks();

    expect(onSelect).toHaveBeenCalledWith(expect.objectContaining({
      provider: "auto",
      model: undefined,
      reasoningEffort: undefined,
    }));
  });

  test("supports Esc to step back from effort → model → provider → cancel and blocks unavailable providers", async () => {
    const onSelect = vi.fn();
    const onCancel = vi.fn();
    const selector = new ProviderModelFlowComponent({
      tui: fakeTui(),
      initialStep: "provider",
      loadProviders: async () => PROVIDERS,
      loadModels: async (id) => MODELS_BY_PROVIDER[id] ?? [],
      onSelect,
      onCancel,
    });
    await flushMicrotasks();

    // Selecting an unavailable provider shows its reason instead of advancing.
    for (const ch of "claude") selector.handleInput(ch);
    selector.handleInput("\r");
    await flushMicrotasks();
    expect(selector.render(100).join("\n")).toContain("Login required");
    expect(onSelect).not.toHaveBeenCalled();

    // Clear filter and enter Codex → GPT-5.4 → Effort, then Esc all the way back out.
    for (let i = 0; i < 6; i++) selector.handleInput("\x7f");
    for (const ch of "codex") selector.handleInput(ch);
    selector.handleInput("\r");
    await flushMicrotasks();
    selector.handleInput("\r"); // into effort
    expect(selector.render(100).join("\n")).toContain("3. Reasoning mode");

    selector.handleInput("\x1b"); // back to model
    expect(selector.render(100).join("\n")).toContain("2. Model");

    selector.handleInput("\x1b"); // back to provider
    expect(selector.render(100).join("\n")).toContain("1. Provider");

    selector.handleInput("\x1b"); // cancel
    expect(onCancel).toHaveBeenCalledOnce();
  });
});

describe("ModeSelectorComponent and SessionSelectorComponent", () => {
  test("selects chat mode and runtime mode", () => {
    const onSelect = vi.fn();
    const selector = new ModeSelectorComponent(fakeTui(), "agent", "supervised", onSelect, vi.fn());
    // Move down to "Ask" (index 1) and confirm.
    selector.handleInput("\x1b[B");
    selector.handleInput("\r");
    expect(onSelect).toHaveBeenCalledWith({ mode: "ask", runtimeMode: "supervised" });
  });

  test("filters and selects an active session", async () => {
    const sessions: ChatSessionSummary[] = [
      { id: "session-1", name: "API refactor" },
      { id: "session-2", name: "TUI polish" },
    ];
    const onSelect = vi.fn();
    const selector = new SessionSelectorComponent(fakeTui(), "session-1", async () => sessions, onSelect, vi.fn());
    await flushMicrotasks();

    for (const ch of "tui") selector.handleInput(ch);
    selector.handleInput("\r");
    expect(onSelect).toHaveBeenCalledWith(sessions[1]);
  });
});

describe("compact pickers", () => {
  test("keeps the active choice and supervised restriction visible, including the last row", () => {
    const select = vi.fn();
    const selector = new ModeSelectorComponent(fakeTui(14), "agent", "supervised", select, vi.fn(), true);
    selector.handleInput("\x1b[A");
    const rows = selector.render(32);
    expect(rows.length).toBeLessThanOrEqual(11);
    const screen = stripVTControlCharacters(rows.join("\n"));
    expect(screen).toContain("Supervised");
    expect(screen).toContain("→ Plan");
    expect(screen).toContain("esc close");
    expect(screen).not.toContain("Full access");
    expect(screen).not.toContain("Swarm");
    selector.handleInput("\r");
    expect(select).toHaveBeenCalledWith({ mode: "plan", runtimeMode: "supervised" });
  });

  test("provider search and selection survive resizing", async () => {
    const tui = fakeTui(12);
    const selector = new ProviderModelFlowComponent({
      tui,
      initialStep: "provider",
      loadProviders: async () => PROVIDERS,
      loadModels: async () => [],
      onSelect: vi.fn(),
      onCancel: vi.fn(),
    });
    await flushMicrotasks();
    for (const key of "codex") selector.handleInput(key);
    const short = selector.render(32);
    expect(short.length).toBeLessThanOrEqual(9);
    expect(stripVTControlCharacters(short.join("\n"))).toContain("→ Codex");
    expect(stripVTControlCharacters(short.join("\n"))).toContain("esc cancel");
    Object.assign(tui.terminal, { rows: 35 });
    expect(stripVTControlCharacters(selector.render(90).join("\n"))).toContain("→ Codex");
    selector.close();
  });
});
