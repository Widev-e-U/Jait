import { describe, expect, it } from "vitest";
import { summarizeHistoryToolCall } from "./history-tool-summary.js";

const largeText = "synthetic output ".repeat(1_000);

describe("history tool previews", () => {
  it("defer bulk arguments and results for a generic completed call", () => {
    const link = { href: "/threads", label: "View threads" };
    const call = {
      callId: "tool-1",
      parentCallId: "agent-1",
      tool: "mcp.example.export",
      args: { title: "Export", arguments: { path: "input.txt", content: largeText } },
      status: "success",
      data: { output: largeText, destinationLinks: [link], paths: ["report.md"] },
      streamingOutput: largeText,
      streamingArgs: largeText,
    };
    const preview = summarizeHistoryToolCall(call);
    expect(preview).toMatchObject({
      callId: call.callId,
      parentCallId: call.parentCallId,
      tool: call.tool,
      args: { title: "Export", arguments: { path: "input.txt" } },
      status: "success",
      data: { destinationLinks: [link], paths: ["report.md"] },
      detailsDeferred: true,
    });
    expect(JSON.stringify(preview).length).toBeLessThan(8_000);
  });

  it("protects inline image and agent bodies, and active approvals", () => {
    const base = { callId: "tool-1", data: { output: largeText } };
    const fullCalls = [
      { ...base, tool: "mcp__plugin__diagram_render" },
      { ...base, tool: "mcp__jait__browser_snapshot" },
      { ...base, tool: "read_file", args: { arguments: { filePath: "capture.webp" } } },
      { ...base, tool: "spawn_agent", args: { prompt: largeText } },
      { ...base, tool: "execute", status: "pending", approvalRequestId: "approval-1" },
    ];
    for (const call of fullCalls) expect(summarizeHistoryToolCall(call)).toBe(call);
  });

  it("preserves edit arguments used by diff and file actions", () => {
    const call = {
      callId: "edit-1",
      tool: "mcp__jait__file_patch",
      args: { path: "src/app.ts", old_string: largeText, new_string: "replacement" },
      data: { output: largeText },
    };
    expect(summarizeHistoryToolCall(call)).toMatchObject({ args: call.args, detailsDeferred: true });
  });

  it("preserves nested Arguments previews and inline/edit exemptions for persisted Antigravity MCP envelopes", () => {
    const terminalCall = {
      callId: "ag-term-1",
      tool: "execute",
      args: {
        ServerName: "jait_core",
        ToolName: "jait_terminal",
        title: "MCP Tool jait_terminal",
        kind: "execute",
        Arguments: {
          command: `echo start && ${largeText}`,
          terminalId: "term-123",
        },
      },
      status: "success",
      data: { output: largeText },
    };
    const preview = summarizeHistoryToolCall(terminalCall) as { args?: { Arguments?: Record<string, unknown> } };
    expect(preview.args?.Arguments?.terminalId).toBe("term-123");
    expect(typeof preview.args?.Arguments?.command).toBe("string");
    expect(String(preview.args?.Arguments?.command ?? "").startsWith("echo start && ")).toBe(true);

    const todoCall = {
      callId: "ag-todo-1",
      tool: "execute",
      args: {
        ServerName: "jait_core",
        ToolName: "todo",
        title: "MCP Tool todo",
        kind: "execute",
        Arguments: { todoList: [{ id: 1, title: largeText, status: "in-progress" }] },
      },
      status: "success",
      data: { output: largeText },
    };
    expect(summarizeHistoryToolCall(todoCall)).toBe(todoCall);

    const imageReadCall = {
      callId: "ag-img-1",
      tool: "execute",
      args: {
        ServerName: "jait",
        ToolName: "file_read",
        title: "MCP Tool file_read",
        kind: "execute",
        Arguments: { path: ".jait/shots/capture.png" },
      },
      status: "success",
      data: { output: largeText },
    };
    expect(summarizeHistoryToolCall(imageReadCall)).toBe(imageReadCall);
  });
});
