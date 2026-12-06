import { embedInlineImages, inlineImageData, INLINE_IMAGE_TYPE } from "./inline-images.js";
// Outlook mailbox client (Microsoft Graph v1.0).

import type {
  EmailFolder,
  EmailMessageFull,
  EmailMessageSummary,
  ListMessagesOptions,
  MailboxClient,
  DraftMessageInput,
  SavedDraft,
  SendMessageInput,
} from "./types.js";

const BASE = "https://graph.microsoft.com/v1.0";
const RULES = "/me/mailFolders/inbox/messageRules";
const FOLDER_FIELDS = "id,displayName,parentFolderId,childFolderCount,totalItemCount,unreadItemCount";
export const OUTLOOK_ATTACHMENT_SIZE_LIMIT = 25 * 1024 * 1024;
const SIMPLE_ATTACHMENT_LIMIT = 3_000_000;
const ATTACHMENT_CHUNK_SIZE = 2 * 1024 * 1024;
const OUTLOOK_UPLOAD_ORIGIN = "https://outlook.office.com";

interface GraphPage<T> { value?: T[]; "@odata.nextLink"?: string }
interface GraphFolder {
  id: string;
  displayName: string;
  parentFolderId?: string;
  childFolderCount?: number;
  totalItemCount?: number;
  unreadItemCount?: number;
}
interface GraphAttachment {
  id: string;
  name: string;
  size: number;
  contentType?: string;
  isInline?: boolean;
  "@odata.type"?: string;
}
export interface OutlookRule {
  id: string;
  displayName: string;
  isEnabled: boolean;
  isReadOnly?: boolean;
  hasError?: boolean;
  sequence: number;
  conditions?: Record<string, unknown>;
  exceptions?: Record<string, unknown>;
  actions: Record<string, unknown>;
}

export class OutlookGraphError extends Error {
  constructor(readonly status: number, message: string) {
    super(`Microsoft Graph error: ${message}`);
  }
}

function segment(value: string): string {
  if (!value || value === "." || value === "..") throw new Error("Invalid Outlook identifier.");
  return encodeURIComponent(value);
}

function messagePath(id: string): string {
  return `/me/messages/${segment(id)}`;
}

function folderPath(id: string): string {
  return `/me/mailFolders/${segment(id)}`;
}

function json(method: string, value: unknown): RequestInit {
  return { method, body: JSON.stringify(value) };
}

function describeFolder(folder: GraphFolder): EmailFolder {
  return {
    id: folder.id,
    name: folder.displayName,
    parentFolderId: folder.parentFolderId,
    childFolderCount: folder.childFolderCount,
    totalCount: folder.totalItemCount,
    unreadCount: folder.unreadItemCount,
  };
}

function describeAttachment(file: GraphAttachment) {
  return {
    id: file.id,
    name: file.name,
    size: file.size,
    contentType: file.contentType,
    isInline: file.isInline,
    kind: file["@odata.type"]?.replace(/^#microsoft\.graph\./, ""),
  };
}

interface GraphRecipient { emailAddress?: { name?: string; address?: string } }
interface GraphMessage {
  id: string;
  conversationId?: string;
  subject?: string;
  bodyPreview?: string;
  receivedDateTime?: string;
  isRead?: boolean;
  isDraft?: boolean;
  importance?: "low" | "normal" | "high";
  parentFolderId?: string;
  flag?: { flagStatus?: "notFlagged" | "complete" | "flagged" };
  hasAttachments?: boolean;
  categories?: string[];
  from?: GraphRecipient;
  toRecipients?: GraphRecipient[];
  ccRecipients?: GraphRecipient[];
  bccRecipients?: GraphRecipient[];
  body?: { contentType?: string; content?: string };
}

function fmtRecipient(r: GraphRecipient | undefined): string {
  const ea = r?.emailAddress;
  if (!ea) return "";
  return ea.name ? `${ea.name} <${ea.address ?? ""}>` : ea.address ?? "";
}

function fmtRecipients(list: GraphRecipient[] | undefined): string {
  return (list ?? []).map(fmtRecipient).filter(Boolean).join(", ");
}

function toGraphRecipients(value: string | undefined): { emailAddress: { address: string } }[] {
  if (!value) return [];
  return value
    .split(/[,;]/)
    .map((s) => s.trim())
    .filter(Boolean)
    .map((address) => ({ emailAddress: { address } }));
}

export class OutlookClient implements MailboxClient {
  private async request(accessToken: string, path: string, init?: RequestInit): Promise<Response> {
    return fetch(`${BASE}${path}`, {
      ...init,
      redirect: "error",
      signal: init?.signal ? AbortSignal.any([init.signal, AbortSignal.timeout(30_000)]) : AbortSignal.timeout(30_000),
      headers: {
        Authorization: `Bearer ${accessToken}`,
        ...(init?.body ? { "Content-Type": "application/json" } : {}),
        ...init?.headers,
      },
    });
  }

  private async gfetch<T = unknown>(accessToken: string, path: string, init?: RequestInit): Promise<T> {
    const response = await this.request(accessToken, path, init);
    if (!response.ok) {
      const data = await response.json().catch(() => undefined) as { error?: { message?: string } } | undefined;
      throw new OutlookGraphError(response.status, data?.error?.message ?? `HTTP ${response.status}`);
    }
    if (response.status === 204) return undefined as T;
    const body = await response.text();
    return (body ? JSON.parse(body) : undefined) as T;
  }

  private async page<T>(accessToken: string, path: string, query: string, cursor?: string) {
    if (cursor) {
      const next = new URL(cursor);
      if (next.origin !== "https://graph.microsoft.com" || next.username || next.password ||
          next.pathname !== `/v1.0${path}` || next.hash) {
        throw new Error("Invalid Outlook pagination cursor for this collection.");
      }
      query = next.search;
    }
    const response = await this.gfetch<GraphPage<T>>(accessToken, path + query);
    return { items: response.value ?? [], nextCursor: response["@odata.nextLink"] };
  }

  private summarize(m: GraphMessage): EmailMessageSummary {
    return {
      id: m.id,
      threadId: m.conversationId,
      from: fmtRecipient(m.from),
      to: fmtRecipients(m.toRecipients),
      subject: m.subject ?? "",
      snippet: m.bodyPreview ?? "",
      date: m.receivedDateTime ?? "",
      unread: m.isRead === false,
      isDraft: m.isDraft,
      importance: m.importance,
      folderId: m.parentFolderId,
      flagStatus: m.flag?.flagStatus,
      labels: m.categories ?? [],
      hasAttachments: m.hasAttachments ?? false,
    };
  }

  async listMessages(accessToken: string, opts: ListMessagesOptions): Promise<EmailMessageSummary[]> {
    const limit = Math.min(Math.max(opts.limit ?? 25, 1), 50);
    const folder = opts.folder ?? "inbox";
    const collection = folder.toLowerCase() === "all" ? "/me/messages" : `${folderPath(folder)}/messages`;
    const params = new URLSearchParams({
      $top: String(limit),
      $select: "id,conversationId,subject,bodyPreview,receivedDateTime,isRead,isDraft,importance,parentFolderId,flag,hasAttachments,categories,from,toRecipients",
    });
    let path: string;
    if (opts.query) {
      // $search cannot be combined with $orderby.
      params.set("$search", `"${opts.query.replace(/"/g, "")}"`);
      path = `${collection}?${params.toString()}`;
    } else {
      params.set("$orderby", "receivedDateTime desc");
      path = `${collection}?${params.toString()}`;
    }
    const data = (await this.gfetch(accessToken, path, {
      headers: { ConsistencyLevel: "eventual" },
    })) as { value?: GraphMessage[] };
    return (data.value ?? []).map((m) => this.summarize(m));
  }

  async getMessage(accessToken: string, id: string): Promise<EmailMessageFull> {
    const m = (await this.gfetch(accessToken, messagePath(id))) as GraphMessage;
    const summary = this.summarize(m);
    const isHtml = (m.body?.contentType ?? "").toLowerCase() === "html";
    let html = isHtml ? m.body?.content ?? "" : "";
    if (/cid:/i.test(html)) {
      const images = new Map<string, string>();
      try {
        const attachments = await this.gfetch(accessToken, `${messagePath(id)}/attachments?$select=id,contentId,isInline,contentType,size&$top=20`) as { value?: { id: string; contentId?: string; isInline?: boolean; contentType?: string; size?: number }[] };
        for (const attachment of (attachments.value ?? []).slice(0, 20)) {
          if (images.size >= 12) break;
          if (!attachment.isInline || !attachment.contentId || !html.includes("cid:" + attachment.contentId) || !INLINE_IMAGE_TYPE.test(attachment.contentType || "") || (attachment.size ?? 0) > 1024 * 1024) continue;
          const raw = await this.gfetch(accessToken, `${messagePath(id)}/attachments/${encodeURIComponent(attachment.id)}?$select=contentBytes`) as { contentBytes?: string };
          const data = raw.contentBytes && inlineImageData(attachment.contentType!, raw.contentBytes);
          if (data) images.set(attachment.contentId, data);
        }
      } catch { /* Keep the message available when attachments are unavailable. */ }
      html = embedInlineImages(html, images);
    }
    return {
      ...summary,
      cc: fmtRecipients(m.ccRecipients),
      ...(m.isDraft ? { bcc: fmtRecipients(m.bccRecipients) } : {}),
      bodyText: isHtml ? "" : m.body?.content ?? "",
      bodyHtml: html,
    };
  }

  async sendMessage(accessToken: string, input: SendMessageInput): Promise<{ id: string }> {
    if (input.replyToMessageId) {
      await this.gfetch(accessToken, `${messagePath(input.replyToMessageId)}/reply`, {
        method: "POST",
        body: JSON.stringify({
          message: {
            toRecipients: input.to ? toGraphRecipients(input.to) : undefined,
            ccRecipients: toGraphRecipients(input.cc),
          },
          comment: input.body,
        }),
      });
      return { id: input.replyToMessageId };
    }
    await this.gfetch(accessToken, "/me/sendMail", {
      method: "POST",
      body: JSON.stringify({
        message: this.composeMessage(input),
        saveToSentItems: true,
      }),
    });
    return { id: "" };
  }

  private composeMessage(input: DraftMessageInput) {
    return {
      subject: input.subject,
      body: { contentType: input.html ? "HTML" : "Text", content: input.body },
      toRecipients: toGraphRecipients(input.to),
      ccRecipients: toGraphRecipients(input.cc),
      bccRecipients: toGraphRecipients(input.bcc),
    };
  }

  async createDraft(accessToken: string, input: DraftMessageInput): Promise<SavedDraft> {
    const draft = (await this.gfetch(accessToken, "/me/messages", {
      method: "POST",
      body: JSON.stringify(this.composeMessage(input)),
    })) as { id: string };
    return { folder: "drafts", messageId: draft.id };
  }

  async tagMessage(accessToken: string, id: string, add: string[], remove: string[]): Promise<void> {
    const path = messagePath(id);
    const m = (await this.gfetch(accessToken, `${path}?$select=categories`)) as GraphMessage;
    const current = new Set(m.categories ?? []);
    for (const c of add) current.add(c);
    for (const c of remove) current.delete(c);
    await this.gfetch(accessToken, path, {
      method: "PATCH",
      body: JSON.stringify({ categories: [...current] }),
    });
  }

  async deleteMessage(accessToken: string, id: string): Promise<void> {
    // DELETE moves the message to Deleted Items.
    await this.gfetch(accessToken, messagePath(id), { method: "DELETE" });
  }

  async listFolders(accessToken: string): Promise<EmailFolder[]> {
    return (await this.listFolderPage(accessToken)).folders;
  }

  async listFolderPage(accessToken: string, parentFolderId?: string, cursor?: string) {
    const path = parentFolderId ? `${folderPath(parentFolderId)}/childFolders` : "/me/mailFolders";
    const { items, nextCursor } = await this.page<GraphFolder>(accessToken, path, `?$top=50&$select=${FOLDER_FIELDS}`, cursor);
    return { folders: items.map(describeFolder), nextCursor };
  }

  async createFolder(accessToken: string, displayName: string, parentFolderId?: string) {
    const path = parentFolderId ? `${folderPath(parentFolderId)}/childFolders` : "/me/mailFolders";
    return describeFolder(await this.gfetch<GraphFolder>(accessToken, path, json("POST", { displayName })));
  }

  async renameFolder(accessToken: string, id: string, displayName: string) {
    return describeFolder(await this.gfetch<GraphFolder>(accessToken, folderPath(id), json("PATCH", { displayName })));
  }

  async transferFolder(accessToken: string, id: string, action: "move" | "copy", destinationId: string) {
    return describeFolder(await this.gfetch<GraphFolder>(accessToken, `${folderPath(id)}/${action}`, json("POST", { destinationId })));
  }

  async deleteFolder(accessToken: string, id: string) {
    await this.gfetch(accessToken, folderPath(id), { method: "DELETE" });
  }

  async transferMessage(accessToken: string, id: string, action: "move" | "copy", destinationId: string, signal?: AbortSignal) {
    const message = await this.gfetch<GraphMessage>(accessToken, `${messagePath(id)}/${action}`, { ...json("POST", { destinationId }), signal });
    return { id: message.id, folderId: message.parentFolderId };
  }

  async setMessageState(accessToken: string, id: string, state: {
    isRead?: boolean;
    flagStatus?: NonNullable<GraphMessage["flag"]>["flagStatus"];
    importance?: "low" | "normal" | "high";
  }) {
    const { isRead, flagStatus, importance } = state;
    const message = await this.gfetch<GraphMessage>(accessToken, messagePath(id), json("PATCH", {
      isRead,
      importance,
      ...(flagStatus === undefined ? {} : { flag: { flagStatus } }),
    }));
    return { id: message.id, unread: message.isRead === false, flagStatus: message.flag?.flagStatus, importance: message.importance };
  }

  async createConversationDraft(accessToken: string, id: string, action: "reply" | "replyAll" | "forward", comment?: string, to?: string) {
    const operation = { reply: "createReply", replyAll: "createReplyAll", forward: "createForward" }[action];
    const body = { comment, ...(action === "forward" ? { toRecipients: toGraphRecipients(to) } : {}) };
    const init = action !== "forward" && comment === undefined ? { method: "POST" } : json("POST", body);
    const draft = await this.gfetch<GraphMessage>(accessToken, `${messagePath(id)}/${operation}`, init);
    return { messageId: draft.id, folder: "drafts", threadId: draft.conversationId };
  }

  private async assertDraft(accessToken: string, id: string) {
    const message = await this.gfetch<GraphMessage>(accessToken, `${messagePath(id)}?$select=isDraft`);
    if (message.isDraft !== true) throw new Error("This Outlook message is already sent or is not a draft.");
  }

  async updateDraft(accessToken: string, id: string, patch: Partial<DraftMessageInput>) {
    await this.assertDraft(accessToken, id);
    const message = await this.gfetch<GraphMessage>(accessToken, messagePath(id), json("PATCH", {
      subject: patch.subject,
      body: patch.body === undefined ? undefined : { contentType: patch.html ? "HTML" : "Text", content: patch.body },
      toRecipients: patch.to === undefined ? undefined : toGraphRecipients(patch.to),
      ccRecipients: patch.cc === undefined ? undefined : toGraphRecipients(patch.cc),
      bccRecipients: patch.bcc === undefined ? undefined : toGraphRecipients(patch.bcc),
    }));
    return { folder: "drafts", messageId: message.id, threadId: message.conversationId };
  }

  async sendDraft(accessToken: string, id: string) {
    await this.gfetch(accessToken, `${messagePath(id)}/send`, { method: "POST" });
    return { draftMessageId: id };
  }

  async listAttachments(accessToken: string, id: string, cursor?: string) {
    const { items, nextCursor } = await this.page<GraphAttachment>(accessToken, `${messagePath(id)}/attachments`,
      "?$top=25&$select=id,name,size,contentType,isInline", cursor);
    return { attachments: items.map(describeAttachment), nextCursor };
  }

  async downloadAttachment(accessToken: string, id: string, attachmentId: string, signal?: AbortSignal) {
    const path = `${messagePath(id)}/attachments/${segment(attachmentId)}`;
    const metadata = describeAttachment(await this.gfetch<GraphAttachment>(accessToken, `${path}?$select=id,name,size,contentType,isInline`, { signal }));
    if (metadata.kind === "referenceAttachment") throw new Error("This Outlook attachment is a cloud reference. Open the linked file in Outlook.");
    if (metadata.size > OUTLOOK_ATTACHMENT_SIZE_LIMIT) throw new Error("Outlook attachment exceeds the 25 MiB download limit.");
    const response = await this.request(accessToken, `${path}/$value`, { signal });
    if (!response.ok || !response.body) {
      await response.body?.cancel();
      throw new OutlookGraphError(response.status, "Could not download the Outlook attachment.");
    }
    const reader = response.body.getReader();
    const chunks: Uint8Array[] = [];
    let size = 0;
    for (;;) {
      const { value, done } = await reader.read();
      if (done) break;
      size += value.byteLength;
      if (size > OUTLOOK_ATTACHMENT_SIZE_LIMIT) {
        await reader.cancel();
        throw new Error("Outlook attachment exceeds the 25 MiB download limit.");
      }
      chunks.push(value);
    }
    return { metadata, bytes: Buffer.concat(chunks, size) };
  }

  async addDraftAttachment(accessToken: string, id: string, name: string, bytes: Uint8Array, signal?: AbortSignal) {
    if (bytes.byteLength > OUTLOOK_ATTACHMENT_SIZE_LIMIT) throw new Error("Outlook draft attachment exceeds the 25 MiB upload limit.");
    await this.assertDraft(accessToken, id);
    if (bytes.byteLength >= SIMPLE_ATTACHMENT_LIMIT) return this.uploadLargeAttachment(accessToken, id, name, bytes, signal);
    const file = await this.gfetch<GraphAttachment>(accessToken, `${messagePath(id)}/attachments`, { ...json("POST", {
      "@odata.type": "#microsoft.graph.fileAttachment",
      name,
      contentBytes: Buffer.from(bytes).toString("base64"),
    }), signal });
    return describeAttachment(file);
  }

  private async uploadLargeAttachment(accessToken: string, id: string, name: string, bytes: Uint8Array, signal?: AbortSignal) {
    const session = await this.gfetch<{ uploadUrl: string }>(accessToken,
      `${messagePath(id)}/attachments/createUploadSession`, { ...json("POST", {
        AttachmentItem: { attachmentType: "file", name, size: bytes.byteLength },
      }), signal });
    const uploadUrl = new URL(session.uploadUrl);
    if (uploadUrl.origin !== OUTLOOK_UPLOAD_ORIGIN || uploadUrl.username || uploadUrl.password || uploadUrl.hash ||
        !uploadUrl.pathname.startsWith("/api/v2.0/") || !uploadUrl.pathname.includes("/AttachmentSessions(")) {
      throw new Error("Outlook returned an unexpected upload endpoint.");
    }

    try {
      const total = bytes.byteLength;
      for (let start = 0; start < total; start += ATTACHMENT_CHUNK_SIZE) {
        const end = Math.min(start + ATTACHMENT_CHUNK_SIZE, total);
        const timeout = AbortSignal.timeout(30_000);
        const response = await fetch(uploadUrl, {
          method: "PUT", redirect: "error", signal: signal ? AbortSignal.any([signal, timeout]) : timeout,
          headers: {
            "Content-Type": "application/octet-stream",
            "Content-Length": String(end - start),
            "Content-Range": `bytes ${start}-${end - 1}/${total}`,
          },
          body: Buffer.from(bytes.subarray(start, end)),
        });
        if (end === total && response.status === 201) {
          const location = response.headers.get("location");
          const attachmentId = location?.match(/\/Attachments\('((?:[\w+=/-]|%2[bf]|%3d)+)'\)\/?$/i)?.[1];
          await response.body?.cancel();
          // Graph confirms attachment creation even if the Location header omits the ID.
          return { name, size: total, kind: "fileAttachment", id: attachmentId ? decodeURIComponent(attachmentId) : undefined };
        }
        if (response.status !== 200 || end === total) {
          await response.body?.cancel();
          throw new Error(`Unexpected Outlook attachment response (HTTP ${response.status}).`);
        }
        const progress = await response.json() as { nextExpectedRanges?: string[] };
        if (progress.nextExpectedRanges?.[0] !== String(end)) throw new Error("Unexpected Outlook attachment upload offset.");
      }
      throw new Error("Outlook did not confirm the attachment upload.");
    } catch (error) {
      // The upload URL carries a temporary credential. Keep it out of tool results and logs.
      await fetch(uploadUrl, { method: "DELETE", redirect: "error", signal: AbortSignal.timeout(5_000) })
        .then((response) => response.body?.cancel()).catch(() => undefined);
      if (signal?.aborted) throw new Error("Outlook attachment upload was cancelled.");
      throw new Error("Outlook did not confirm the attachment upload. Check the draft's attachments before retrying.", { cause: error });
    }
  }

  async removeDraftAttachment(accessToken: string, id: string, attachmentId: string) {
    await this.assertDraft(accessToken, id);
    await this.gfetch(accessToken, `${messagePath(id)}/attachments/${segment(attachmentId)}`, { method: "DELETE" });
  }

  async listRules(accessToken: string, cursor?: string) {
    const { items, nextCursor } = await this.page<OutlookRule>(accessToken, RULES, "", cursor);
    return { rules: items, nextCursor };
  }

  async createRule(accessToken: string, value: Omit<OutlookRule, "id">) {
    return this.gfetch<OutlookRule>(accessToken, RULES, json("POST", value));
  }

  async updateRule(accessToken: string, id: string, patch: Partial<Omit<OutlookRule, "id">>) {
    return this.gfetch<OutlookRule>(accessToken, `${RULES}/${segment(id)}`, json("PATCH", patch));
  }

  async deleteRule(accessToken: string, id: string) {
    await this.gfetch(accessToken, `${RULES}/${segment(id)}`, { method: "DELETE" });
  }

  async getProfileEmail(accessToken: string): Promise<string> {
    const data = (await this.gfetch(accessToken, "/me?$select=mail,userPrincipalName")) as {
      mail?: string;
      userPrincipalName?: string;
    };
    return data.mail ?? data.userPrincipalName ?? "";
  }
}
