import { appendFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { openVibeUsageJournal, VibeUsageJournal } from "./vibe-usage.js";

const temporaryDirectories: string[] = [];

afterEach(() => {
  for (const path of temporaryDirectories.splice(0)) rmSync(path, { recursive: true, force: true });
});

function fixture() {
  const home = mkdtempSync(join(tmpdir(), "jait-vibe-usage-"));
  temporaryDirectories.push(home);
  const sessionId = "123e4567-e89b-42d3-a456-426614174000";
  const unifiedRoot = join(home, ".vibe", "logs", "session", "unified");
  const root = join(unifiedRoot, sessionId, "journal");
  mkdirSync(root, { recursive: true });
  return { home, sessionId, unifiedRoot, root, path: join(root, "0000000000000001.jsonl") };
}

function modelCall(actionId: string, inputTokens: number, outputTokens: number, cachedInputTokens = 0): string {
  return JSON.stringify({
    type: "action_result",
    payload: {
      action_id: actionId,
      result: {
        action_id: actionId,
        result: {
          usage: {
            input_tokens: inputTokens,
            output_tokens: outputTokens,
            cached_input_tokens: cachedInputTokens,
            total_tokens: inputTokens + outputTokens,
          },
        },
      },
    },
  }) + "\n";
}

describe("VibeUsageJournal", () => {
  it("reads only new model calls and deduplicates their action ids", () => {
    const { unifiedRoot, sessionId, path } = fixture();
    writeFileSync(path, modelCall("before-jait", 999, 9));
    const journal = new VibeUsageJournal(unifiedRoot, sessionId);
    journal.beginTurn();
    appendFileSync(path,
      modelCall("action-1", 100, 20, 40)
      + modelCall("action-1", 100, 20, 40).replace("action_result", "core_input")
      + "not json\n"
      + modelCall("action-1", 100, 20, 40)
      + JSON.stringify({ type: "action_result", payload: { result: { result: { usage: { input_tokens: 500, output_tokens: 50 } } } } }) + "\n"
      + modelCall("action-2", 50, 5),
    );

    expect(journal.readTurnUsage()).toEqual([
      expect.objectContaining({
        id: "vibe:action-1", scope: "turn", inputTokens: 100, outputTokens: 20, cachedInputTokens: 40, totalTokens: 120,
      }),
      expect.objectContaining({ id: "vibe:action-2", scope: "turn", inputTokens: 50, outputTokens: 5, totalTokens: 55 }),
    ]);
    journal.beginTurn();
    expect(journal.readTurnUsage()).toEqual([]);
  });

  it("retries an incomplete trailing line after the writer finishes it", () => {
    const { unifiedRoot, sessionId, path } = fixture();
    const journal = new VibeUsageJournal(unifiedRoot, sessionId);
    const line = modelCall("partial-action", 10, 2);
    const split = line.indexOf("input_tokens") + 8;
    journal.beginTurn();
    appendFileSync(path, line.slice(0, split));
    expect(journal.readTurnUsage()).toEqual([]);

    journal.beginTurn();
    appendFileSync(path, line.slice(split));
    expect(journal.readTurnUsage()).toEqual([
      expect.objectContaining({ id: "vibe:partial-action", inputTokens: 10, outputTokens: 2 }),
    ]);
  });

  it("includes journal files created by a later generation", () => {
    const { unifiedRoot, sessionId, root, path } = fixture();
    const journal = new VibeUsageJournal(unifiedRoot, sessionId);
    journal.beginTurn();
    appendFileSync(path, modelCall("first-generation", 10, 1));
    expect(journal.readTurnUsage()).toHaveLength(1);

    journal.beginTurn();
    writeFileSync(join(root, "0000000000000002.jsonl"), modelCall("second-generation", 20, 2));
    expect(journal.readTurnUsage()).toEqual([
      expect.objectContaining({ id: "vibe:second-generation", inputTokens: 20, outputTokens: 2 }),
    ]);
  });

  it("includes linked child journals and excludes unrelated sessions", () => {
    const { unifiedRoot, sessionId, path } = fixture();
    const journal = new VibeUsageJournal(unifiedRoot, sessionId);
    journal.beginTurn();
    appendFileSync(path, modelCall("root-action", 10, 1));

    const childRoot = join(unifiedRoot, `child-${"a".repeat(24)}`);
    mkdirSync(join(childRoot, "journal"), { recursive: true });
    writeFileSync(join(childRoot, "listing-summary.json"), JSON.stringify({
      entry: { session: { rootSessionId: sessionId } },
    }));
    writeFileSync(join(childRoot, "journal", "0000000000000001.jsonl"), modelCall("child-action", 20, 2));

    const unrelatedRoot = join(unifiedRoot, `child-${"b".repeat(24)}`);
    mkdirSync(join(unrelatedRoot, "journal"), { recursive: true });
    writeFileSync(join(unrelatedRoot, "listing-summary.json"), JSON.stringify({
      entry: { session: { rootSessionId: "123e4567-e89b-42d3-a456-426614174999" } },
    }));
    writeFileSync(join(unrelatedRoot, "journal", "0000000000000001.jsonl"), modelCall("unrelated-action", 999, 9));

    expect(journal.readTurnUsage()).toEqual([
      expect.objectContaining({ id: "vibe:root-action", inputTokens: 10, outputTokens: 1 }),
      expect.objectContaining({ id: "vibe:child-action", inputTokens: 20, outputTokens: 2 }),
    ]);
  });

  it("opens only a valid Vibe session directory", () => {
    const { home, sessionId } = fixture();
    expect(openVibeUsageJournal(home, sessionId)).toBeInstanceOf(VibeUsageJournal);
    expect(openVibeUsageJournal(home, "../../other-session")).toBeUndefined();
    expect(openVibeUsageJournal(undefined, sessionId)).toBeUndefined();
    expect(openVibeUsageJournal(home, "123e4567-e89b-42d3-a456-426614174999")).toBeUndefined();
  });

  it("honors VIBE_HOME instead of the default home directory", () => {
    const { home, sessionId } = fixture();
    const vibeHome = join(home, "custom-vibe");
    mkdirSync(join(vibeHome, "logs", "session", "unified", sessionId, "journal"), { recursive: true });
    const missingHome = join(home, "missing");
    expect(openVibeUsageJournal(missingHome, sessionId, vibeHome)).toBeInstanceOf(VibeUsageJournal);
    expect(openVibeUsageJournal(missingHome, sessionId)).toBeUndefined();
  });
});
