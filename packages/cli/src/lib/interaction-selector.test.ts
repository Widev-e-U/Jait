import { stripVTControlCharacters } from "node:util";
import { describe, expect, test, vi } from "vitest";
import { ApprovalPromptComponent, QuestionPromptComponent } from "./interaction-selector.js";

describe("inline terminal approval and question prompts", () => {
  test("renders tool approval details and submits human decision via hotkey or enter", async () => {
    const onDecide = vi.fn().mockResolvedValue(undefined);
    const prompt = new ApprovalPromptComponent({
      request: {
        id: "req-1",
        toolName: "jait.terminal",
        summary: "Run cargo test",
        risk: "medium",
        canApproveForever: true,
        individualApproval: false,
        previewText: "command: cargo test",
      },
      clean: (v) => v,
      requestRender: vi.fn(),
      onDecide,
    });

    const rendered = prompt.render(76).map(stripVTControlCharacters).join("\n");
    expect(rendered).toContain("APPROVAL REQUIRED");
    expect(rendered).toContain("jait.terminal");
    expect(rendered).toContain("Approve once");
    expect(rendered).toContain("Approve always");
    expect(rendered).toContain("Reject");

    prompt.handleInput("a");
    expect(onDecide).toHaveBeenCalledWith("approve");
  });

  test("hides approve-forever when individual approval is required and rejects on Esc", () => {
    const onDecide = vi.fn().mockResolvedValue(undefined);
    const prompt = new ApprovalPromptComponent({
      request: {
        id: "req-2",
        toolName: "email.send",
        summary: "Send draft",
        risk: "high",
        canApproveForever: true,
        individualApproval: true,
      },
      clean: (v) => v,
      requestRender: vi.fn(),
      onDecide,
    });
    const rendered = prompt.render(76).map(stripVTControlCharacters).join("\n");
    expect(rendered).not.toContain("Approve always");
    prompt.handleInput("\x1b");
    expect(onDecide).toHaveBeenCalledWith("reject");
  });

  test("supports multi-question selection and freeform answers", () => {
    const onSubmit = vi.fn().mockResolvedValue(undefined);
    const onCancel = vi.fn().mockResolvedValue(undefined);
    const prompt = new QuestionPromptComponent({
      request: {
        id: "q-1",
        title: "Deploy target",
        questions: [
          {
            id: "env",
            header: "Environment",
            question: "Which environment?",
            options: [
              { label: "Staging", recommended: true },
              { label: "Production" },
            ],
            allowFreeformInput: true,
          },
          {
            id: "note",
            header: "Release note",
            question: "Any note?",
            allowFreeformInput: true,
          },
        ],
      },
      clean: (v) => v,
      requestRender: vi.fn(),
      onSubmit,
      onCancel,
    });

    const step1 = prompt.render(72).map(stripVTControlCharacters).join("\n");
    expect(step1).toContain("Deploy target");
    expect(step1).toContain("Staging");
    // Select first option and advance to freeform question
    prompt.handleInput("\r");
    prompt.handleInput("s");
    prompt.handleInput("h");
    prompt.handleInput("i");
    prompt.handleInput("p");
    prompt.handleInput("\r");
    expect(onSubmit).toHaveBeenCalledWith({
      env: { selected: ["Staging"], skipped: false },
      note: { selected: [], freeText: "ship", skipped: false },
    });
    expect(onCancel).not.toHaveBeenCalled();
  });
});
