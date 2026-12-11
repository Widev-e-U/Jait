import { describe, expect, it } from "vitest";
import { pruneToolSchemaDepth, MAX_TOOL_SCHEMA_DEPTH } from "./tool-schema-depth.js";

function schemaDepth(value: unknown): number {
  if (Array.isArray(value)) return 1 + Math.max(0, ...value.map(schemaDepth));
  if (value !== null && typeof value === "object") return 1 + Math.max(0, ...Object.values(value).map(schemaDepth));
  return 0;
}

describe("pruneToolSchemaDepth", () => {
  it("caps deeply nested bridged schemas so providers accept the request", () => {
    let deep: Record<string, unknown> = { type: "string", description: "leaf" };
    for (let i = 0; i < 20; i++) deep = { type: "object", properties: { child: deep } };
    expect(schemaDepth(deep)).toBeGreaterThan(MAX_TOOL_SCHEMA_DEPTH + 5);
    const pruned = pruneToolSchemaDepth(deep) as Record<string, unknown>;
    expect(schemaDepth(pruned)).toBeLessThanOrEqual(MAX_TOOL_SCHEMA_DEPTH + 2);
    expect(pruned).toMatchObject({ type: "object", properties: { child: { type: "object" } } });
  });

  it("leaves shallow schemas structurally intact", () => {
    const schema = { type: "object", properties: { name: { type: "string" } }, required: ["name"] };
    expect(pruneToolSchemaDepth(schema)).toEqual(schema);
  });

  it("keeps descriptions on collapsed subtrees", () => {
    let deep: Record<string, unknown> = { type: "object", description: "deep detail" };
    for (let i = 0; i < MAX_TOOL_SCHEMA_DEPTH + 1; i++) deep = { child: deep };
    const pruned = JSON.stringify(pruneToolSchemaDepth(deep));
    expect(pruned).toContain("deep detail");
    expect(schemaDepth(JSON.parse(pruned))).toBeLessThanOrEqual(MAX_TOOL_SCHEMA_DEPTH + 2);
  });
});
