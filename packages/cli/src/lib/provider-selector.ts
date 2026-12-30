import {
  Container,
  Input,
  Spacer,
  Text,
  fuzzyFilter,
  getKeybindings,
  matchesKey,
  type Focusable,
  type TUI,
} from "@earendil-works/pi-tui";
import {
  resolveReasoningEffortOptions,
  type ChatMode,
  type ChatModelEntry,
  type ChatProviderEntry,
  type ChatReasoningEffortOption,
  type ChatRuntimeMode,
  type ChatSessionSummary,
} from "./chat-gateway.js";
import { SelectorPanel } from "./selector-panel.js";
import { DynamicBorder, keyHint, theme } from "./tui-theme.js";

export interface ProviderSelectionResult {
  provider?: string;
  model?: string;
  reasoningEffort?: string;
  providerName?: string;
  modelName?: string;
  availableEfforts?: ChatReasoningEffortOption[];
}

export interface ProviderModelFlowOptions {
  tui: TUI;
  initialStep: "provider" | "model" | "effort";
  currentProvider?: string;
  currentModel?: string;
  currentReasoningEffort?: string;
  initialQuery?: string;
  loadProviders: (refresh?: boolean) => Promise<ChatProviderEntry[]>;
  loadModels: (providerId: string, refresh?: boolean, signal?: AbortSignal) => Promise<ChatModelEntry[]>;
  onSelect: (selection: ProviderSelectionResult) => void;
  onCancel: () => void;
}

interface ProviderListItem {
  kind: "default" | "provider";
  id: string;
  name: string;
  description: string;
  available: boolean;
  unavailableReason?: string;
  badge?: string;
  provider?: ChatProviderEntry;
}

interface ModelListItem {
  kind: "default" | "model";
  id: string;
  name: string;
  description?: string;
  group?: string;
  isDefault?: boolean;
  supportsEffort: boolean;
  model?: ChatModelEntry;
}

interface EffortListItem {
  kind: "default" | "effort";
  value?: string;
  label: string;
  description: string;
}

type FlowStep = "provider" | "model" | "effort";

const MAX_VISIBLE_ROWS = 10;

/**
 * Unified Pi-style interactive selector for Jait:
 *   Step 1: Provider  →  Step 2: Model  →  Step 3: Reasoning/Thinking Mode (only if supported)
 *
 * Uses fuzzy search, keyboard navigation, and Esc to step back or close.
 */
export class ProviderModelFlowComponent extends SelectorPanel implements Focusable {
  capturesViewportInput = true;
  private _focused = false;
  private step: FlowStep;
  private readonly breadcrumbText = new Text("", 1, 0);
  private readonly subtitleText = new Text("", 1, 0);
  private readonly searchContainer = new Container();
  private readonly searchInput: Input;
  private readonly footerHintText = new Text("", 1, 0);

  private providers: ProviderListItem[] = [];
  private filteredProviders: ProviderListItem[] = [];
  private selectedProvider?: ChatProviderEntry;

  private models: ModelListItem[] = [];
  private filteredModels: ModelListItem[] = [];
  private selectedModel?: ChatModelEntry;

  private efforts: EffortListItem[] = [];
  private selectedIndex = 0;

  private loading = false;
  private loadingMessage = "";
  private errorMessage = "";
  private statusMessage = "";
  private closed = false;
  private activeAbort?: AbortController;

  get focused(): boolean {
    return this._focused;
  }

  set focused(value: boolean) {
    this._focused = value;
    this.searchInput.focused = value && this.step !== "effort";
  }

  constructor(private readonly options: ProviderModelFlowOptions) {
    super();
    this.step = options.initialStep;
    this.searchInput = new Input({
      prompt: `${theme.accent("›")} `,
      placeholder: "Type to filter…",
      placeholderStyle: theme.dim,
    });
    if (options.initialQuery) {
      this.searchInput.setValue(options.initialQuery);
    }

    this.addChild(new DynamicBorder());
    this.addChild(new Spacer(1));
    this.addChild(this.breadcrumbText);
    this.addChild(this.subtitleText);
    this.addChild(new Spacer(1));
    this.addChild(this.searchContainer);
    this.addChild(this.listContainer);
    this.addChild(new Spacer(1));
    this.addChild(this.footerHintText);
    this.addChild(new Spacer(1));
    this.addChild(new DynamicBorder());

    void this.initialize();
  }

  override render(width: number): readonly string[] {
    return this.renderPanel(width, this.options.tui, {
      title: this.step === "provider" ? "1. Provider" : this.step === "model" ? "2. Model" : "3. Reasoning mode",
      action: this.step === "provider" ? "next" : "select",
      escape: this.step === "provider" ? "cancel" : "back",
      search: this.step === "effort" ? undefined : this.searchInput,
    });
  }

  close(): void {
    this.closed = true;
    this.activeAbort?.abort();
  }

  private async initialize(): Promise<void> {
    await this.fetchProviders(false);
    if (this.closed) return;

    if (this.options.initialStep === "model" && this.options.currentProvider) {
      const existing = this.providers.find(
        (entry) => entry.kind === "provider" && entry.id === this.options.currentProvider && entry.available,
      );
      if (existing?.provider) {
        this.selectedProvider = existing.provider;
        await this.enterModelStep(existing.provider, this.options.initialQuery ?? "");
        return;
      }
      this.step = "provider";
    } else if (this.options.initialStep === "effort" && this.options.currentProvider) {
      const existing = this.providers.find(
        (entry) => entry.kind === "provider" && entry.id === this.options.currentProvider && entry.available,
      );
      if (existing?.provider) {
        this.selectedProvider = existing.provider;
        await this.enterModelStep(existing.provider, "", true);
        return;
      }
      this.step = "provider";
    }

    this.enterProviderStep(this.options.initialQuery ?? "");
  }

  private async fetchProviders(refresh: boolean): Promise<void> {
    this.loading = true;
    this.loadingMessage = refresh ? "Refreshing providers…" : "Loading providers…";
    this.errorMessage = "";
    this.renderStep();
    try {
      const list = await this.options.loadProviders(refresh);
      if (this.closed) return;
      const sorted = [...list].sort((a, b) => {
        if (a.available !== b.available) return a.available ? -1 : 1;
        const aCurrent = a.id === this.options.currentProvider;
        const bCurrent = b.id === this.options.currentProvider;
        if (aCurrent !== bCurrent) return aCurrent ? -1 : 1;
        if (a.recentReplies !== b.recentReplies) return b.recentReplies - a.recentReplies;
        return a.name.localeCompare(b.name);
      });
      this.providers = [
        ...sorted.map((provider): ProviderListItem => ({
          kind: "provider",
          id: provider.id,
          name: provider.name,
          description: provider.description,
          available: provider.available,
          unavailableReason: provider.unavailableReason,
          badge: provider.nodeId !== "gateway" ? provider.nodeName : undefined,
          provider,
        })),
        {
          kind: "default",
          id: "__default__",
          name: "Gateway default",
          description: "Use the gateway's default provider and model",
          available: true,
        },
      ];
      this.statusMessage = refresh ? "Provider list refreshed." : "";
    } catch (error) {
      if (this.closed) return;
      this.errorMessage = error instanceof Error ? error.message : "Could not load providers.";
      this.providers = [
        {
          kind: "default",
          id: "__default__",
          name: "Gateway default",
          description: "Use the gateway's default provider and model",
          available: true,
        },
      ];
    } finally {
      this.loading = false;
      this.loadingMessage = "";
    }
  }

  private enterProviderStep(query = ""): void {
    this.step = "provider";
    this.searchInput.setValue(query);
    this.searchInput.focused = this._focused;
    this.applyProviderFilter(query);
    if (!query) {
      const currentIdx = this.filteredProviders.findIndex((item) =>
        this.options.currentProvider
          ? item.kind === "provider" && item.id === this.options.currentProvider
          : item.kind === "default",
      );
      this.selectedIndex = currentIdx >= 0 ? currentIdx : 0;
    }
    this.renderStep();
  }

  private applyProviderFilter(query: string): void {
    const trimmed = query.trim();
    this.filteredProviders = trimmed
      ? fuzzyFilter(
          this.providers,
          trimmed,
          (item) => `${item.name} ${item.id} ${item.badge ?? ""} ${item.description}`,
        )
      : this.providers;
    this.selectedIndex = trimmed
      ? 0
      : Math.min(this.selectedIndex, Math.max(0, this.filteredProviders.length - 1));
  }

  private async enterModelStep(provider: ChatProviderEntry, query = "", autoJumpToEffort = false): Promise<void> {
    this.selectedProvider = provider;
    this.step = "model";
    this.models = [];
    this.filteredModels = [];
    this.selectedIndex = 0;
    this.searchInput.setValue(query);
    this.searchInput.focused = this._focused;
    this.loading = true;
    this.loadingMessage = `Loading models for ${provider.name}…`;
    this.errorMessage = "";
    this.statusMessage = "";
    this.renderStep();

    this.activeAbort?.abort();
    const controller = new AbortController();
    this.activeAbort = controller;
    try {
      const rawModels = await this.options.loadModels(provider.id, false, controller.signal);
      if (this.closed || controller.signal.aborted) return;
      this.loading = false;
      this.loadingMessage = "";

      if (rawModels.length === 0) {
        this.finish({
          provider: provider.id,
          providerName: provider.name,
          model: undefined,
          reasoningEffort: undefined,
        });
        return;
      }

      const sorted = [...rawModels].sort((a, b) => {
        const aCurrent = this.options.currentProvider === provider.id && this.options.currentModel === a.id;
        const bCurrent = this.options.currentProvider === provider.id && this.options.currentModel === b.id;
        if (aCurrent !== bCurrent) return aCurrent ? -1 : 1;
        if (a.isDefault !== b.isDefault) return a.isDefault ? -1 : 1;
        const groupCmp = (a.group ?? "").localeCompare(b.group ?? "");
        if (groupCmp !== 0) return groupCmp;
        return a.name.localeCompare(b.name);
      });

      this.models = [
        ...sorted.map((model): ModelListItem => ({
          kind: "model",
          id: model.id,
          name: model.name,
          description: model.description,
          group: model.group,
          isDefault: model.isDefault,
          supportsEffort: Boolean(resolveReasoningEffortOptions(model)?.length),
          model,
        })),
        {
          kind: "default",
          id: "__provider_default__",
          name: "Provider default",
          description: `Let ${provider.name} choose its default model`,
          supportsEffort: false,
        },
      ];

      if (autoJumpToEffort) {
        const activeModel = this.options.currentModel
          ? rawModels.find((m) => m.id === this.options.currentModel)
          : rawModels.find((m) => m.isDefault);
        const effortOpts = resolveReasoningEffortOptions(activeModel);
        if (activeModel && effortOpts?.length) {
          this.enterEffortStep(activeModel, effortOpts);
          return;
        }
      }

      this.applyModelFilter(query);
      if (!query) {
        const currentIdx = this.filteredModels.findIndex((item) =>
          this.options.currentProvider === provider.id && this.options.currentModel
            ? item.kind === "model" && item.id === this.options.currentModel
            : item.isDefault === true,
        );
        this.selectedIndex = currentIdx >= 0 ? currentIdx : 0;
      }
      this.renderStep();
    } catch (error) {
      if (this.closed || controller.signal.aborted) return;
      this.loading = false;
      this.loadingMessage = "";
      this.errorMessage = error instanceof Error ? error.message : `Could not load models for ${provider.name}.`;
      this.models = [
        {
          kind: "default",
          id: "__provider_default__",
          name: "Provider default",
          description: `Use ${provider.name} with its default model`,
          supportsEffort: false,
        },
      ];
      this.filteredModels = this.models;
      this.selectedIndex = 0;
      this.renderStep();
    }
  }

  private applyModelFilter(query: string): void {
    const trimmed = query.trim();
    this.filteredModels = trimmed
      ? fuzzyFilter(
          this.models,
          trimmed,
          (item) => `${item.id} ${item.name} ${item.group ?? ""} ${item.description ?? ""}`,
        )
      : this.models;
    this.selectedIndex = trimmed
      ? 0
      : Math.min(this.selectedIndex, Math.max(0, this.filteredModels.length - 1));
  }

  private enterEffortStep(model: ChatModelEntry, effortOptions: ChatReasoningEffortOption[]): void {
    this.selectedModel = model;
    this.step = "effort";
    this.searchInput.setValue("");
    this.searchInput.focused = false;
    this.errorMessage = "";
    this.efforts = [
      {
        kind: "default",
        value: undefined,
        label: "Default",
        description: "Use the provider's default reasoning level",
      },
      ...effortOptions.map((option): EffortListItem => ({
        kind: "effort",
        value: option.reasoningEffort,
        label: option.label,
        description: option.description,
      })),
    ];
    const currentIdx = this.efforts.findIndex((item) =>
      this.options.currentReasoningEffort
        ? item.value === this.options.currentReasoningEffort
        : item.kind === "default",
    );
    this.selectedIndex = currentIdx >= 0 ? currentIdx : 0;
    this.renderStep();
  }

  private finish(selection: ProviderSelectionResult): void {
    this.close();
    this.options.onSelect(selection);
  }

  private renderStep(): void {
    const sep = theme.dim(" › ");
    if (this.step === "provider") {
      this.breadcrumbText.setText(
        `${theme.bold(theme.accent("1. Provider"))}${sep}${theme.dim("2. Model")}${sep}${theme.dim("3. Mode (if supported)")}`,
      );
      this.subtitleText.setText(theme.muted("Select a provider configured on your gateway. Type to filter."));
      this.footerHintText.setText(
        `${keyHint("↑↓", "navigate")}  ${keyHint("enter", "next")}  ${keyHint("ctrl+r", "refresh")}  ${keyHint("esc", "cancel")}`,
      );
    } else if (this.step === "model") {
      const providerLabel = this.selectedProvider?.name ?? this.options.currentProvider ?? "Provider";
      this.breadcrumbText.setText(
        `${theme.dim("Providers")}${sep}${theme.bold(theme.accent(providerLabel))}${sep}${theme.bold(theme.text("2. Model"))}${sep}${theme.dim("3. Mode")}`,
      );
      this.subtitleText.setText(theme.muted(`Select a model for ${providerLabel}. Models with reasoning open mode selection next.`));
      this.footerHintText.setText(
        `${keyHint("↑↓", "navigate")}  ${keyHint("enter", "select")}  ${keyHint("ctrl+r", "refresh")}  ${keyHint("esc", "back")}`,
      );
    } else {
      const providerLabel = this.selectedProvider?.name ?? "Provider";
      const modelLabel = this.selectedModel?.name ?? this.selectedModel?.id ?? "Model";
      this.breadcrumbText.setText(
        `${theme.dim("Providers")}${sep}${theme.dim(providerLabel)}${sep}${theme.dim(modelLabel)}${sep}${theme.bold(theme.accent("3. Reasoning mode"))}`,
      );
      this.subtitleText.setText(theme.muted(`Choose reasoning depth for ${modelLabel}.`));
      this.footerHintText.setText(
        `${keyHint("↑↓", "navigate")}  ${keyHint("enter", "apply")}  ${keyHint("esc", "back to models")}`,
      );
    }

    this.searchContainer.clear();
    if (this.step !== "effort") {
      this.searchContainer.addChild(this.searchInput);
      this.searchContainer.addChild(new Spacer(1));
    }

    this.listContainer.clear();

    if (this.loading) {
      this.listContainer.addChild(new Text(theme.accent(`  ⠋ ${this.loadingMessage}`), 1, 0));
      this.options.tui.requestRender();
      return;
    }

    if (this.step === "provider") {
      this.renderProviderList();
    } else if (this.step === "model") {
      this.renderModelList();
    } else {
      this.renderEffortList();
    }

    if (this.errorMessage) {
      this.listContainer.addChild(new Spacer(1));
      this.listContainer.addChild(new Text(theme.error(`  ${this.errorMessage}`), 1, 0));
    } else if (this.statusMessage) {
      this.listContainer.addChild(new Spacer(1));
      this.listContainer.addChild(new Text(theme.success(`  ${this.statusMessage}`), 1, 0));
    }

    this.options.tui.requestRender();
  }

  private renderProviderList(): void {
    const items = this.filteredProviders;
    if (items.length === 0) {
      this.listContainer.addChild(new Text(theme.muted("  No matching providers"), 1, 0));
      return;
    }
    const start = Math.max(0, Math.min(this.selectedIndex - Math.floor(MAX_VISIBLE_ROWS / 2), items.length - MAX_VISIBLE_ROWS));
    const end = Math.min(start + MAX_VISIBLE_ROWS, items.length);
    for (let i = start; i < end; i++) {
      const item = items[i]!;
      const selected = i === this.selectedIndex;
      const isCurrent = item.kind === "default"
        ? !this.options.currentProvider
        : this.options.currentProvider === item.id;
      const prefix = selected ? theme.accent("→ ") : "  ";
      const badge = item.badge ? ` ${theme.dim(`[${item.badge}]`)}` : "";
      const check = isCurrent ? theme.success(" ✓") : "";
      if (!item.available) {
        const reason = item.unavailableReason ? ` — ${item.unavailableReason}` : " — unavailable";
        this.addChoice(`${prefix}${theme.dim(`${item.name}${reason}`)}${badge}`, selected);
      } else {
        const label = selected ? theme.bold(theme.accent(item.name)) : theme.text(item.name);
        const idTag = item.kind === "provider" && item.id !== item.name ? ` ${theme.dim(`(${item.id})`)}` : "";
        this.addChoice(`${prefix}${label}${idTag}${badge}${check}`, selected);
      }
    }
    if (start > 0 || end < items.length) {
      this.listContainer.addChild(new Text(theme.dim(`  (${this.selectedIndex + 1}/${items.length})`), 1, 0));
    }
    const active = items[this.selectedIndex];
    if (active) {
      const detail = active.available
        ? active.description
        : active.unavailableReason ?? "Unavailable on this device";
      if (detail) {
        this.listContainer.addChild(new Spacer(1));
        this.listContainer.addChild(new Text(theme.muted(`  ${detail}`), 1, 0));
      }
    }
  }

  private renderModelList(): void {
    const items = this.filteredModels;
    if (items.length === 0) {
      this.listContainer.addChild(new Text(theme.muted("  No matching models"), 1, 0));
      return;
    }
    const start = Math.max(0, Math.min(this.selectedIndex - Math.floor(MAX_VISIBLE_ROWS / 2), items.length - MAX_VISIBLE_ROWS));
    const end = Math.min(start + MAX_VISIBLE_ROWS, items.length);
    for (let i = start; i < end; i++) {
      const item = items[i]!;
      const selected = i === this.selectedIndex;
      const isCurrent = item.kind === "default"
        ? this.options.currentProvider === this.selectedProvider?.id && !this.options.currentModel
        : this.options.currentProvider === this.selectedProvider?.id && this.options.currentModel === item.id;
      const prefix = selected ? theme.accent("→ ") : "  ";
      const label = selected ? theme.bold(theme.accent(item.name)) : theme.text(item.name);
      const groupBadge = item.group ? ` ${theme.dim(`[${item.group}]`)}` : "";
      const defaultTag = item.isDefault ? ` ${theme.muted("(default)")}` : "";
      const effortTag = item.supportsEffort ? ` ${theme.accent("· mode")}` : "";
      const check = isCurrent ? theme.success(" ✓") : "";
      this.addChoice(`${prefix}${label}${groupBadge}${defaultTag}${effortTag}${check}`, selected);
    }
    if (start > 0 || end < items.length) {
      this.listContainer.addChild(new Text(theme.dim(`  (${this.selectedIndex + 1}/${items.length})`), 1, 0));
    }
    const description = items[this.selectedIndex]?.description;
    if (description) {
      this.listContainer.addChild(new Spacer(1));
      this.listContainer.addChild(new Text(theme.muted(`  ${description}`), 1, 0));
    }
  }

  private renderEffortList(): void {
    for (let i = 0; i < this.efforts.length; i++) {
      const item = this.efforts[i]!;
      const selected = i === this.selectedIndex;
      const isCurrent = item.kind === "default"
        ? !this.options.currentReasoningEffort
        : this.options.currentReasoningEffort === item.value;
      const prefix = selected ? theme.accent("→ ") : "  ";
      const color = item.value ? theme.effortColor(item.value) : theme.accent;
      const label = selected ? theme.bold(color(item.label)) : theme.text(item.label);
      const desc = theme.muted(` — ${item.description}`);
      const check = isCurrent ? theme.success(" ✓") : "";
      this.addChoice(`${prefix}${label}${desc}${check}`, selected);
    }
  }

  private confirmCurrent(): void {
    if (this.loading) return;
    if (this.step === "provider") {
      const picked = this.filteredProviders[this.selectedIndex];
      if (!picked) return;
      if (!picked.available) {
        this.errorMessage = picked.unavailableReason ?? `${picked.name} is currently unavailable.`;
        this.renderStep();
        return;
      }
      if (picked.kind === "default" || !picked.provider) {
        this.finish({ provider: undefined, model: undefined, reasoningEffort: undefined });
        return;
      }
      void this.enterModelStep(picked.provider);
      return;
    }

    if (this.step === "model") {
      const picked = this.filteredModels[this.selectedIndex];
      if (!picked || !this.selectedProvider) return;
      if (picked.kind === "default" || !picked.model) {
        this.finish({
          provider: this.selectedProvider.id,
          providerName: this.selectedProvider.name,
          model: undefined,
          reasoningEffort: undefined,
        });
        return;
      }
      const effortOptions = resolveReasoningEffortOptions(picked.model);
      if (effortOptions?.length) {
        this.enterEffortStep(picked.model, effortOptions);
        return;
      }
      this.finish({
        provider: this.selectedProvider.id,
        providerName: this.selectedProvider.name,
        model: picked.model.id,
        modelName: picked.model.name,
        reasoningEffort: undefined,
      });
      return;
    }

    if (this.step === "effort" && this.selectedProvider && this.selectedModel) {
      const picked = this.efforts[this.selectedIndex];
      const availableEfforts = resolveReasoningEffortOptions(this.selectedModel) ?? undefined;
      this.finish({
        provider: this.selectedProvider.id,
        providerName: this.selectedProvider.name,
        model: this.selectedModel.id,
        modelName: this.selectedModel.name,
        reasoningEffort: picked?.value,
        availableEfforts,
      });
    }
  }

  private async refreshCurrent(): Promise<void> {
    if (this.loading) return;
    if (this.step === "provider") {
      await this.fetchProviders(true);
      if (!this.closed) {
        this.applyProviderFilter(this.searchInput.getValue());
        this.renderStep();
      }
    } else if (this.step === "model" && this.selectedProvider) {
      this.loading = true;
      this.loadingMessage = `Refreshing models for ${this.selectedProvider.name}…`;
      this.errorMessage = "";
      this.renderStep();
      try {
        await this.options.loadModels(this.selectedProvider.id, true);
        if (!this.closed) {
          this.statusMessage = "Model catalog refreshed.";
          await this.enterModelStep(this.selectedProvider, this.searchInput.getValue());
        }
      } catch (error) {
        if (!this.closed) {
          this.loading = false;
          this.errorMessage = error instanceof Error ? error.message : "Could not refresh models.";
          this.renderStep();
        }
      }
    }
  }

  handleInput(data: string): void {
    const kb = getKeybindings();
    if (matchesKey(data, "ctrl+c")) {
      this.close();
      this.options.onCancel();
      return;
    }
    if (matchesKey(data, "ctrl+r") && this.step !== "effort") {
      void this.refreshCurrent();
      return;
    }

    const activeCount = this.step === "provider"
      ? this.filteredProviders.length
      : this.step === "model"
        ? this.filteredModels.length
        : this.efforts.length;

    if (kb.matches(data, "tui.select.up") || (this.step === "effort" && data === "k")) {
      if (activeCount > 0) {
        this.selectedIndex = this.selectedIndex === 0 ? activeCount - 1 : this.selectedIndex - 1;
        this.renderStep();
      }
      return;
    }
    if (kb.matches(data, "tui.select.down") || (this.step === "effort" && data === "j")) {
      if (activeCount > 0) {
        this.selectedIndex = this.selectedIndex === activeCount - 1 ? 0 : this.selectedIndex + 1;
        this.renderStep();
      }
      return;
    }
    if (kb.matches(data, "tui.select.confirm") || data === "\r" || data === "\n") {
      this.confirmCurrent();
      return;
    }
    if (kb.matches(data, "tui.select.cancel")) {
      if (this.step === "effort" && this.selectedProvider) {
        this.step = "model";
        this.searchInput.focused = this._focused;
        this.renderStep();
        return;
      }
      if (this.step === "model") {
        this.activeAbort?.abort();
        this.loading = false;
        this.enterProviderStep("");
        return;
      }
      this.close();
      this.options.onCancel();
      return;
    }

    if (this.step !== "effort") {
      this.searchInput.handleInput(data);
      const query = this.searchInput.getValue();
      if (this.step === "provider") this.applyProviderFilter(query);
      else this.applyModelFilter(query);
      this.renderStep();
    }
  }
}

interface ModeOption {
  section: "chat" | "runtime";
  value: ChatMode | ChatRuntimeMode;
  label: string;
  description: string;
}

const MODE_OPTIONS: ModeOption[] = [
  { section: "chat", value: "agent", label: "Agent", description: "Full agentic mode with tool execution (default)" },
  { section: "chat", value: "ask", label: "Ask", description: "Read-only Q&A — explains code without modifying files" },
  { section: "chat", value: "plan", label: "Plan", description: "Proposes edits and commands for approval before running" },
  { section: "chat", value: "swarm", label: "Swarm", description: "Coordinates specialist sub-agents for complex tasks" },
  { section: "runtime", value: "supervised", label: "Supervised", description: "Ask for approval before sensitive actions (default)" },
  { section: "runtime", value: "full-access", label: "Full access", description: "Run without approval prompts when supported" },
];

export class ModeSelectorComponent extends SelectorPanel {
  capturesViewportInput = true;
  private selectedIndex = 0;
  private readonly options: ModeOption[];

  constructor(
    private readonly tui: TUI,
    private currentMode: ChatMode,
    private currentRuntimeMode: ChatRuntimeMode,
    private readonly onSelect: (next: { mode: ChatMode; runtimeMode: ChatRuntimeMode }) => void,
    private readonly onCancel: () => void,
    private readonly scopedNodeChat = false,
  ) {
    super();
    this.options = scopedNodeChat
      ? MODE_OPTIONS.filter((option) => option.section === "chat" && option.value !== "swarm")
      : MODE_OPTIONS;
    const initial = this.options.findIndex((item) => item.section === "chat" && item.value === currentMode);
    this.selectedIndex = initial >= 0 ? initial : 0;

    this.addChild(new DynamicBorder());
    this.addChild(new Spacer(1));
    this.addChild(new Text(theme.bold(theme.accent(scopedNodeChat ? "Chat Mode" : "Chat & Runtime Mode")), 1, 0));
    this.addChild(new Text(theme.muted(scopedNodeChat ? "This paired node uses supervised tools." : "Select a chat mode or runtime permission level."), 1, 0));
    this.addChild(new Spacer(1));
    this.addChild(this.listContainer);
    this.addChild(new Spacer(1));
    this.addChild(new Text(`${keyHint("↑↓", "navigate")}  ${keyHint("enter", "apply")}  ${keyHint("esc", "close")}`, 1, 0));
    this.addChild(new Spacer(1));
    this.addChild(new DynamicBorder());
    this.updateList();
  }

  override render(width: number): readonly string[] {
    return this.renderPanel(width, this.tui, {
      title: this.scopedNodeChat ? "Chat Mode · Supervised" : "Chat & Runtime Mode",
      action: "apply",
      escape: "close",
    });
  }

  private updateList(): void {
    this.listContainer.clear();
    let lastSection: string | undefined;
    for (let i = 0; i < this.options.length; i++) {
      const option = this.options[i]!;
      if (option.section !== lastSection) {
        if (lastSection !== undefined) this.listContainer.addChild(new Spacer(1));
        this.listContainer.addChild(new Text(
          theme.dim(option.section === "chat" ? "  Chat mode" : "  Runtime permissions"),
          1,
          0,
        ));
        lastSection = option.section;
      }
      const selected = i === this.selectedIndex;
      const active = option.section === "chat"
        ? option.value === this.currentMode
        : option.value === this.currentRuntimeMode;
      const prefix = selected ? theme.accent("→ ") : "  ";
      const label = selected ? theme.bold(theme.accent(option.label)) : theme.text(option.label);
      const check = active ? theme.success(" ✓") : "";
      this.addChoice(`${prefix}${label}${theme.muted(` — ${option.description}`)}${check}`, selected);
    }
    this.tui.requestRender();
  }

  handleInput(data: string): void {
    const kb = getKeybindings();
    if (kb.matches(data, "tui.select.up") || data === "k") {
      this.selectedIndex = this.selectedIndex === 0 ? this.options.length - 1 : this.selectedIndex - 1;
      this.updateList();
    } else if (kb.matches(data, "tui.select.down") || data === "j") {
      this.selectedIndex = this.selectedIndex === this.options.length - 1 ? 0 : this.selectedIndex + 1;
      this.updateList();
    } else if (kb.matches(data, "tui.select.confirm") || data === "\r" || data === "\n") {
      const picked = this.options[this.selectedIndex]!;
      const nextMode = picked.section === "chat" ? (picked.value as ChatMode) : this.currentMode;
      const nextRuntime = picked.section === "runtime" ? (picked.value as ChatRuntimeMode) : this.currentRuntimeMode;
      this.onSelect({ mode: nextMode, runtimeMode: nextRuntime });
    } else if (kb.matches(data, "tui.select.cancel") || matchesKey(data, "ctrl+c")) {
      this.onCancel();
    }
  }
}

export class SessionSelectorComponent extends SelectorPanel implements Focusable {
  capturesViewportInput = true;
  private _focused = false;
  private readonly searchInput: Input;
  private sessions: ChatSessionSummary[] = [];
  private filtered: ChatSessionSummary[] = [];
  private selectedIndex = 0;
  private loading = true;
  private errorMessage = "";
  private closed = false;

  get focused(): boolean {
    return this._focused;
  }

  set focused(value: boolean) {
    this._focused = value;
    this.searchInput.focused = value;
  }

  constructor(
    private readonly tui: TUI,
    private readonly currentSessionId: string,
    private readonly loadSessions: () => Promise<ChatSessionSummary[]>,
    private readonly onSelect: (session: ChatSessionSummary) => void,
    private readonly onCancel: () => void,
  ) {
    super();
    this.searchInput = new Input({
      prompt: `${theme.accent("›")} `,
      placeholder: "Filter sessions…",
      placeholderStyle: theme.dim,
    });
    this.addChild(new DynamicBorder());
    this.addChild(new Spacer(1));
    this.addChild(new Text(theme.bold(theme.accent("Resume Session")), 1, 0));
    this.addChild(new Text(theme.muted("Pick an existing session in this workspace."), 1, 0));
    this.addChild(new Spacer(1));
    this.addChild(this.searchInput);
    this.addChild(new Spacer(1));
    this.addChild(this.listContainer);
    this.addChild(new Spacer(1));
    this.addChild(new Text(`${keyHint("↑↓", "navigate")}  ${keyHint("enter", "resume")}  ${keyHint("esc", "cancel")}`, 1, 0));
    this.addChild(new Spacer(1));
    this.addChild(new DynamicBorder());

    this.updateList();
    void this.fetch();
  }

  close(): void {
    this.closed = true;
  }

  override render(width: number): readonly string[] {
    return this.renderPanel(width, this.tui, {
      title: "Resume Session", action: "resume", escape: "cancel", search: this.searchInput,
    });
  }

  private async fetch(): Promise<void> {
    try {
      const list = await this.loadSessions();
      if (this.closed) return;
      this.sessions = list;
      this.filtered = list;
      const idx = list.findIndex((s) => s.id === this.currentSessionId);
      this.selectedIndex = idx >= 0 ? idx : 0;
    } catch (error) {
      if (this.closed) return;
      this.errorMessage = error instanceof Error ? error.message : "Could not load sessions.";
    } finally {
      this.loading = false;
      this.updateList();
    }
  }

  private updateList(): void {
    this.listContainer.clear();
    if (this.loading) {
      this.listContainer.addChild(new Text(theme.accent("  ⠋ Loading sessions…"), 1, 0));
      this.tui.requestRender();
      return;
    }
    if (this.errorMessage) {
      this.listContainer.addChild(new Text(theme.error(`  ${this.errorMessage}`), 1, 0));
      this.tui.requestRender();
      return;
    }
    if (this.filtered.length === 0) {
      this.listContainer.addChild(new Text(theme.muted("  No matching sessions."), 1, 0));
      this.tui.requestRender();
      return;
    }
    const start = Math.max(0, Math.min(this.selectedIndex - Math.floor(MAX_VISIBLE_ROWS / 2), this.filtered.length - MAX_VISIBLE_ROWS));
    const end = Math.min(start + MAX_VISIBLE_ROWS, this.filtered.length);
    for (let i = start; i < end; i++) {
      const item = this.filtered[i]!;
      const selected = i === this.selectedIndex;
      const current = item.id === this.currentSessionId;
      const prefix = selected ? theme.accent("→ ") : "  ";
      const title = selected ? theme.bold(theme.accent(item.name)) : theme.text(item.name);
      const id = theme.dim(` ${item.id.slice(0, 12)}`);
      const check = current ? theme.success(" ✓") : "";
      this.addChoice(`${prefix}${title}${id}${check}`, selected);
    }
    this.tui.requestRender();
  }

  handleInput(data: string): void {
    const kb = getKeybindings();
    if (matchesKey(data, "ctrl+c") || kb.matches(data, "tui.select.cancel")) {
      this.close();
      this.onCancel();
      return;
    }
    if (kb.matches(data, "tui.select.up")) {
      if (this.filtered.length > 0) {
        this.selectedIndex = this.selectedIndex === 0 ? this.filtered.length - 1 : this.selectedIndex - 1;
        this.updateList();
      }
      return;
    }
    if (kb.matches(data, "tui.select.down")) {
      if (this.filtered.length > 0) {
        this.selectedIndex = this.selectedIndex === this.filtered.length - 1 ? 0 : this.selectedIndex + 1;
        this.updateList();
      }
      return;
    }
    if (kb.matches(data, "tui.select.confirm") || data === "\r" || data === "\n") {
      const picked = this.filtered[this.selectedIndex];
      if (picked) {
        this.close();
        this.onSelect(picked);
      }
      return;
    }
    this.searchInput.handleInput(data);
    const query = this.searchInput.getValue().trim();
    this.filtered = query
      ? fuzzyFilter(this.sessions, query, (s) => `${s.name} ${s.id}`)
      : this.sessions;
    this.selectedIndex = 0;
    this.updateList();
  }
}
