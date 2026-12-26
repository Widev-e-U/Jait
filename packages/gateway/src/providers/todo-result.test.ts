import { describe, expect, it } from "vitest";
import { extractTodoResultItems } from "./todo-result.js";

describe("extractTodoResultItems", () => {
  it("extracts todo items from canonical todo results", () => {
    expect(extractTodoResultItems("todo", {
      items: [
        { id: 1, title: "Trace bug", status: "in-progress" },
        { id: 2, title: "Patch bug", status: "not-started" },
      ],
    })).toEqual([
      { id: 1, title: "Trace bug", status: "in-progress" },
      { id: 2, title: "Patch bug", status: "not-started" },
    ]);
  });

  it("extracts todo items from codex-style non-todo tool names when data includes items", () => {
    expect(extractTodoResultItems("mcp-tool", {
      items: [
        { id: 1, title: "Trace bug", status: "in-progress" },
      ],
    })).toEqual([
      { id: 1, title: "Trace bug", status: "in-progress" },
    ]);
  });

  it("normalizes claude TodoWrite args", () => {
    expect(extractTodoResultItems("todo", null, {
      todos: [
        { id: 1, content: "Trace bug", status: "in_progress" },
        { id: 2, content: "Patch bug", status: "completed" },
      ],
    })).toEqual([
      { id: 1, title: "Trace bug", status: "in-progress" },
      { id: 2, title: "Patch bug", status: "completed" },
    ]);
  });

  it("normalizes renamed todo tools used by external providers", () => {
    expect(extractTodoResultItems("TodoWrite", null, {
      todos: [
        { id: 1, content: "Trace bug", status: "in_progress" },
      ],
    })).toEqual([
      { id: 1, title: "Trace bug", status: "in-progress" },
    ]);

    expect(extractTodoResultItems("mcp__jait__todo", null, {
      todoList: [
        { id: 1, title: "Patch bug", status: "completed" },
      ],
    })).toEqual([
      { id: 1, title: "Patch bug", status: "completed" },
    ]);

    expect(extractTodoResultItems("mcp__jait_core__todo", null, {
      todoList: [
        { id: 1, title: "Verify bug", status: "in-progress" },
      ],
    })).toEqual([
      { id: 1, title: "Verify bug", status: "in-progress" },
    ]);

    expect(extractTodoResultItems("Run update_steps", null, {
      steps: [
        { title: "Inspect files", status: "done" },
        { title: "Apply fix", status: "in_progress" },
        { title: "Run tests", status: "pending" },
      ],
    })).toEqual([
      { id: 0, title: "Inspect files", status: "completed" },
      { id: 1, title: "Apply fix", status: "in-progress" },
      { id: 2, title: "Run tests", status: "not-started" },
    ]);

    expect(extractTodoResultItems("write_todos", null, {
      todos: [
        { text: "Check Muse todo card", status: "in_progress" },
        { text: "Done item", status: "completed" },
      ],
    })).toEqual([
      { id: 0, title: "Check Muse todo card", status: "in-progress" },
      { id: 1, title: "Done item", status: "completed" },
    ]);
  });
});
