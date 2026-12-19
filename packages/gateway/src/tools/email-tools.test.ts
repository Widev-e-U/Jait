import { describe, expect, it, vi } from "vitest";
import type { EmailService } from "../services/email/index.js";
import type { WsControlPlane } from "../ws.js";
import { createEmailTools } from "./email-tools.js";
const context = { sessionId: "email-tests", actionId: "email-action", projectRoot: "/project", requestedBy: "test", userId: "owner-1" };
const account = { id: "account-1", email: "owner@example.test", provider: "gmail", accessToken: "must-not-leak" };
const message = { id: "message-1", subject: "Maintenance window", from: "admin@example.test", date: "2026-10-09T08:00:00Z", bodyText: "", bodyHtml: "<p>Review the <b>asset inventory</b>.</p>" };
const cases = [
  { name: "email_list", method: "listMessages", input: { accountId: "account-1", folder: "inbox", query: "maintenance", limit: 5 },
    args: ["owner-1", "account-1", { folder: "inbox", query: "maintenance", limit: 5 }], output: { account, messages: [message] } },
  { name: "email_read", method: "getMessage", input: { id: "message-1", accountId: "account-1" }, args: ["owner-1", "account-1", "message-1"], output: message },
  { name: "email_send", method: "sendMessage", input: { accountId: "account-1", to: "reviewer@example.test", subject: "Inventory review", body: "Hello,\n\nReview the inventory." },
    args: ["owner-1", "account-1", { to: "reviewer@example.test", subject: "Inventory review", body: "Hello,\n\nReview the inventory.", cc: undefined, bcc: undefined, replyToMessageId: undefined, html: undefined }], output: undefined },
  { name: "email_draft", method: "createDraft", input: { accountId: "account-1", subject: "Inventory review", body: "Hello,\n\nReview the inventory." },
    args: ["owner-1", "account-1", { subject: "Inventory review", body: "Hello,\n\nReview the inventory." }], output: { accountId: "account-1", folder: "drafts", messageId: "draft-message-1" } },
  { name: "email_tag", method: "tagMessage", input: { accountId: "account-1", id: "message-1", add: ["STARRED"], remove: ["UNREAD"] }, args: ["owner-1", "account-1", "message-1", ["STARRED"], ["UNREAD"]], output: undefined },
  { name: "email_delete", method: "deleteMessage", input: { accountId: "account-1", id: "message-1" }, args: ["owner-1", "account-1", "message-1"], output: undefined },
];
describe.each(cases)("$name", ({ name, method, input, args, output }) => {
  it("acts within the caller's account and returns a meaningful result", async () => {
    const service = { [method]: vi.fn().mockResolvedValue(output) };
    const ws = { sendUICommand: vi.fn() };
    const tool = createEmailTools(service as unknown as EmailService, ws as unknown as WsControlPlane).find((tool) => tool.name === name)!;
    const result = await tool.execute(input, context);
    expect(result.ok).toBe(true);
    expect(service[method]).toHaveBeenCalledWith(...args);
    expect(JSON.stringify(result)).not.toContain("must-not-leak");
    if (name === "email_read") expect(result.data).toMatchObject({ body: "Review the asset inventory ." });
    if (name === "email_draft") expect(result.data).toEqual(output);
    if (["email_send", "email_draft", "email_tag", "email_delete"].includes(name)) {
      expect(ws.sendUICommand).toHaveBeenCalledWith({ command: "email.control", data: { action: "refresh", accountId: "account-1" } }, context.sessionId);
    } else {
      expect(ws.sendUICommand).not.toHaveBeenCalled();
    }
  });
  it("reports provider failure and does not refresh the page as if successful", async () => {
    const service = { [method]: vi.fn().mockRejectedValue(new Error("Mailbox disconnected")) };
    const ws = { sendUICommand: vi.fn() };
    const tool = createEmailTools(service as unknown as EmailService, ws as unknown as WsControlPlane).find((tool) => tool.name === name)!;
    expect(await tool.execute(input, context)).toEqual({ ok: false, message: "Mailbox disconnected" });
    expect(ws.sendUICommand).not.toHaveBeenCalled();
  });
});
describe("email_view", () => {
  it("opens a draft in the caller's UI without sending a message", async () => {
    const service = { sendMessage: vi.fn() };
    const ws = { sendUICommand: vi.fn() };
    const tool = createEmailTools(service as unknown as EmailService, ws as unknown as WsControlPlane).find((tool) => tool.name === "email_view")!;
    expect((await tool.execute({ action: "compose", to: "reviewer@example.test", body: "Hello,\n\nDraft for review." }, context)).ok).toBe(true);
    expect(ws.sendUICommand).toHaveBeenCalledWith(expect.objectContaining({
      command: "email.control", data: expect.objectContaining({ action: "compose", to: "reviewer@example.test", body: "Hello,\n\nDraft for review." }),
    }), context.sessionId);
    expect(service.sendMessage).not.toHaveBeenCalled();
  });
});

describe("inline email display", () => {
  it("returns the actual message for email_view without navigating away from chat", async () => {
    const service = { resolveAccount: vi.fn().mockReturnValue(account), getMessage: vi.fn().mockResolvedValue(message) };
    const ws = { sendUICommand: vi.fn() };
    const tool = createEmailTools(service as unknown as EmailService, ws as unknown as WsControlPlane).find(tool => tool.name === "email_view")!;
    const result = await tool.execute({ action: "open", messageId: "message-1", accountId: "account-1" }, context);
    expect(result).toMatchObject({ ok: true, data: { accountId: "account-1", message } });
    expect(JSON.stringify(result)).not.toContain("must-not-leak");
    expect(service.resolveAccount).toHaveBeenCalledWith("owner-1", "account-1");
    expect(service.getMessage).toHaveBeenCalledWith("owner-1", "account-1", "message-1");
    expect(ws.sendUICommand).not.toHaveBeenCalled();
  });
  it("reports a missing or inaccessible message without a successful preview", async () => {
    const service = { resolveAccount: vi.fn().mockImplementation(() => { throw new Error("Account not found"); }) };
    const ws = { sendUICommand: vi.fn() };
    const tool = createEmailTools(service as unknown as EmailService, ws as unknown as WsControlPlane).find(tool => tool.name === "email_view")!;
    expect((await tool.execute({ action: "open" }, context)).ok).toBe(false);
    expect(await tool.execute({ action: "open", messageId: "foreign", accountId: "foreign" }, context)).toEqual({ ok: false, message: "Account not found" });
    expect(ws.sendUICommand).not.toHaveBeenCalled();
  });
  it("lists account metadata without credentials", async () => {
    const service = { listAccounts: vi.fn().mockReturnValue([account]) };
    const tool = createEmailTools(service as unknown as EmailService).find(tool => tool.name === "email_accounts")!;
    const result = await tool.execute({}, context);
    expect(result.ok).toBe(true);
    expect(service.listAccounts).toHaveBeenCalledWith("owner-1");
    expect(JSON.stringify(result)).not.toContain("must-not-leak");
  });
});


describe("email composition formatting", () => {
  it("rejects unformatted compose bodies before opening the draft UI", async () => {
    const service = { sendMessage: vi.fn() };
    const ws = { sendUICommand: vi.fn() };
    const tool = createEmailTools(service as unknown as EmailService, ws as unknown as WsControlPlane).find(tool => tool.name === "email_view")!;
    for (const body of ["Draft for review", "Hello,\\nplease review."]) {
      expect(await tool.execute({ action: "compose", to: "reviewer@example.test", body }, context)).toMatchObject({
        ok: false, message: expect.stringContaining("formatting requires at least two lines"),
      });
    }
    expect(ws.sendUICommand).not.toHaveBeenCalled();
    expect(service.sendMessage).not.toHaveBeenCalled();
    // An empty compose body stays allowed, like an empty draft.
    expect((await tool.execute({ action: "compose", to: "reviewer@example.test", body: "" }, context)).ok).toBe(true);
  });

  it.each(["email_draft", "email_send"])("rejects single-line bodies before %s contacts a mailbox", async name => {
    const service = { createDraft: vi.fn(), sendMessage: vi.fn() };
    const tool = createEmailTools(service as unknown as EmailService).find(tool => tool.name === name)!;
    for (const body of ["Hello, please review. Regards, Sam", "Hello,\\nPlease review.", "\nPlease review.\n"]) {
      expect(await tool.execute({ body }, context)).toMatchObject({
        ok: false, message: expect.stringContaining("formatting requires at least two lines"),
      });
    }
    expect(service.createDraft).not.toHaveBeenCalled();
    expect(service.sendMessage).not.toHaveBeenCalled();
  });

  it("requires rendered breaks in HTML and passes formatted bodies through unchanged", async () => {
    const service = { createDraft: vi.fn().mockResolvedValue({ accountId: account.id }) };
    const tool = createEmailTools(service as unknown as EmailService).find(tool => tool.name === "email_draft")!;
    for (const body of ["<p>Hello,\nplease review.</p>", "Hello <!-- <br> --> please review.", "<p>Hello</p><p>&nbsp;</p>"]) {
      expect(await tool.execute({ body, html: true }, context)).toMatchObject({ ok: false });
    }
    expect(service.createDraft).not.toHaveBeenCalled();
    for (const body of ["<p>Hello,</p><p>Please review.</p>", "Hello,<br>Please review.", ""]) {
      expect(await tool.execute({ body, html: true }, context)).toMatchObject({ ok: true });
      expect(service.createDraft).toHaveBeenLastCalledWith("owner-1", undefined, { body, html: true });
    }
  });

  it("does not count quoted history or a signature as new text", async () => {
    const service = { createDraft: vi.fn(), sendMessage: vi.fn() };
    const tool = createEmailTools(service as unknown as EmailService).find(tool => tool.name === "email_draft")!;
    for (const body of [
      "One new line.\nOn Tue, Sam wrote:\n> quoted\n> more quoted",
      "> only quoted\n> history here",
      "One new line.\n-- \nSignature\nSecond signature line",
      "One new line.\n-----Original Message-----\nFrom: Sam\nMore history",
    ]) {
      expect(await tool.execute({ body }, context)).toMatchObject({
        ok: false, message: expect.stringContaining("at least two lines of content in the new text"),
      });
    }
    expect(await tool.execute({ body: "<p>One line</p><blockquote><p>quoted</p><p>more</p></blockquote>", html: true }, context)).toMatchObject({
      ok: false, message: expect.stringContaining("at least two lines of content in the new text"),
    });
    expect(service.createDraft).not.toHaveBeenCalled();
    service.createDraft.mockResolvedValue({ accountId: account.id });
    expect(await tool.execute({ body: "Hello,\n\nThanks!\nOn Tue, Sam wrote:\n> quoted" }, context)).toMatchObject({ ok: true });
  });

  it("requires paragraph separation in longer bodies", async () => {
    const service = { createDraft: vi.fn().mockResolvedValue({ accountId: account.id }) };
    const tool = createEmailTools(service as unknown as EmailService).find(tool => tool.name === "email_draft")!;
    for (const body of ["a\nb\nc\nd", "a\r\nb\r\nc\r\nd"]) {
      expect(await tool.execute({ body }, context)).toMatchObject({
        ok: false, message: expect.stringContaining("blank line between paragraphs"),
      });
    }
    expect(service.createDraft).not.toHaveBeenCalled();
    for (const body of ["a\nb\nc\n\nd", "a\n\nb\nc\nd"]) {
      expect(await tool.execute({ body }, context)).toMatchObject({ ok: true });
    }
  });
});
