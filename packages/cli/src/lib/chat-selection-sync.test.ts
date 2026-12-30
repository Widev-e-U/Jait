import { describe, expect, test, vi } from "vitest";
import { ChatSelectionSync } from "./chat-selection-sync.js";
import type { SelectionSnapshot } from "./chat-gateway.js";

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => { resolve = done; });
  return { promise, resolve };
}

const start: SelectionSnapshot = {
  revision: "a".repeat(64),
  selection: { provider: "jait", model: "first", reasoningEffort: "high", mode: "plan" },
};
const next: SelectionSnapshot = {
  revision: "b".repeat(64),
  selection: { provider: "auto", model: null, reasoningEffort: null, mode: "ask" },
};
function setup() {
  const waitForSelection = vi.fn().mockImplementation(() => new Promise(() => {}));
  const checkSessionAccess = vi.fn().mockResolvedValue(next);
  const updateSessionSelection = vi.fn().mockResolvedValue(next);
  const apply = vi.fn();
  const warn = vi.fn();
  const sync = new ChatSelectionSync({ waitForSelection, checkSessionAccess, updateSessionSelection }, apply, warn);
  return { sync, waitForSelection, checkSessionAccess, updateSessionSelection, apply, warn };
}

describe("paired chat selection synchronization", () => {
  test("updates an idle terminal without an echo, and ignores a timed-out wait", async () => {
    const { sync, waitForSelection, checkSessionAccess, updateSessionSelection, apply } = setup();
    waitForSelection.mockResolvedValueOnce(false).mockResolvedValueOnce(true);
    sync.follow("one", start);
    await vi.waitFor(() => expect(apply).toHaveBeenCalledWith(next.selection));
    expect(checkSessionAccess).toHaveBeenCalledTimes(1);
    expect(updateSessionSelection).not.toHaveBeenCalled();
    expect(waitForSelection.mock.calls[2]!.slice(0, 2)).toEqual(["one", next.revision]);
    sync.stop();
    expect(waitForSelection.mock.calls[2]![2].aborted).toBe(true);
  });

  test("discards a late reply on a switch or local save", async () => {
    for (const switchSession of [true, false]) {
      const { sync, waitForSelection, checkSessionAccess, apply } = setup();
      const read = deferred<SelectionSnapshot>();
      waitForSelection.mockResolvedValueOnce(true);
      checkSessionAccess.mockReturnValueOnce(read.promise);
      sync.follow("one", start);
      await vi.waitFor(() => expect(checkSessionAccess).toHaveBeenCalledTimes(1));
      if (switchSession) sync.follow("two", next);
      else await sync.save("one", next.selection);
      expect(checkSessionAccess.mock.calls[0]![1].aborted).toBe(true);
      read.resolve(next);
      await read.promise;
      expect(apply).not.toHaveBeenCalled();
      expect(waitForSelection).toHaveBeenCalledTimes(2);
      sync.stop();
    }
  });

  test("serializes rapid changes, even when the previous save completes after a switch", async () => {
    const { sync, updateSessionSelection, waitForSelection } = setup();
    const saved = deferred<SelectionSnapshot>();
    updateSessionSelection.mockReturnValueOnce(saved.promise);
    const first = sync.save("one", start.selection);
    const last = sync.save("one", next.selection);
    await Promise.resolve();
    expect(updateSessionSelection).toHaveBeenCalledTimes(1);
    sync.follow("two", start);
    saved.resolve(start);
    await Promise.all([first, last]);
    expect(updateSessionSelection.mock.calls).toEqual([["one", start.selection], ["one", next.selection]]);
    expect(waitForSelection).toHaveBeenCalledTimes(1);
    expect(waitForSelection.mock.calls[0]![0]).toBe("two");
    sync.stop();
  });

  test("reauthorizes after an interruption, then resumes from the new revision", async () => {
    const { sync, waitForSelection, checkSessionAccess, apply, warn } = setup();
    waitForSelection.mockRejectedValueOnce(new Error("lost connection"));
    sync.follow("one", start);
    await vi.waitFor(() => expect(apply).toHaveBeenCalledWith(next.selection), { timeout: 2500 });
    expect(checkSessionAccess).toHaveBeenCalledTimes(1);
    expect(waitForSelection.mock.calls[1]!.slice(0, 2)).toEqual(["one", next.revision]);
    expect(warn).toHaveBeenCalledTimes(1);
    sync.stop();
  });

  test("uses the browser's new provider when saving only a mode", async () => {
    const { sync, updateSessionSelection, apply, waitForSelection } = setup();
    sync.follow("one", start);
    await sync.save("one", { mode: "ask" });
    expect(updateSessionSelection).toHaveBeenCalledWith("one", { mode: "ask" });
    expect(apply).toHaveBeenCalledWith(next.selection);
    expect(waitForSelection.mock.calls[1]!.slice(0, 2)).toEqual(["one", next.revision]);
    sync.stop();
  });

  test("restores the saved choice after a rejected edit even if the revision is unchanged", async () => {
    const { sync, checkSessionAccess, updateSessionSelection, apply, warn } = setup();
    checkSessionAccess.mockResolvedValueOnce(start);
    updateSessionSelection.mockRejectedValueOnce(new Error("invalid"));
    sync.follow("one", start);
    await sync.save("one", { reasoningEffort: "bad value" });
    await vi.waitFor(() => expect(apply).toHaveBeenCalledWith(start.selection));
    expect(warn).toHaveBeenCalledOnce();
    sync.stop();
  });

  test("does not subscribe on an older gateway or restart after exit", async () => {
    const { sync, waitForSelection, updateSessionSelection } = setup();
    sync.follow("one", undefined);
    expect(waitForSelection).not.toHaveBeenCalled();
    const saved = deferred<SelectionSnapshot>();
    updateSessionSelection.mockReturnValueOnce(saved.promise);
    const saving = sync.save("one", next.selection);
    sync.stop();
    saved.resolve(next);
    await saving;
    expect(waitForSelection).not.toHaveBeenCalled();
  });
});
