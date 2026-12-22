import { describe, expect, it } from "vitest";
import {
  decodeLegacyJaitMcpToolName,
  parseJaitMcpToolReference,
  readJaitMcpToolWrapper,
} from "./jait-mcp-tool-name.js";

describe("Jait MCP tool name helpers", () => {
  it("parses qualified Jait MCP references", () => {
    expect(parseJaitMcpToolReference("mcp__jait_core__jait_terminal")).toEqual({
      server: "jait_core",
      name: "jait_terminal",
    });
    expect(parseJaitMcpToolReference("Run mcp_jait_memory_save")).toEqual({
      server: "jait",
      name: "memory_save",
    });
    expect(parseJaitMcpToolReference("mcp__external__list_issues")).toBeUndefined();
  });

  it("reads both lowercase and Antigravity PascalCase Jait MCP wrappers", () => {
    expect(readJaitMcpToolWrapper({ server: "jait_core", tool: "jait_terminal" })).toEqual({
      server: "jait_core",
      name: "jait_terminal",
    });
    expect(readJaitMcpToolWrapper({ ServerName: "jait_core", ToolName: "jait_terminal" })).toEqual({
      server: "jait_core",
      name: "jait_terminal",
    });
    expect(readJaitMcpToolWrapper({ ServerName: " jait ", ToolName: " memory_save " })).toEqual({
      server: "jait",
      name: "memory_save",
    });
    expect(readJaitMcpToolWrapper({ ServerName: "github", ToolName: "list_issues" })).toBeUndefined();
    expect(readJaitMcpToolWrapper({ ServerName: "jait_core", ToolName: "   " })).toBeUndefined();
    expect(readJaitMcpToolWrapper({ server: "jait_core", ToolName: "jait_terminal" })).toBeUndefined();
  });

  it("decodes legacy underscore names without altering dotted names", () => {
    expect(decodeLegacyJaitMcpToolName("jait_terminal")).toBe("jait.terminal");
    expect(decodeLegacyJaitMcpToolName("jait.terminal")).toBe("jait.terminal");
  });
});
