import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import type { VerificationCheck } from "@jait/shared/types";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { createArtifactVerifier } from "./artifact-verifier.js";
import { checkJsonAgainstSchema, readJsonSchema } from "./json-schema-lite.js";

async function artifactsRoot(): Promise<string> {
  const root = resolve(import.meta.dirname, "../../../../../.jait/artifacts");
  await mkdir(root, { recursive: true });
  return root;
}

describe("content and json gates", () => {
  let base: string;
  const repositories = { getById: () => ({ id: "repo", userId: "owner", deviceId: null, localPath: base }) } as never;

  beforeEach(async () => {
    base = await mkdtemp(join(await artifactsRoot(), "jait-file-gates-"));
    await mkdir(join(base, "docs"), { recursive: true });
    await writeFile(join(base, "docs", "report.md"), "# Report\nSee https://example.com\n\n## Sources\n- one\n");
    await writeFile(join(base, "docs", "data.json"), JSON.stringify({ sources: [{ title: "A", url: "https://a.example" }] }));
    await writeFile(join(base, "docs", "broken.json"), "{ not json");
  });

  afterEach(async () => {
    await rm(base, { recursive: true, force: true });
  });

  function run(check: VerificationCheck) {
    return createArtifactVerifier(repositories).run({
      userId: "owner", repoId: "repo", check, runId: "r", taskId: "t", attemptId: "a",
      workspacePath: null, signal: new AbortController().signal,
    });
  }

  it("passes content checks that hold and lists every one that fails", async () => {
    await expect(run({ kind: "content", path: "docs/report.md", contains: ["## Sources"], matches: "https?://", minBytes: 10 }))
      .resolves.toMatchObject({ passed: true });
    const failed = await run({ kind: "content", path: "docs/report.md", contains: ["## Method"], notContains: ["Report"], minBytes: 10_000 });
    expect(failed.passed).toBe(false);
    expect(failed.detail).toContain('missing "## Method"');
    expect(failed.detail).toContain('must not contain "Report"');
    expect(failed.detail).toContain("fewer than 10000");
  });

  it("checks JSON syntax and the schema subset", async () => {
    const schema = { type: "object" as const, required: ["sources"], properties: { sources: { type: "array" as const, minItems: 1 } } };
    await expect(run({ kind: "json", path: "docs/data.json", schema })).resolves.toMatchObject({ passed: true });
    await expect(run({ kind: "json", path: "docs/data.json", schema: { ...schema, properties: { sources: { type: "array", minItems: 3 } } } }))
      .resolves.toMatchObject({ passed: false, detail: expect.stringContaining("fewer than 3 items") });
    await expect(run({ kind: "json", path: "docs/broken.json" })).resolves.toMatchObject({ passed: false, detail: expect.stringContaining("not valid JSON") });
  });

  it("fails closed for missing files and paths outside the repository", async () => {
    await expect(run({ kind: "content", path: "docs/none.md", contains: ["x"] })).resolves.toMatchObject({ passed: false });
    await expect(run({ kind: "json", path: "../etc/passwd" })).resolves.toMatchObject({ passed: false });
  });
});

describe("json schema subset", () => {
  it("rejects unsupported keywords and malformed bounds", () => {
    expect(readJsonSchema({ type: "object", additionalProperties: false }).ok).toBe(false);
    expect(readJsonSchema({ minItems: -1 }).ok).toBe(false);
    expect(readJsonSchema({ type: "tuple" }).ok).toBe(false);
    expect(readJsonSchema({ enum: [] }).ok).toBe(false);
  });

  it("reports nested violations with their path", () => {
    const parsed = readJsonSchema({
      type: "object",
      required: ["items"],
      properties: { items: { type: "array", items: { type: "object", required: ["id"], properties: { id: { type: "integer", minimum: 1 } } } } },
    });
    if (!parsed.ok) throw new Error(parsed.reason);
    expect(checkJsonAgainstSchema({ items: [{ id: 1 }, { id: 0 }, {}] }, parsed.schema)).toEqual([
      "$.items[1].id is below 1",
      "$.items[2].id is required",
    ]);
    expect(checkJsonAgainstSchema({}, parsed.schema)).toEqual(["$.items is required"]);
    expect(checkJsonAgainstSchema({ items: [{ id: 2 }] }, parsed.schema)).toEqual([]);
  });
});
