import { describe, expect, it } from "vitest";
import { pruneToolSchemaDepth, MAX_TOOL_SCHEMA_DEPTH } from "./tool-schema-depth.js";
import { createUserAskTool } from "./user-question-tools.js";
import { UserQuestionService } from "../services/user-questions.js";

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

  it("keeps scalar values at the depth boundary in the real user.ask schema", () => {
    const tool = createUserAskTool(new UserQuestionService());
    const pruned = pruneToolSchemaDepth(tool.parameters) as {
      properties: { questions: { items: { properties: { options: { items: { properties: Record<string, unknown> } } } } } };
    };
    const optionProperties = pruned.properties.questions.items.properties.options.items.properties;
    // Regression: options sit at the depth cap, so their leaf values were
    // replaced with {} ({"type":{},"description":{}}), which providers
    // reject as an invalid JSON schema for the whole request.
    expect(optionProperties.label).toEqual({ type: "string", description: "Choice label." });
    expect(optionProperties.description).toEqual({ type: "string", description: "Optional choice description." });
    expect(optionProperties.recommended).toEqual({ type: "boolean", description: "Whether this choice is recommended." });
  });

  it("keeps descriptions on collapsed subtrees", () => {
    let deep: Record<string, unknown> = { type: "object", description: "deep detail" };
    for (let i = 0; i < MAX_TOOL_SCHEMA_DEPTH + 1; i++) deep = { child: deep };
    const pruned = JSON.stringify(pruneToolSchemaDepth(deep));
    expect(pruned).toContain("deep detail");
    expect(schemaDepth(JSON.parse(pruned))).toBeLessThanOrEqual(MAX_TOOL_SCHEMA_DEPTH + 2);
  });
});
