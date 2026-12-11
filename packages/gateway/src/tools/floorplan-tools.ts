import { nanoid } from "nanoid";
import type { WsControlPlane } from "../ws.js";
import type { ToolDefinition } from "./contracts.js";
import type { FloorplanService } from "../services/floorplan.js";

const OPEN_INSTRUCTION =
  "The map is shown in the project's Floor plan tab. Tell the user it is ready there.";

interface ProjectInput {
  projectRoot?: string;
}

interface QueryInput extends ProjectInput {
  command?: "overview" | "find" | "show" | "path";
  args?: string[];
}

/**
 * Tools the agent uses to keep a project's floor plan current. The heavy
 * lifting (file inventory, layout, rendering) stays in the floorplan skill's
 * scripts; these wrap them so a chat turn can run the pipeline and read the
 * result without shelling out by hand.
 */
export function createFloorplanTools(
  floorplan: FloorplanService,
  ws?: WsControlPlane,
): Array<ToolDefinition<any>> {
  const resolveRoot = (input: ProjectInput, context: { projectRoot?: string }) =>
    (input.projectRoot ?? context.projectRoot ?? "").trim();

  const scan: ToolDefinition<ProjectInput> = {
    name: "floorplan.scan",
    description:
      "Inventory a project's files, imports, routes and external calls for its floor plan. " +
      "Run this first; it writes floorplan/.cache/scan.json and prints a worksheet listing " +
      "subsystems, entrypoints and hotspots. Then read the scan to decide what the map should contain.",
    tier: "standard",
    category: "filesystem",
    source: "builtin",
    parameters: {
      type: "object",
      properties: {
        projectRoot: { type: "string", description: "Project root to scan. Defaults to the current project." },
      },
    },
    async execute(input, context) {
      const projectRoot = resolveRoot(input, context);
      if (!projectRoot) return { ok: false, message: "A project is required to scan a floor plan" };

      const result = await floorplan.scan(projectRoot);
      const status = await floorplan.status(projectRoot);
      return {
        ok: result.ok,
        message: result.ok
          ? `Scanned ${status.counts.files} files in ${Math.round(result.durationMs / 1000)}s.`
          : `Scan failed: ${result.output.slice(-1500)}`,
        projectRoot,
        status,
        output: result.output.slice(-6000),
      };
    },
  };

  const build: ToolDefinition<ProjectInput> = {
    name: "floorplan.build",
    description:
      "Build the interactive floor plan page from floorplan/architecture.json and the cached scan. " +
      "Run floorplan.scan first, write architecture.json (see the floorplan skill's references/schema.md), " +
      "then call this. The map appears in the project's Floor plan tab.",
    tier: "standard",
    category: "filesystem",
    source: "builtin",
    parameters: {
      type: "object",
      properties: {
        projectRoot: { type: "string", description: "Project root to build. Defaults to the current project." },
      },
    },
    async execute(input, context) {
      const projectRoot = resolveRoot(input, context);
      if (!projectRoot) return { ok: false, message: "A project is required to build a floor plan" };

      const result = await floorplan.build(projectRoot);
      const status = await floorplan.status(projectRoot);

      if (result.ok && ws && context.sessionId) {
        ws.sendUICommand(
          {
            command: "floorplan.update",
            data: { projectRoot, requestId: nanoid(), phase: "ready", builtAt: status.builtAt },
          },
          context.sessionId,
        );
      }

      return {
        ok: result.ok,
        message: result.ok
          ? `Built the floor plan: ${status.counts.subsystems} subsystems, ${status.counts.modules} modules. ${OPEN_INSTRUCTION}`
          : `Build failed: ${result.output.slice(-1500)}`,
        projectRoot,
        status,
        output: result.output.slice(-6000),
      };
    },
  };

  const statusTool: ToolDefinition<ProjectInput> = {
    name: "floorplan.status",
    description:
      "Report whether a project has a floor plan, when it was built, and how many files, modules and subsystems it covers.",
    tier: "standard",
    category: "filesystem",
    source: "builtin",
    parameters: {
      type: "object",
      properties: {
        projectRoot: { type: "string", description: "Project root to inspect. Defaults to the current project." },
      },
    },
    async execute(input, context) {
      const projectRoot = resolveRoot(input, context);
      if (!projectRoot) return { ok: false, message: "A project is required" };
      const status = await floorplan.status(projectRoot);
      const summary = !status.hasScan
        ? "No scan yet."
        : status.needsArchitecture
          ? "Scanned, but architecture.json is still missing."
          : status.hasMap
            ? `Map built ${status.builtAt ?? "unknown"}.`
            : "Scanned and planned, but not built yet.";
      return { ok: true, message: summary, projectRoot, status };
    },
  };

  const query: ToolDefinition<QueryInput> = {
    name: "floorplan.query",
    description:
      "Query a project's built floor plan without a model call. Commands: " +
      "`overview` (whole map), `find <text>` (search map ids), `show <id>` (one node), " +
      "`path <from> <to>` (dependency path). Use this to answer questions about structure precisely.",
    tier: "standard",
    category: "filesystem",
    source: "builtin",
    parameters: {
      type: "object",
      properties: {
        command: {
          type: "string",
          enum: ["overview", "find", "show", "path"],
          description: "Which query to run.",
        },
        args: {
          type: "array",
          items: { type: "string" },
          description: "Arguments for the command, e.g. [\"gateway\"] for find.",
        },
        projectRoot: { type: "string", description: "Project root. Defaults to the current project." },
      },
      required: ["command"],
    },
    async execute(input, context) {
      const projectRoot = resolveRoot(input, context);
      if (!projectRoot) return { ok: false, message: "A project is required" };
      const output = await floorplan.query(projectRoot, input.command ?? "overview", input.args ?? []);
      if (!output) {
        return { ok: false, message: "This project has no built map yet. Run floorplan.scan and floorplan.build." };
      }
      return { ok: true, message: output.slice(0, 8000), projectRoot };
    },
  };

  return [scan, build, statusTool, query];
}
