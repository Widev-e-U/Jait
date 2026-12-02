/**
 * A small, deterministic JSON Schema subset for `json` gates: type, required,
 * properties, items, enum and simple bounds. Plans are validated against the
 * subset up front, so an unknown keyword is an error rather than silently ignored.
 */
import type { WorkflowJsonSchema } from "@jait/shared/types";

const TYPES = new Set(["object", "array", "string", "number", "integer", "boolean", "null"]);
const KEYWORDS = new Set([
  "type", "required", "properties", "items", "enum",
  "minItems", "maxItems", "minLength", "maxLength", "minimum", "maximum",
]);
const MAX_DEPTH = 8;
const MAX_NODES = 200;
const MAX_ENUM = 50;
const MAX_ERRORS = 20;

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** The schema in canonical form, or an error message when it is outside the subset. */
export function readJsonSchema(raw: unknown): { ok: true; schema: WorkflowJsonSchema } | { ok: false; reason: string } {
  let nodes = 0;
  const visit = (value: unknown, path: string, depth: number): WorkflowJsonSchema | string => {
    nodes += 1;
    if (nodes > MAX_NODES) return `schema has more than ${MAX_NODES} nodes`;
    if (depth > MAX_DEPTH) return `schema is nested deeper than ${MAX_DEPTH} levels`;
    if (!isRecord(value)) return `${path} must be an object`;
    const schema: WorkflowJsonSchema = {};
    for (const [key, entry] of Object.entries(value)) {
      if (!KEYWORDS.has(key)) return `${path}.${key} is not a supported keyword`;
      switch (key) {
        case "type":
          if (typeof entry !== "string" || !TYPES.has(entry)) return `${path}.type must be one of ${[...TYPES].join(", ")}`;
          schema.type = entry as WorkflowJsonSchema["type"];
          break;
        case "required":
          if (!Array.isArray(entry) || entry.length > 100 || entry.some((name) => typeof name !== "string" || name.length > 200)) {
            return `${path}.required must be an array of at most 100 property names`;
          }
          schema.required = [...new Set(entry as string[])];
          break;
        case "properties": {
          if (!isRecord(entry)) return `${path}.properties must be an object`;
          const properties: Record<string, WorkflowJsonSchema> = {};
          for (const [name, child] of Object.entries(entry)) {
            const read = visit(child, `${path}.properties.${name}`, depth + 1);
            if (typeof read === "string") return read;
            properties[name] = read;
          }
          schema.properties = properties;
          break;
        }
        case "items": {
          const read = visit(entry, `${path}.items`, depth + 1);
          if (typeof read === "string") return read;
          schema.items = read;
          break;
        }
        case "enum":
          if (
            !Array.isArray(entry)
            || entry.length === 0
            || entry.length > MAX_ENUM
            || entry.some((item) => item !== null && !["string", "number", "boolean"].includes(typeof item))
          ) {
            return `${path}.enum must list 1-${MAX_ENUM} strings, numbers, booleans or null`;
          }
          schema.enum = entry as WorkflowJsonSchema["enum"];
          break;
        default: {
          if (typeof entry !== "number" || !Number.isFinite(entry)) return `${path}.${key} must be a number`;
          if (key !== "minimum" && key !== "maximum" && (!Number.isInteger(entry) || entry < 0)) {
            return `${path}.${key} must be a non-negative integer`;
          }
          (schema as Record<string, unknown>)[key] = entry;
        }
      }
    }
    return schema;
  };
  const result = visit(raw, "schema", 0);
  return typeof result === "string" ? { ok: false, reason: result } : { ok: true, schema: result };
}

function typeOf(value: unknown): string {
  if (value === null) return "null";
  if (Array.isArray(value)) return "array";
  return typeof value;
}

function matchesType(value: unknown, type: NonNullable<WorkflowJsonSchema["type"]>): boolean {
  if (type === "integer") return typeof value === "number" && Number.isInteger(value);
  if (type === "number") return typeof value === "number" && Number.isFinite(value);
  return typeOf(value) === type;
}

/** Validation errors for a parsed JSON value, at most twenty. An empty list means the value satisfies the schema. */
export function checkJsonAgainstSchema(value: unknown, schema: WorkflowJsonSchema): string[] {
  const errors: string[] = [];
  const add = (message: string) => {
    if (errors.length < MAX_ERRORS) errors.push(message);
  };
  const visit = (node: unknown, rule: WorkflowJsonSchema, path: string): void => {
    if (errors.length >= MAX_ERRORS) return;
    if (rule.type && !matchesType(node, rule.type)) {
      add(`${path} should be ${rule.type}, found ${typeOf(node)}`);
      return;
    }
    if (rule.enum && !rule.enum.some((option) => option === node)) add(`${path} is not one of the allowed values`);
    if (typeof node === "string") {
      if (rule.minLength !== undefined && node.length < rule.minLength) add(`${path} is shorter than ${rule.minLength}`);
      if (rule.maxLength !== undefined && node.length > rule.maxLength) add(`${path} is longer than ${rule.maxLength}`);
    }
    if (typeof node === "number") {
      if (rule.minimum !== undefined && node < rule.minimum) add(`${path} is below ${rule.minimum}`);
      if (rule.maximum !== undefined && node > rule.maximum) add(`${path} is above ${rule.maximum}`);
    }
    if (Array.isArray(node)) {
      if (rule.minItems !== undefined && node.length < rule.minItems) add(`${path} has fewer than ${rule.minItems} items`);
      if (rule.maxItems !== undefined && node.length > rule.maxItems) add(`${path} has more than ${rule.maxItems} items`);
      if (rule.items) node.forEach((item, index) => visit(item, rule.items as WorkflowJsonSchema, `${path}[${index}]`));
    }
    if (isRecord(node)) {
      for (const name of rule.required ?? []) {
        if (!Object.prototype.hasOwnProperty.call(node, name)) add(`${path}.${name} is required`);
      }
      for (const [name, child] of Object.entries(rule.properties ?? {})) {
        if (Object.prototype.hasOwnProperty.call(node, name)) visit(node[name], child, `${path}.${name}`);
      }
    }
  };
  visit(value, schema, "$");
  return errors;
}
