/**
 * Built-in plan templates: general-purpose shapes for common workflows. A
 * template is only a starting point. Instantiating it fills `{{name}}`
 * placeholders in every string, validates the result like any plan, and returns
 * tasks that are still `proposed`: the owner reviews and approves them in the
 * plan dialog before anything runs.
 */
import type { PlanTemplate } from "@jait/shared/types";
import { type PlanGraphIssue, validatePlanGraph } from "./dag.js";

export const PLAN_TEMPLATES: readonly PlanTemplate[] = [
  {
    id: "code-migration",
    title: "Port a module to another language or framework",
    description:
      "Analyze the source module, port it in an isolated worktree with the tests protected, then run the parity check on the combined result in a check-only task.",
    parameters: [
      { name: "source", description: "Path of the module to port, e.g. src/parser.ts" },
      { name: "target", description: "Path of the new implementation, e.g. rust/src/parser.rs" },
      { name: "tests", description: "Path of the tests that must keep passing and stay untouched", default: "tests" },
      { name: "testCommand", description: "Command that runs the parity tests" },
    ],
    tasks: [
      {
        id: "analyze",
        title: "Summarize the behavior of {{source}}",
        description:
          "Read {{source}} and the tests under {{tests}}. Report the observable behavior, edge cases and uncovered cases so the porting task can rely on them.",
        resources: { reads: ["{{source}}", "{{tests}}"] },
        tools: ["file.read", "file.list", "search"],
        verification: [{ id: "source-exists", label: "Source module exists", check: { kind: "artifact", path: "{{source}}" } }],
      },
      {
        id: "port",
        title: "Port {{source}} to {{target}}",
        description:
          "Use the analysis report to implement {{target}} with the same observable behavior as {{source}}. Run the tests yourself before you report.",
        dependsOn: ["analyze"],
        resources: { reads: ["{{source}}"], writes: ["{{target}}"], protectTests: true },
        tools: ["file.read", "file.list", "search", "file.write", "file.patch", "terminal.run"],
        verification: [
          { id: "target-exists", label: "New implementation exists", check: { kind: "artifact", path: "{{target}}" } },
          { id: "tests", label: "Parity tests pass in the worktree", check: { kind: "command", command: "{{testCommand}}" } },
        ],
      },
      {
        id: "verify",
        title: "Check the combined result",
        description: "Check-only task: runs the parity tests again on the run's review branch after the port is integrated.",
        dependsOn: ["port"],
        worker: { kind: "none" },
        resources: { reads: ["."] },
        verification: [{ id: "combined-tests", label: "Parity tests pass on the review branch", check: { kind: "command", command: "{{testCommand}}" } }],
      },
    ],
  },
  {
    id: "feature-with-tests",
    title: "Implement a feature with tests",
    description:
      "Write the tests first, implement the feature against them with the tests protected, and check the combined result in a check-only task.",
    parameters: [
      { name: "feature", description: "What to build, in one or two sentences" },
      { name: "sourceDir", description: "Directory the implementation goes in, e.g. src/feature" },
      { name: "testFile", description: "Test file the first task writes, e.g. tests/feature.test.ts" },
      { name: "testCommand", description: "Command that runs the test suite" },
    ],
    tasks: [
      {
        id: "tests",
        title: "Write failing tests for the feature",
        description: "Write tests in {{testFile}} that describe this feature: {{feature}}. Do not implement the feature.",
        resources: { reads: ["{{sourceDir}}"], writes: ["{{testFile}}"] },
        tools: ["file.read", "file.list", "search", "file.write", "file.patch"],
        verification: [{ id: "test-file", label: "Test file exists", check: { kind: "artifact", path: "{{testFile}}" } }],
      },
      {
        id: "implement",
        title: "Implement the feature",
        description: "Implement this feature in {{sourceDir}} so the tests in {{testFile}} pass: {{feature}}",
        dependsOn: ["tests"],
        resources: { reads: ["{{testFile}}"], writes: ["{{sourceDir}}"], protectTests: true },
        tools: ["file.read", "file.list", "search", "file.write", "file.patch", "terminal.run"],
        verification: [{ id: "suite", label: "Test suite passes", check: { kind: "command", command: "{{testCommand}}" } }],
      },
      {
        id: "verify",
        title: "Check the combined result",
        description: "Check-only task: runs the suite on the run's review branch with both tasks integrated.",
        dependsOn: ["implement"],
        worker: { kind: "none" },
        resources: { reads: ["."] },
        verification: [{ id: "combined", label: "Suite passes on the review branch", check: { kind: "command", command: "{{testCommand}}" } }],
      },
    ],
  },
  {
    id: "research-report",
    title: "Research a question and write a sourced report",
    description:
      "Gather sources from the web, draft a report with citations, and pass it through structure, content and review gates. Needs no code.",
    parameters: [
      { name: "question", description: "The research question" },
      { name: "report", description: "Path of the report to write", default: "docs/research/report.md" },
      { name: "sources", description: "Path of the source list to write", default: "docs/research/sources.json" },
    ],
    tasks: [
      {
        id: "sources",
        title: "Gather sources",
        description:
          'Search the web for reliable sources on: {{question}}. Write {{sources}} as JSON: {"sources":[{"title","url","summary"}]} with at least three entries you actually fetched.',
        resources: { writes: ["{{sources}}"] },
        tools: ["web.search", "web.fetch", "file.read", "file.write"],
        verification: [{
          id: "sources-json",
          label: "Source list is well-formed",
          check: {
            kind: "json",
            path: "{{sources}}",
            schema: {
              type: "object",
              required: ["sources"],
              properties: {
                sources: {
                  type: "array",
                  minItems: 3,
                  items: {
                    type: "object",
                    required: ["title", "url", "summary"],
                    properties: { title: { type: "string", minLength: 1 }, url: { type: "string", minLength: 8 }, summary: { type: "string", minLength: 1 } },
                  },
                },
              },
            },
          },
        }],
      },
      {
        id: "draft",
        title: "Draft the report",
        description: "Using only the sources in {{sources}}, write {{report}} answering: {{question}}. Cite sources by URL and end with a Sources section.",
        dependsOn: ["sources"],
        resources: { reads: ["{{sources}}"], writes: ["{{report}}"] },
        tools: ["file.read", "file.write", "file.patch", "web.fetch"],
        verification: [
          { id: "structure", label: "Report has a sources section and links", check: { kind: "content", path: "{{report}}", contains: ["## Sources"], matches: "https?://", minBytes: 500 } },
          {
            id: "review",
            label: "Report answers the question from its sources",
            check: {
              kind: "review",
              criteria: "The report answers the question '{{question}}' directly, every claim is backed by a cited source from the sources file, and it does not invent sources.",
              paths: ["{{report}}", "{{sources}}"],
            },
          },
        ],
      },
    ],
  },
  {
    id: "bug-fix",
    title: "Reproduce and fix a bug",
    description: "Write a regression test that fails, fix the code with the tests protected, and check the combined result.",
    parameters: [
      { name: "bug", description: "What goes wrong, and how to see it" },
      { name: "sourceDir", description: "Directory the fix goes in" },
      { name: "testFile", description: "Regression test file to add" },
      { name: "testCommand", description: "Command that runs the test suite" },
    ],
    tasks: [
      {
        id: "reproduce",
        title: "Write a regression test",
        description: "Add a test in {{testFile}} that reproduces this bug and fails today: {{bug}}",
        resources: { reads: ["{{sourceDir}}"], writes: ["{{testFile}}"] },
        tools: ["file.read", "file.list", "search", "file.write", "file.patch", "terminal.run"],
        verification: [{ id: "test-file", label: "Regression test exists", check: { kind: "artifact", path: "{{testFile}}" } }],
      },
      {
        id: "fix",
        title: "Fix the bug",
        description: "Change {{sourceDir}} so the regression test in {{testFile}} and the rest of the suite pass. Bug: {{bug}}",
        dependsOn: ["reproduce"],
        resources: { reads: ["{{testFile}}"], writes: ["{{sourceDir}}"], protectTests: true },
        tools: ["file.read", "file.list", "search", "file.write", "file.patch", "terminal.run"],
        verification: [{ id: "suite", label: "Suite passes", check: { kind: "command", command: "{{testCommand}}" } }],
      },
      {
        id: "verify",
        title: "Check the combined result",
        description: "Check-only task: runs the suite on the run's review branch.",
        dependsOn: ["fix"],
        worker: { kind: "none" },
        resources: { reads: ["."] },
        verification: [{ id: "combined", label: "Suite passes on the review branch", check: { kind: "command", command: "{{testCommand}}" } }],
      },
    ],
  },
  {
    id: "docs-update",
    title: "Update documentation from the code",
    description: "Read the code, update a document so it matches, and have a reviewer confirm it is accurate.",
    parameters: [
      { name: "codeDir", description: "Code the document describes" },
      { name: "doc", description: "Document to update, e.g. docs/api.md" },
    ],
    tasks: [
      {
        id: "update",
        title: "Update {{doc}}",
        description: "Read {{codeDir}} and update {{doc}} so every statement matches the code. Keep the document's structure.",
        resources: { reads: ["{{codeDir}}"], writes: ["{{doc}}"] },
        tools: ["file.read", "file.list", "search", "file.write", "file.patch"],
        verification: [
          { id: "doc", label: "Document exists", check: { kind: "content", path: "{{doc}}", minBytes: 1 } },
          {
            id: "accuracy",
            label: "Document matches the code",
            check: { kind: "review", criteria: "Every statement in {{doc}} is accurate for the code under {{codeDir}}; nothing important is missing.", paths: ["{{doc}}", "{{codeDir}}"] },
          },
        ],
      },
    ],
  },
];

export class PlanTemplateError extends Error {
  constructor(message: string, readonly issues: readonly PlanGraphIssue[] = []) {
    super(message);
    this.name = "PlanTemplateError";
  }
}

const PLACEHOLDER = /\{\{([A-Za-z][A-Za-z0-9_]*)\}\}/g;
const MAX_VALUE = 2000;

export function getPlanTemplate(id: string): PlanTemplate | undefined {
  return PLAN_TEMPLATES.find((template) => template.id === id);
}

function fill(value: unknown, params: Readonly<Record<string, string>>): unknown {
  if (typeof value === "string") return value.replace(PLACEHOLDER, (_match, name: string) => params[name] ?? "");
  if (Array.isArray(value)) return value.map((entry) => fill(entry, params));
  if (value && typeof value === "object") {
    return Object.fromEntries(Object.entries(value).map(([key, entry]) => [key, fill(entry, params)]));
  }
  return value;
}

/**
 * Plan tasks from a template, every one `proposed`. Missing required parameters,
 * unknown parameters and a result that fails plan validation are errors.
 */
export function instantiatePlanTemplate(
  id: string,
  params: Readonly<Record<string, unknown>> = {},
): { title: string; tasks: Array<Record<string, unknown>> } {
  const template = getPlanTemplate(id);
  if (!template) throw new PlanTemplateError(`unknown template "${id}"; available: ${PLAN_TEMPLATES.map((entry) => entry.id).join(", ")}`);
  const known = new Set(template.parameters.map((parameter) => parameter.name));
  const unknown = Object.keys(params).filter((name) => !known.has(name));
  if (unknown.length > 0) throw new PlanTemplateError(`unknown template parameters: ${unknown.join(", ")}`);
  const values: Record<string, string> = {};
  for (const parameter of template.parameters) {
    const raw = params[parameter.name];
    const value = typeof raw === "string" ? raw.trim() : raw === undefined ? parameter.default : undefined;
    if (value === undefined || value === "") {
      throw new PlanTemplateError(`template parameter "${parameter.name}" is required: ${parameter.description}`);
    }
    if (value.length > MAX_VALUE) throw new PlanTemplateError(`template parameter "${parameter.name}" is longer than ${MAX_VALUE} characters`);
    values[parameter.name] = value;
  }
  const tasks = template.tasks.map((task) => ({ ...(fill(task, values) as Record<string, unknown>), status: "proposed" }));
  const graph = validatePlanGraph(tasks);
  if (!graph.ok) throw new PlanTemplateError(`the filled template is not a valid plan: ${graph.issues.map((issue) => issue.message).join("; ")}`, graph.issues);
  return { title: template.title, tasks };
}
