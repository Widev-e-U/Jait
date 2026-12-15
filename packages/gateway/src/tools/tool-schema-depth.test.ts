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
    const questionsItems = pruned.properties.questions.items as never as { required?: unknown };
    const optionsItems = pruned.properties.questions.items.properties.options.items as never as { required?: unknown };
    expect(questionsItems.required).toEqual(["id", "header", "question"]);
    expect(optionsItems.required).toEqual(["label"]);
    for (const required of [questionsItems.required, optionsItems.required]) {
      expect(Array.isArray(required)).toBe(true);
      expect((required as unknown[]).every(entry => typeof entry === "string")).toBe(true);
    }
    const serialized = JSON.stringify(pruned);
    expect(serialized).not.toContain('"type":{}');
    expect(serialized).not.toContain('"description":{}');
    expect(serialized).not.toContain('"required":{}');
  });

  it("preserves scalar type/description for nested user.ask options items", () => {
    // Mirrors the real createUserAskTool shape: root -> questions items -> options items -> leaves.
    const schema = {
      type: "object",
      required: ["questions"],
      properties: {
        questions: {
          type: "array",
          items: {
            type: "object",
            properties: {
              question: { type: "string", description: "Question text." },
              options: {
                type: "array",
                items: {
                  type: "object",
                  properties: {
                    label: { type: "string", description: "Choice label." },
                    description: { type: "string", description: "Optional choice description." },
                    recommended: { type: "boolean", description: "Whether this choice is recommended." },
                  },
                },
              },
            },
          },
        },
      },
    };
    const walk = (value: unknown, keys: string[]): Record<string, Record<string, unknown>> => {
      let current: unknown = value;
      for (const key of keys) current = (current as Record<string, unknown>)[key];
      return current as Record<string, Record<string, unknown>>;
    };
    const leaves = walk(pruneToolSchemaDepth(schema), ["properties", "questions", "items", "properties", "options", "items", "properties"]);
    expect(leaves.label).toEqual({ type: "string", description: "Choice label." });
    expect(leaves.description).toEqual({ type: "string", description: "Optional choice description." });
    expect(leaves.recommended).toEqual({ type: "boolean", description: "Whether this choice is recommended." });
  });

  it("preserves type and description on a subtree that collapses past the cap", () => {
    let deep: unknown = { type: "string", description: "deep leaf", properties: { nested: { type: "number" } } };
    for (let i = 0; i < MAX_TOOL_SCHEMA_DEPTH + 1; i++) deep = { child: deep };
    let node: unknown = pruneToolSchemaDepth(deep);
    for (let i = 0; i < MAX_TOOL_SCHEMA_DEPTH + 1; i++) node = (node as Record<string, unknown>)["child"];
    expect(node).toEqual({ type: "string", description: "deep leaf" });
  });

  it("keeps scalar arrays past the cap valid instead of collapsing them to {}", () => {
    let deep: unknown = { type: "string", enum: ["a", "b"] };
    for (let i = 0; i < MAX_TOOL_SCHEMA_DEPTH; i++) deep = { child: deep };
    let node: unknown = pruneToolSchemaDepth(deep);
    for (let i = 0; i < MAX_TOOL_SCHEMA_DEPTH; i++) node = (node as Record<string, unknown>)["child"];
    expect(node).toEqual({ type: "string", enum: ["a", "b"] });
  });

  it("keeps descriptions on collapsed subtrees", () => {
    let deep: Record<string, unknown> = { type: "object", description: "deep detail" };
    for (let i = 0; i < MAX_TOOL_SCHEMA_DEPTH + 1; i++) deep = { child: deep };
    const pruned = JSON.stringify(pruneToolSchemaDepth(deep));
    expect(pruned).toContain("deep detail");
    expect(schemaDepth(JSON.parse(pruned))).toBeLessThanOrEqual(MAX_TOOL_SCHEMA_DEPTH + 2);
  });
  it("preserves scalar leaves from the real user.ask tool schema (#271)", () => {
    // Real createUserAskTool shape: root -> questions items (required) ->
    // options items (required label) -> scalar leaves. All must survive pruning.
    const schema = {
      type: "object",
      required: ["questions"],
      properties: {
        questions: {
          type: "array",
          items: {
            type: "object",
            required: ["id", "header", "question"],
            properties: {
              id: { type: "string", description: "Stable question id." },
              header: { type: "string", description: "Short label." },
              question: { type: "string", description: "Full question text." },
              allowFreeformInput: { type: "boolean", description: "Allow typed answer." },
              multiSelect: { type: "boolean", description: "Allow several choices." },
              options: {
                type: "array",
                items: {
                  type: "object",
                  required: ["label"],
                  properties: {
                    label: { type: "string", description: "Choice label." },
                    description: { type: "string", description: "Optional choice description." },
                    recommended: { type: "boolean", description: "Whether this choice is recommended." },
                  },
                },
              },
            },
          },
        },
      },
    };
    const pruned = pruneToolSchemaDepth(schema) as never as {
      properties: { questions: { items: { required: string[]; properties: Record<string, unknown> & { options: { items: { required: string[]; properties: Record<string, unknown> } } } } } };
    };
    const items = pruned.properties.questions.items;
    expect(items.required).toEqual(["id", "header", "question"]);
    expect(items.properties.id).toEqual({ type: "string", description: "Stable question id." });
    expect(items.properties.allowFreeformInput).toEqual({ type: "boolean", description: "Allow typed answer." });
    expect(items.properties.options.items.required).toEqual(["label"]);
    expect(items.properties.options.items.properties.label).toEqual({ type: "string", description: "Choice label." });
    expect(items.properties.options.items.properties.recommended).toEqual({ type: "boolean", description: "Whether this choice is recommended." });
  });
});

it("preserves scalar unions while pruning nested arrays at the depth limit", () => {
  const schema = [null, "enum", 0, ["nested"], { type: ["string", "null"], description: "value", enum: [1] },
    { type: ["number", 42], description: false }];
  expect(pruneToolSchemaDepth(schema, MAX_TOOL_SCHEMA_DEPTH + 1)).toEqual([
    null, "enum", 0, [], { type: ["string", "null"], description: "value" }, {},
  ]);
});
