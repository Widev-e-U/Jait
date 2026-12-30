import { mkdir, mkdtemp, readFile, rm, symlink, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { FileSystemSurface } from "../../surfaces/filesystem.js";
import { SurfaceRegistry } from "../../surfaces/registry.js";
import { createEmailTools } from "../../tools/email-tools.js";
import { createJaitCatalogTool } from "../../tools/catalog-tools.js";
import { ToolRegistry } from "../../tools/registry.js";
import { GmailClient } from "./gmail.js";
import { ImapMailboxClient } from "./imap.js";
import { userSecrets } from "../../db/schema.js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { migrateDatabase, openDatabase, type JaitDB } from "../../db/connection.js";
import type { SqliteDatabase } from "../../db/sqlite-shim.js";
import { UserSecretService } from "../user-secrets.js";
import { EmailService } from "./service.js";

let sqlite: SqliteDatabase;
let db: JaitDB;
let secrets: UserSecretService;
let service: EmailService;

beforeEach(async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  secrets = new UserSecretService(db, "test-secret");
  service = new EmailService(db, secrets);
  delete process.env["GMAIL_OAUTH_CLIENT_ID"];
  delete process.env["GMAIL_OAUTH_CLIENT_SECRET"];
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  sqlite.close();
});

describe("EmailService", () => {
  it("caches inbox summaries per owner and invalidates them after changes", async () => {
    const account = (service as unknown as { upsertAccount: (u: string, p: string, e: string) => { id: string } }).upsertAccount("u1", "gmail", "me@gmail.com");
    (service as unknown as { storeTokens: (id: string, u: string, t: unknown) => void }).storeTokens(account.id, "u1", { accessToken: "a", refreshToken: "r", expiresAt: Date.now() + 1e6 });
    const messages = [{ id: "one" }] as Awaited<ReturnType<GmailClient["listMessages"]>>;
    vi.spyOn(GmailClient.prototype, "listMessages").mockResolvedValue(messages);
    vi.spyOn(GmailClient.prototype, "deleteMessage").mockResolvedValue();
    expect(service.cachedInbox("u1", account.id)).toBeNull();
    await service.listMessages("u1", account.id, { folder: "inbox", limit: 30 });
    expect(service.cachedInbox("u1", account.id)).toEqual(messages);
    expect(() => service.cachedInbox("u2", account.id)).toThrow();
    await service.deleteMessage("u1", account.id, "one");
    expect(service.cachedInbox("u1", account.id)).toBeNull();
  });

  it("reports providers as unconfigured until credentials are saved", () => {
    expect(service.configuredProviders("u1")).toEqual({ gmail: false, outlook: false });
    service.saveAppCredentials("u1", "gmail", { clientId: "cid", clientSecret: "secret" });
    expect(service.configuredProviders("u1")).toEqual({ gmail: true, outlook: false });
  });

  it("resolves env credentials as a fallback", () => {
    process.env["GMAIL_OAUTH_CLIENT_ID"] = "env-id";
    process.env["GMAIL_OAUTH_CLIENT_SECRET"] = "env-secret";
    expect(service.resolveCredentials("gmail", "u1")).toEqual({ clientId: "env-id", clientSecret: "env-secret" });
  });

  it("startConnect throws a helpful error when unconfigured", () => {
    expect(() => service.startConnect({ userId: "u1", provider: "gmail", redirectUri: "http://x/cb" }))
      .toThrow(/not configured/i);
  });

  it("builds an authorize URL with PKCE + state when configured", () => {
    service.saveAppCredentials("u1", "gmail", { clientId: "cid", clientSecret: "secret" });
    const { authUrl } = service.startConnect({ userId: "u1", provider: "gmail", redirectUri: "http://x/cb" });
    const url = new URL(authUrl);
    expect(url.origin + url.pathname).toBe("https://accounts.google.com/o/oauth2/v2/auth");
    expect(url.searchParams.get("client_id")).toBe("cid");
    expect(url.searchParams.get("code_challenge_method")).toBe("S256");
    expect(url.searchParams.get("redirect_uri")).toBe("http://x/cb");
    expect(url.searchParams.get("state")).toBeTruthy();
  });

  it("rejects an unknown OAuth state on callback", async () => {
    await expect(service.completeConnect({ code: "c", state: "nope" })).rejects.toThrow(/invalid or expired/i);
  });

  it("disconnecting an account removes it and its stored tokens", () => {
    // Seed an account row + token secret the way completeConnect would.
    const account = (service as unknown as {
      upsertAccount: (u: string, p: string, e: string) => { id: string };
    }).upsertAccount("u1", "gmail", "me@gmail.com");
    (service as unknown as {
      storeTokens: (id: string, u: string, t: unknown) => void;
    }).storeTokens(account.id, "u1", { accessToken: "a", refreshToken: "r", expiresAt: Date.now() + 1e6 });

    expect(service.listAccounts("u1")).toHaveLength(1);
    expect(secrets.list("u1", "email-account")).toHaveLength(1);

    expect(service.disconnect("u1", account.id)).toBe(true);
    expect(service.listAccounts("u1")).toHaveLength(0);
    expect(secrets.list("u1", "email-account")).toHaveLength(0);
  });

  it("scopes accounts to the owning user", () => {
    (service as unknown as { upsertAccount: (u: string, p: string, e: string) => unknown }).upsertAccount("u1", "gmail", "a@gmail.com");
    (service as unknown as { upsertAccount: (u: string, p: string, e: string) => unknown }).upsertAccount("u2", "gmail", "b@gmail.com");
    expect(service.listAccounts("u1").map((a) => a.email)).toEqual(["a@gmail.com"]);
    expect(service.listAccounts("u2").map((a) => a.email)).toEqual(["b@gmail.com"]);
  });
});

function seedMailbox(owner: string, address: string, provider = "gmail") {
  const internal = service as unknown as {
    upsertAccount(owner: string, provider: string, email: string): { id: string };
    storeTokens(id: string, owner: string, tokens: unknown): void;
  };
  const account = internal.upsertAccount(owner, provider, address);
  internal.storeTokens(account.id, owner, { accessToken: "test-access-token", refreshToken: "refresh-token", expiresAt: Date.now() + 1e6 });
  return account;
}
describe("multiple mailboxes and signatures", () => {
  it("keeps accounts distinct and requires an explicit id when there is more than one", () => {
    const personal = seedMailbox("u1", "personal@gmail.com");
    const work = seedMailbox("u1", "work@gmail.com");
    expect(service.listAccounts("u1")).toHaveLength(2);
    expect(service.resolveAccount("u1", personal.id).email).toBe("personal@gmail.com");
    expect(service.resolveAccount("u1", work.id).email).toBe("work@gmail.com");
    expect(() => service.resolveAccount("u1")).toThrow(/Specify accountId/);
    expect(() => service.resolveAccount("u2", personal.id)).toThrow(/not found/);
  });
  it("appends each account's signature once to new messages and replies", async () => {
    const first = seedMailbox("u1", "first@gmail.com");
    const second = seedMailbox("u1", "second@gmail.com");
    service.updateAccount("u1", first.id, { signature: "Alice\nPersonal" });
    service.updateAccount("u1", second.id, { signature: "Alice\nWork" });
    const send = vi.spyOn(GmailClient.prototype, "sendMessage").mockResolvedValue({ id: "sent" });
    await service.sendMessage("u1", first.id, { to: "to@example.com", subject: "Hi", body: "Hello" });
    expect(send.mock.calls[0][1].body).toBe("Hello\n\n-- \nAlice\nPersonal");
    await service.sendMessage("u1", second.id, { to: "to@example.com", subject: "Re: Hi", body: "Reply", replyToMessageId: "original" });
    expect(send.mock.calls[1][1]).toMatchObject({ replyToMessageId: "original", body: "Reply\n\n-- \nAlice\nWork" });
  });
  it("escapes signatures for HTML and supports both per-send and per-account opt out", async () => {
    const account = seedMailbox("u1", "me@gmail.com");
    service.updateAccount("u1", account.id, { signature: '<img src=x onerror="bad()"> & team' });
    const send = vi.spyOn(GmailClient.prototype, "sendMessage").mockResolvedValue({ id: "sent" });
    await service.sendMessage("u1", account.id, { to: "to@example.com", subject: "Hi", body: "<p>Hi</p>", html: true });
    expect(send.mock.calls[0][1].body).toContain("&lt;img src=x onerror=&quot;bad()&quot;&gt; &amp; team");
    await service.sendMessage("u1", account.id, { to: "to@example.com", subject: "Hi", body: "Hello", includeSignature: false });
    expect(send.mock.calls[1][1].body).toBe("Hello");
    service.updateAccount("u1", account.id, { signatureEnabled: false });
    await service.sendMessage("u1", account.id, { to: "to@example.com", subject: "Hi", body: "Hello" });
    expect(send.mock.calls[2][1].body).toBe("Hello");
  });
  it("scopes signature changes and deletes settings on disconnect", () => {
    const account = seedMailbox("u1", "me@gmail.com");
    expect(() => service.updateAccount("u2", account.id, { signature: "Intruder" })).toThrow(/not found/);
    service.updateAccount("u1", account.id, { signature: "Private signature" });
    expect(service.getAccount("u1", account.id)?.signature).toBe("Private signature");
    expect(JSON.stringify(db.select().from(userSecrets).all())).not.toContain("Private signature");
    service.disconnect("u1", account.id);
    expect(secrets.list("u1", "email-account-settings")).toHaveLength(0);
  });
  it("verifies IMAP/SMTP before storing encrypted credentials and never exposes them in account metadata", async () => {
    const verify = vi.spyOn(ImapMailboxClient.prototype, "verify").mockResolvedValue();
    const config = { email: "me@example.com", imap: { host: "imap.example.com", port: 993, secure: true, user: "me", password: "private-mail-password" }, smtp: { host: "smtp.example.com", port: 465, secure: true, user: "me", password: "private-smtp-password" } };
    const account = await service.connectMailbox("u1", config);
    expect(verify).toHaveBeenCalledOnce();
    expect(account.provider).toBe("imap");
    expect(JSON.stringify(service.listAccounts("u1"))).not.toContain("private-mail-password");
    expect(JSON.stringify(db.select().from(userSecrets).all())).not.toContain("private-mail-password");
    const stored = secrets.getValue("u1", "email-account", account.id);
    verify.mockRejectedValue(new Error("authentication failed"));
    await expect(service.connectMailbox("u1", { ...config, imap: { ...config.imap, password: "wrong" } })).rejects.toThrow(/Connection failed/);
    expect(secrets.getValue("u1", "email-account", account.id)).toBe(stored);
  });
});

it("rejects header injection and malformed send flags before provider access", async () => {
  const account = seedMailbox("u1", "me@gmail.com");
  const send = vi.spyOn(GmailClient.prototype, "sendMessage").mockResolvedValue({ id: "sent" });
  await expect(service.sendMessage("u1", account.id, { to: "person@example.com", subject: "Hello\r\nBcc: victim@example.com", body: "Text" })).rejects.toThrow();
  await expect(service.sendMessage("u1", account.id, { to: "person@example.com", subject: "Hello", body: "Text", html: "true" as unknown as boolean })).rejects.toThrow();
  expect(send).not.toHaveBeenCalled();
});

it("rejects expired OAuth state before exchanging tokens and consumes it", async () => {
  vi.useFakeTimers({ toFake: ["Date"] });
  const started = new Date("2026-10-20T12:00:00.000Z");
  const fetchMock = vi.fn(async () => Response.json({ error: "synthetic_expired_fixture" }, { status: 400 }));
  vi.stubGlobal("fetch", fetchMock);
  try {
    vi.setSystemTime(started);
    service.saveAppCredentials("u1", "gmail", { clientId: "synthetic-client", clientSecret: "synthetic-secret" });
    const { authUrl } = service.startConnect({ userId: "u1", provider: "gmail", redirectUri: "http://fixture.invalid/callback" });
    const state = new URL(authUrl).searchParams.get("state")!;
    vi.setSystemTime(new Date(started.getTime() + 10 * 60_000 + 1));
    await expect(service.completeConnect({ code: "synthetic-code", state })).rejects.toThrow(/invalid or expired/i);
    vi.setSystemTime(started);
    await expect(service.completeConnect({ code: "synthetic-code", state })).rejects.toThrow(/invalid or expired/i);
    expect(fetchMock).not.toHaveBeenCalled();
  } finally {
    vi.unstubAllGlobals();
    vi.useRealTimers();
  }
});

it("preserves the OAuth expiry boundary and rejects a repeated callback", async () => {
  vi.useFakeTimers({ toFake: ["Date"] });
  const started = new Date("2026-10-20T12:00:00.000Z");
  const fetchMock = vi.fn(async () => Response.json({ error: "synthetic_boundary_fixture" }, { status: 400 }));
  vi.stubGlobal("fetch", fetchMock);
  try {
    vi.setSystemTime(started);
    service.saveAppCredentials("u1", "gmail", { clientId: "synthetic-client", clientSecret: "synthetic-secret" });
    const { authUrl } = service.startConnect({ userId: "u1", provider: "gmail", redirectUri: "http://fixture.invalid/callback" });
    const state = new URL(authUrl).searchParams.get("state")!;
    vi.setSystemTime(new Date(started.getTime() + 10 * 60_000));
    await expect(service.completeConnect({ code: "synthetic-code", state })).rejects.toThrow("OAuth token request failed: synthetic_boundary_fixture");
    await expect(service.completeConnect({ code: "synthetic-code", state })).rejects.toThrow(/invalid or expired/i);
    expect(fetchMock).toHaveBeenCalledTimes(1);
  } finally {
    vi.unstubAllGlobals();
    vi.useRealTimers();
  }
});


describe("mailbox draft tool", () => {
  const context = { sessionId: "draft-tests", actionId: "draft-action", projectRoot: "/project", requestedBy: "mcp-client", userId: "u1" };

  it("advertises the draft tool and saves an unsent Outlook message that can be listed in Drafts", async () => {
    const account = seedMailbox("u1", "owner@example.test", "outlook");
    service.updateAccount("u1", account.id, { signature: "Jakob\nStandortentwicklung" });
    const registry = new ToolRegistry();
    for (const tool of createEmailTools(service)) registry.register(tool);
    expect(registry.listForMcp().map(tool => tool.name)).toContain("email_draft");
    const catalog = await createJaitCatalogTool(registry).execute({ pageId: "email" }, context);
    expect(catalog.data).toMatchObject({ pages: [{ tools: expect.arrayContaining([expect.objectContaining({ name: "email_draft", risk: "medium" })]) }] });

    const drafts: { id: string; subject: string; isDraft: boolean }[] = [];
    const graph = vi.fn(async (url: string, init?: RequestInit) => {
      if (url === "https://graph.microsoft.com/v1.0/me/messages" && init?.method === "POST") {
        expect(init.headers).toMatchObject({ Authorization: "Bearer test-access-token" });
        const message = JSON.parse(String(init.body));
        expect(message).toEqual({ subject: "Ladepartnerschaft in Neufeld", body: {
          contentType: "Text", content: "Guten Tag,\n\nGerne würden wir den Standort gemeinsam prüfen.\n\n-- \nJakob\nStandortentwicklung",
        }, toRecipients: [], ccRecipients: [], bccRecipients: [] });
        const draft = { id: "outlook-draft-1", subject: message.subject, isDraft: true };
        drafts.push(draft);
        return Response.json(draft, { status: 201 });
      }
      if (url.startsWith("https://graph.microsoft.com/v1.0/me/mailFolders/drafts/messages?")) {
        return Response.json({ value: drafts });
      }
      throw new Error(`Unexpected Graph request: ${url}`);
    });
    vi.stubGlobal("fetch", graph);

    const saved = await registry.execute("email_draft", {
      accountId: account.id, subject: "Ladepartnerschaft in Neufeld", body: "Guten Tag,\n\nGerne würden wir den Standort gemeinsam prüfen.",
    }, context);
    expect(saved).toMatchObject({ ok: true, data: { accountId: account.id, folder: "drafts", messageId: "outlook-draft-1" } });
    expect(await registry.execute("email_list", { accountId: account.id, folder: "drafts" }, context)).toMatchObject({
      ok: true, data: { messages: [{ id: "outlook-draft-1", subject: "Ladepartnerschaft in Neufeld" }] },
    });
    expect(graph).toHaveBeenCalledTimes(2);
  });

  it("rejects injected draft headers and other users' accounts before contacting Outlook", async () => {
    const account = seedMailbox("u2", "owner@example.test", "outlook");
    const fetch = vi.fn();
    vi.stubGlobal("fetch", fetch);
    const draft = createEmailTools(service).find(tool => tool.name === "email_draft")!;
    expect(await draft.execute({ subject: "Ladepartnerschaft\r\nBcc: extra@example.test", body: "Guten Tag,\n\nZum Standortangebot." }, context)).toMatchObject({
      ok: false, message: expect.stringContaining("Mail headers cannot contain line breaks"),
    });
    expect(await draft.execute({ accountId: account.id, body: "Guten Tag,\n\nZum Standortangebot." }, context)).toMatchObject({
      ok: false, message: expect.stringContaining("not found"),
    });
    expect(fetch).not.toHaveBeenCalled();
  });
});

describe("Outlook mailbox management through registered tools", () => {
  const context = { sessionId: "outlook-tests", actionId: "mail-action", projectRoot: "/project", requestedBy: "mcp-client", userId: "u1" };
  const base = "https://graph.microsoft.com/v1.0";
  let registry: ToolRegistry;
  let accountId: string;

  beforeEach(() => {
    accountId = seedMailbox("u1", "owner@outlook.com", "outlook").id;
    registry = new ToolRegistry();
    for (const tool of createEmailTools(service)) registry.register(tool);
  });

  function run(name: string, args: Record<string, unknown> = {}) {
    return registry.execute(name, { accountId, ...args }, context);
  }

  function mockGraph(responses: Array<[method: string, path: string, body: unknown, response: Response]>) {
    const graph = vi.fn(async (url: string, init?: RequestInit) => {
      const expected = responses.shift();
      if (!expected) throw new Error(`Unexpected Graph request: ${url}`);
      const [method, path, body, response] = expected;
      expect(url).toBe(base + path);
      expect(init?.method ?? "GET").toBe(method);
      expect(init?.redirect).toBe("error");
      expect(init?.headers).toMatchObject({ Authorization: "Bearer test-access-token" });
      expect(init?.body === undefined ? undefined : JSON.parse(String(init.body))).toEqual(body);
      return response;
    });
    vi.stubGlobal("fetch", graph);
    return graph;
  }

  it("keeps a reply-all draft in its thread, patches only supplied fields and sends by ID", async () => {
    const graph = mockGraph([
      ["POST", "/me/messages/source%2Fid/createReplyAll", { comment: "Hello,\n\nThank you." },
        Response.json({ id: "draft", isDraft: true, conversationId: "thread" }, { status: 201 })],
      ["GET", "/me/messages/draft?$select=isDraft", undefined, Response.json({ isDraft: true })],
      ["PATCH", "/me/messages/draft", { subject: "Re: Site plan", ccRecipients: [] }, Response.json({ id: "draft", conversationId: "thread" })],
      ["POST", "/me/messages/draft/send", undefined, new Response(null, { status: 202 })],
    ]);
    expect(await run("email_conversation_draft", { id: "source/id", action: "replyAll", comment: "Hello,\n\nThank you." })).toMatchObject({
      ok: true, data: { messageId: "draft", threadId: "thread", accountId },
    });
    expect(await run("email_draft_update", { id: "draft", patch: { subject: "Re: Site plan", cc: "" } })).toMatchObject({
      ok: true, data: {
        messageId: "draft",
        destinationLinks: [{ href: `/emails?accountId=${accountId}&messageId=draft`, label: "Open draft in Email" }],
      },
    });
    expect(registry.get("email_draft_send")?.defaultConsentLevel).toBe("always");
    expect(await run("email_draft_send", { id: "draft" })).toMatchObject({ ok: true, data: { draftMessageId: "draft" } });
    expect(graph).toHaveBeenCalledTimes(4);
  });

  it("adds the saved signature to the existing Outlook draft body only when requested", async () => {
    service.updateAccount("u1", accountId, { signature: "<Team>\nExample" });
    const text = "Hello,\nHere is the site plan.";
    const content = "<p>Hello,</p><p>Here is the site plan.</p>";
    const html = `<html><body>${content}</body></html>`;
    const graph = mockGraph([
      ["GET", "/me/messages/draft?$select=isDraft", undefined, Response.json({ isDraft: true })],
      ["PATCH", "/me/messages/draft", { body: { contentType: "HTML", content: `<html><body>${content}<br><br>-- <br>&lt;Team&gt;<br>Example</body></html>` } },
        Response.json({ id: "draft", conversationId: "thread" })],
      ["GET", "/me/messages/draft?$select=isDraft", undefined, Response.json({ isDraft: true })],
      ["PATCH", "/me/messages/draft", { body: { contentType: "Text", content: text } }, Response.json({ id: "draft" })],
    ]);
    expect(await run("email_draft_update", { id: "draft", patch: { body: html, html: true, includeSignature: true } }))
      .toMatchObject({ ok: true, data: { messageId: "draft" } });
    service.updateAccount("u1", accountId, { signatureEnabled: false });
    expect(await run("email_draft_update", { id: "draft", patch: { body: text, includeSignature: true } }))
      .toMatchObject({ ok: false, message: "This mailbox has no enabled Jait signature." });
    expect(await run("email_draft_update", { id: "draft", patch: { includeSignature: true } }))
      .toMatchObject({ ok: false, message: expect.stringContaining("Include a body") });
    expect(await run("email_draft_update", { id: "draft", patch: { body: text, includeSignature: false } }))
      .toMatchObject({ ok: true, data: { messageId: "draft" } });
    expect(graph).toHaveBeenCalledTimes(4);
  });

  it("validates account ownership, provider and draft-only changes before writing", async () => {
    const gmailAccount = seedMailbox("u1", "owner@gmail.com");
    const graph = mockGraph([
      ["GET", "/me/messages/sent?$select=isDraft", undefined, Response.json({ isDraft: false })],
    ]);
    expect(await registry.execute("email_draft_send", { accountId, id: "draft" }, { ...context, userId: "u2" })).toMatchObject({ ok: false });
    expect(await run("email_draft_send", { accountId: gmailAccount.id, id: "draft" })).toMatchObject({ ok: false, message: expect.stringMatching(/Outlook account/) });
    expect(await run("email_conversation_draft", { id: "message", action: "forward" })).toMatchObject({ ok: false });
    for (const [tool, input] of [
      ["email_conversation_draft", { id: "message", action: "reply", comment: "Thank you. Regards, Sam" }],
      ["email_draft_update", { id: "draft", patch: { body: "Hello, please review." } }],
    ] as const) {
      expect(await run(tool, input)).toMatchObject({
        ok: false, message: expect.stringContaining("formatting requires at least two lines"),
      });
    }
    expect(await run("email_draft_update", { id: "sent", patch: { subject: "Changed" } })).toMatchObject({ ok: false });
    expect(graph).toHaveBeenCalledTimes(1);
  });

  it("creates and lists child folders, moves a message and invalidates inbox summaries", async () => {
    const folderFields = "id,displayName,parentFolderId,childFolderCount,totalItemCount,unreadItemCount";
    const nextCursor = `${base}/me/mailFolders/root/childFolders?$skip=50`;
    const graph = mockGraph([
      ["POST", "/me/mailFolders/root/childFolders", { displayName: "Sites" }, Response.json({ id: "sites", displayName: "Sites", parentFolderId: "root" }, { status: 201 })],
      ["GET", `/me/mailFolders/root/childFolders?$top=50&$select=${folderFields}`, undefined,
        Response.json({ value: [{ id: "sites", displayName: "Sites", parentFolderId: "root" }], "@odata.nextLink": nextCursor })],
      ["GET", "/me/mailFolders/root/childFolders?$skip=50", undefined, Response.json({ value: [] })],
      ["GET", "/me/mailFolders/inbox/messages?%24top=30&%24select=id%2CconversationId%2Csubject%2CbodyPreview%2CreceivedDateTime%2CisRead%2CisDraft%2Cimportance%2CparentFolderId%2Cflag%2ChasAttachments%2Ccategories%2Cfrom%2CtoRecipients&%24orderby=receivedDateTime+desc",
        undefined, Response.json({ value: [{ id: "original" }] })],
      ["POST", "/me/messages/original/move", { destinationId: "sites" }, Response.json({ id: "moved", parentFolderId: "sites" }, { status: 201 })],
      ["PATCH", "/me/messages/moved", { isRead: false, importance: "high", flag: { flagStatus: "flagged" } },
        Response.json({ id: "moved", isRead: false, importance: "high", flag: { flagStatus: "flagged" } })],
    ]);
    expect(await run("email_folder_create", { name: "Sites", parentFolderId: "root" })).toMatchObject({ ok: true, data: { id: "sites" } });
    expect(await run("email_folders", { parentFolderId: "root" })).toMatchObject({ ok: true, data: { folders: [{ id: "sites" }], nextCursor } });
    expect(await run("email_folders", { parentFolderId: "root", cursor: nextCursor })).toMatchObject({ ok: true, data: { folders: [] } });
    expect(await run("email_folders", { parentFolderId: "other", cursor: nextCursor })).toMatchObject({ ok: false });
    await service.listMessages("u1", accountId, { folder: "inbox", limit: 30 });
    expect(service.cachedInbox("u1", accountId)).toHaveLength(1);
    expect(await run("email_message_transfer", { id: "original", action: "move", destinationId: "sites" })).toMatchObject({ ok: true, data: { id: "moved", folderId: "sites" } });
    expect(service.cachedInbox("u1", accountId)).toBeNull();
    expect(await run("email_message_state", { id: "moved", isRead: false, importance: "high", flagStatus: "flagged" })).toMatchObject({ ok: true, data: { unread: true, flagStatus: "flagged", importance: "high" } });
    expect(graph).toHaveBeenCalledTimes(6);
  });

  it("reports completed and untouched messages when a bulk transfer fails partway", async () => {
    const graph = mockGraph([
      ["POST", "/me/messages/first/move", { destinationId: "archive" }, Response.json({ id: "moved", parentFolderId: "archive" }, { status: 201 })],
      ["POST", "/me/messages/second/move", { destinationId: "archive" }, Response.json({ error: { message: "Retry later" } }, { status: 429 })],
    ]);
    expect(await run("email_message_transfer_many", { ids: ["first", "second", "third"], action: "move", destinationId: "archive" })).toMatchObject({
      ok: false,
      data: { transferred: [{ sourceId: "first", id: "moved", folderId: "archive" }], unconfirmedId: "second", remainingIds: ["third"] },
    });
    expect(await run("email_message_transfer_many", { ids: ["first", "first"], action: "move", destinationId: "archive" })).toMatchObject({ ok: false });
    expect(graph).toHaveBeenCalledTimes(2);
  });

  it("downloads attachment bytes into the project and attaches that file to a draft", async () => {
    const disposable = fileURLToPath(new URL("../../../../../.jait/artifacts/disposable/", import.meta.url));
    await mkdir(disposable, { recursive: true });
    const fixture = await mkdtemp(join(disposable, "outlook-attachment-"));
    const projectRoot = join(fixture, "project");
    const attachments = "/me/messages/received/attachments";
    const metadata = { id: "pdf", name: "plan.pdf", size: 12, contentType: "application/pdf", "@odata.type": "#microsoft.graph.fileAttachment" };
    const content = Buffer.from("%PDF-fixture");
    const path = ".jait/artifacts/plan.pdf";
    try {
      await mkdir(projectRoot);
      await writeFile(join(fixture, "outside.pdf"), "not in project");
      await symlink(join(fixture, "outside.pdf"), join(projectRoot, "escape.pdf"));
      const surfaces = new SurfaceRegistry();
      surfaces.register({ type: "filesystem", create: (id) => new FileSystemSurface(id) });
      registry = new ToolRegistry();
      for (const tool of createEmailTools(service, undefined, surfaces)) registry.register(tool);
      const graph = mockGraph([
        ["GET", `${attachments}?$top=25&$select=id,name,size,contentType,isInline`, undefined, Response.json({ value: [metadata] })],
        ["GET", `${attachments}/pdf?$select=id,name,size,contentType,isInline`, undefined, Response.json(metadata)],
        ["GET", `${attachments}/pdf/$value`, undefined, new Response(content)],
        ["GET", "/me/messages/draft?$select=isDraft", undefined, Response.json({ isDraft: true })],
        ["POST", "/me/messages/draft/attachments", { "@odata.type": "#microsoft.graph.fileAttachment", name: "plan.pdf", contentBytes: content.toString("base64") },
          Response.json({ ...metadata, id: "draft-pdf" }, { status: 201 })],
        ["GET", "/me/messages/draft?$select=isDraft", undefined, Response.json({ isDraft: true })],
        ["DELETE", "/me/messages/draft/attachments/draft-pdf", undefined, new Response(null, { status: 204 })],
      ]);
      function transfer(name: string, args: Record<string, unknown>) {
        return registry.execute(name, { accountId, ...args }, { ...context, projectRoot });
      }
      expect(await transfer("email_attachments", { id: "received" })).toMatchObject({
        ok: true, data: { attachments: [{ id: "pdf", name: "plan.pdf", kind: "fileAttachment" }] },
      });
      expect(await transfer("email_attachment_save", { id: "received", attachmentId: "pdf", path: "../outside.pdf" })).toMatchObject({ ok: false });
      expect(await transfer("email_attachment_save", { id: "received", attachmentId: "pdf", path })).toMatchObject({ ok: true, data: { path, size: 12 } });
      expect(await readFile(join(projectRoot, path))).toEqual(content);
      expect(await transfer("email_draft_attachment_add", { id: "draft", path: "escape.pdf" })).toMatchObject({ ok: false });
      expect(await transfer("email_draft_attachment_add", { id: "draft", path })).toMatchObject({ ok: true, data: { id: "draft-pdf" } });
      expect(await transfer("email_draft_attachment_remove", { id: "draft", attachmentId: "draft-pdf" })).toMatchObject({ ok: true });
      expect(graph).toHaveBeenCalledTimes(7);
    } finally {
      await rm(fixture, { recursive: true, force: true });
    }
  });

  it("manages a server rule and explains when Outlook needs additional permission", async () => {
    const path = "/me/mailFolders/inbox/messageRules";
    const rule = { displayName: "File site plans", sequence: 1, isEnabled: true,
      conditions: { subjectContains: ["Site plan"] }, actions: { moveToFolder: "sites", stopProcessingRules: true } };
    const graph = mockGraph([
      ["POST", path, rule, Response.json({ id: "rule", ...rule }, { status: 201 })],
      ["GET", path, undefined, Response.json({ value: [{ id: "rule", ...rule }] })],
      ["PATCH", `${path}/rule`, { isEnabled: false, sequence: 2 }, Response.json({ id: "rule", ...rule, isEnabled: false, sequence: 2 })],
      ["DELETE", `${path}/rule`, undefined, new Response(null, { status: 204 })],
      ["GET", path, undefined, Response.json({ error: { message: "Access denied" } }, { status: 403 })],
    ]);
    expect(registry.listForMcp().map(tool => tool.name)).toContain("email_rule_create");
    expect(registry.get("email_rule_create")?.defaultConsentLevel).toBe("always");
    expect((await createJaitCatalogTool(registry).execute({ pageId: "email", toolOffset: 15 }, context)).ok).toBe(true);
    expect(await run("email_rule_create", { rule })).toMatchObject({ ok: true, data: { id: "rule", isEnabled: true } });
    expect(await run("email_rules")).toMatchObject({ ok: true, data: { rules: [{ id: "rule" }] } });
    expect(await run("email_rule_update", { ruleId: "rule", patch: { isEnabled: false, sequence: 2 } })).toMatchObject({ ok: true });
    expect(await run("email_rule_delete", { ruleId: "rule" })).toMatchObject({ ok: true });
    expect(await run("email_rules")).toMatchObject({ ok: false, message: expect.stringContaining("MailboxSettings.ReadWrite") });
    expect(await run("email_rule_create", { rule: { ...rule, actions: {} } })).toMatchObject({ ok: false });
    expect(graph).toHaveBeenCalledTimes(5);

    service.saveAppCredentials("u1", "outlook", { clientId: "cid", clientSecret: "secret" });
    const { authUrl } = service.startConnect({ provider: "outlook", userId: "u1", redirectUri: "http://x/cb" });
    expect(new URL(authUrl).searchParams.get("scope")).toContain("https://graph.microsoft.com/MailboxSettings.ReadWrite");
  });
});
