import { describe, expect, it } from "vitest";
import { ContextEvidence, createContextReadTool } from "./context-evidence.js";
import { boundModelData } from "./model-result.js";

describe("recoverable tool evidence", () => {
  it("keeps terminal completion handles and diagnostics within the projection budget", () => {
    const input = { output: "started\n" + "noise ".repeat(5000) + "\nERROR at completion", executionId: "exec", status: "failed", exitCode: 1, coverage: { complete: false } };
    const before = JSON.stringify(input);
    const bounded = boundModelData(input, 1024) as Record<string, unknown>;
    expect(JSON.stringify(bounded).length).toBeLessThanOrEqual(1024);
    expect(bounded.executionId).toBe("exec");
    expect(bounded.coverage).toEqual({ complete: false });
    expect(bounded.preview).toContain("started");
    expect(bounded.preview).toContain("ERROR at completion");
    expect(JSON.stringify(input)).toBe(before);
  });
  it("advertises the accepted page size and explains how to recover from an oversized request", () => {
    const store = new ContextEvidence();
    const scope = { sessionId: "s", userId: "owner" };
    const reference = store.save(scope, "x".repeat(8_001))!;
    const page = store.read(scope, reference, 0, 8_000);
    expect(page).toMatchObject({ ok: true, data: { nextOffset: 8_000 } });
    expect(store.read(scope, reference, 8_000)).toMatchObject({ ok: true, data: { content: "x" } });
    const description = createContextReadTool().parameters.properties.limit?.description;
    expect(description).toContain("from 2 to 8000");
    expect(description).toContain("nextOffset");
    expect(store.read(scope, reference, 0, 8_001)).toMatchObject({ ok: false, message: `Invalid limit. ${description}` });
  });
  it("finds literal tail evidence, paginates matches and preserves owner/session/expiry checks", () => {
    let now = 1000;
    const store = new ContextEvidence(undefined, () => now);
    const scope = { sessionId: "s", userId: "owner" };
    const text = "noise ".repeat(4000) + "ERROR 🦀 first " + ".".repeat(100) + "ERROR second";
    const ref = store.save(scope, text)!;
    const first = store.read(scope, ref, 0, 60, "ERROR");
    const page = first.data as { content: string; nextOffset: number; matchOffset: number };
    expect(page.content).toContain("ERROR 🦀 first");
    expect(page.matchOffset).toBe(text.indexOf("ERROR"));
    expect((store.read(scope, ref, page.nextOffset, 60, "ERROR").data as { content: string }).content).toContain("ERROR second");
    expect((store.read(scope, ref, 0, 60, "error").data as { matchOffset: null }).matchOffset).toBeNull();
    for (const query of ["", "a".repeat(257)]) expect(store.read(scope, ref, 0, 60, query).ok).toBe(false);
    expect(store.read({ ...scope, userId: "other" }, ref, 0, 60, "ERROR").ok).toBe(false);
    expect(store.read({ ...scope, sessionId: "other" }, ref, 0, 60, "ERROR").ok).toBe(false);
    now += 86_400_001;
    expect(store.read(scope, ref, 0, 60, "ERROR").ok).toBe(false);
  });
  it("advises pagination instead of chat.traces when a tool payload exceeds the evidence limit", () => {
    const store = new ContextEvidence();
    const scope = { sessionId: "s", userId: "owner" };
    const oversized = store.project({ ok: true, message: "Huge room", data: { text: "a".repeat(1_050_000) } }, scope, 2_000);
    const parsed = JSON.parse(oversized.content) as { contextEvidence: { available: boolean; recovery: string } };
    expect(parsed.contextEvidence.available).toBe(false);
    expect(parsed.contextEvidence.recovery).toContain("pagination");
    expect(parsed.contextEvidence.recovery).not.toContain("chat.traces");
  });
});
