import { setTimeout as delay } from "node:timers/promises";
import type { ChatGateway, PairedChatSelection, SelectionPatch, SelectionSnapshot } from "./chat-gateway.js";

type SelectionApi = Pick<ChatGateway, "checkSessionAccess" | "updateSessionSelection" | "waitForSelection">;

/** One authenticated selection subscription per open terminal, independent of the node worker. */
export class ChatSelectionSync {
  private active?: AbortController;
  private pending = Promise.resolve();
  private revision?: string;

  constructor(
    private readonly api: SelectionApi,
    private readonly apply: (choice: PairedChatSelection) => void,
    private readonly warn: (message: string) => void,
  ) {}

  stop(): void {
    this.active?.abort();
    this.active = undefined;
    this.revision = undefined;
  }

  settled(): Promise<void> {
    return this.pending;
  }

  follow(id: string, snapshot: SelectionSnapshot | undefined): void {
    this.stop();
    if (!snapshot) return; // Local chat or a gateway without live selections.
    this.revision = snapshot.revision;
    this.active = new AbortController();
    void this.listen(id, snapshot.revision, this.active.signal);
  }

  save(id: string, choice: SelectionPatch): Promise<void> {
    const previous = this.revision;
    this.active?.abort();
    const controller = new AbortController();
    this.active = controller;
    // Serialize writes from selectors and shortcuts. An old write is still owed
    // to its original session, but its result must never restart an old watch.
    this.pending = this.pending.then(async () => {
      try {
        const saved = await this.api.updateSessionSelection(id, choice);
        if (controller.signal.aborted) return;
        // A partial save can include a concurrent edit from the browser.
        if (saved && (choice.mode !== saved.selection.mode || choice.provider !== saved.selection.provider ||
          choice.model !== saved.selection.model || choice.reasoningEffort !== saved.selection.reasoningEffort)) {
          this.apply(saved.selection);
        }
        this.follow(id, saved);
      } catch {
        if (controller.signal.aborted) return;
        this.warn("Could not save this selection to Jait. Check the connection and try again.");
        // Refresh even when the rejected write left the server revision
        // unchanged. The local selector already showed the attempted edit.
        if (previous || choice.mode !== undefined) void this.listen(id, undefined, controller.signal);
      }
    });
    return this.pending;
  }

  private async listen(id: string, revision: string | undefined, signal: AbortSignal): Promise<void> {
    let retry = 0;
    while (!signal.aborted) {
      try {
        // The wait carries no settings. Recheck access after every change or
        // disconnect before applying any values to the active editor.
        if (revision && !retry && !await this.api.waitForSelection(id, revision, signal)) continue;
        if (signal.aborted) return;
        const latest = await this.api.checkSessionAccess(id, signal);
        if (signal.aborted || !latest) return;
        if (latest.revision !== revision) {
          revision = this.revision = latest.revision;
          this.apply(latest.selection);
        }
        retry = 0;
      } catch {
        if (signal.aborted) return;
        if (!retry) this.warn("Chat settings are disconnected. Reconnecting…");
        retry = Math.min(10_000, retry ? retry * 2 : 500);
        await delay(retry, undefined, { signal, ref: false }).catch(() => undefined);
      }
    }
  }
}
