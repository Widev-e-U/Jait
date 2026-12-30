import { withJaitDestination, type EmailAccount } from "@jait/shared";
import { basename, posix, win32 } from "node:path";
import { z } from "zod";
import type { EmailService } from "../services/email/index.js";
import { OUTLOOK_ATTACHMENT_SIZE_LIMIT, type OutlookClient } from "../services/email/outlook.js";
import { FileSystemSurface } from "../surfaces/filesystem.js";
import { RemoteFileSystemSurface } from "../surfaces/remote-filesystem.js";
import type { SurfaceRegistry } from "../surfaces/registry.js";
import type { ToolContext, ToolDefinition, ToolParametersSchema } from "./contracts.js";
import { getFs } from "./core/get-fs.js";
import { assertEmailBodyFormatting, emailBodyGuidance, plainEmailBodyGuidance } from "./email-body-format.js";
import { outlookRuleFields } from "./outlook-rules-schema.js";

const identifier = z.string().min(1).max(2048).refine((value) => value !== "." && value !== "..");
const accountId = identifier.optional().describe("Connected account ID. Required when multiple accounts are connected.");
const id = identifier.describe("Outlook message ID from email_list or a draft tool.");
const folderId = identifier.describe("Outlook folder ID from email_folders.");
const ruleId = identifier.describe("Outlook inbox rule ID from email_rules.");
const attachmentId = identifier.describe("Outlook attachment ID from email_attachments.");
const transferAction = z.enum(["move", "copy"]);
const destinationId = identifier.describe("Folder ID or a well-known name such as archive, inbox, junkemail or deleteditems.");
const cursor = z.string().min(1).max(8192).optional().describe("Pass nextCursor from the preceding page unchanged.");
const displayName = z.string().trim().min(1).max(255);
const content = z.string().max(500_000);
const recipients = z.string().max(8192).refine((value) => !value || value.split(/[,;]/).every((part) => z.email().safeParse(part.trim()).success),
  "Provide comma-separated email addresses, or an empty string to clear the field.");
const projectPath = z.string().min(1).max(2048).refine((value) =>
  !posix.isAbsolute(value) && !win32.isAbsolute(value) &&
  !value.includes(":") && [...value].every((char) => char >= " " && char !== "\x7f") &&
  value.split(/[\\/]/).every((part) => part && part !== "." && part !== ".."),
"Use a relative file path within the active project.");
const draftPatch = z.strictObject({
  to: recipients.optional(), cc: recipients.optional(), bcc: recipients.optional(),
  subject: z.string().max(998).optional(),
  body: content.optional().describe(
    "Entire replacement body, including any quoted history and signature to preserve. " +
    "When editing HTML, start with bodyHtml from email_read. Keep its styles and match the formatting of adjacent paragraphs and lists. " +
    emailBodyGuidance,
  ),
  html: z.boolean().optional().describe("Format of replacement body. Defaults to plain text."),
  includeSignature: z.boolean().optional().describe("Apply the mailbox's enabled Jait signature to the supplied body. Default false."),
}).refine((patch) => patch.html === undefined || patch.body !== undefined, "Provide a body when setting html.")
  .refine((patch) => !patch.includeSignature || patch.body !== undefined, "Include a body when requesting the saved signature.")
  .refine((patch) => Object.keys(patch).some((field) => field !== "includeSignature"),
    "Provide at least one draft field to update.");
const rulePatch = z.strictObject(outlookRuleFields).partial()
  .refine((patch) => Object.keys(patch).length > 0, "Provide at least one rule field to update.");

type RefreshMailbox = (context: ToolContext, accountId: string) => void;

function mailboxTool<S extends z.ZodObject>(
  name: string,
  description: string,
  schema: S,
  risk: NonNullable<ToolDefinition["risk"]>,
  execute: (input: z.output<S>, context: ToolContext) => Promise<{ ok?: boolean; message: string; data?: unknown }>,
): ToolDefinition {
  const { $schema: _schema, ...parameters } = z.toJSONSchema(schema, { io: "input" });
  return {
    name, description, tier: "standard", category: "web", source: "builtin", risk,
    ...(risk === "high" ? { defaultConsentLevel: "always" as const } : {}),
    parameters: parameters as unknown as ToolParametersSchema,
    async execute(input, context) {
      const args = schema.safeParse(input ?? {});
      if (!args.success) {
        return { ok: false, message: args.error.issues.map((issue) => `${issue.path.join(".") || "input"}: ${issue.message}`).join("\n") };
      }
      try {
        return { ok: true, ...(await execute(args.data, context)) };
      } catch (error) {
        return { ok: false, message: error instanceof Error ? error.message : "Mailbox operation failed." };
      }
    },
  };
}

async function projectFilesystem(registry: SurfaceRegistry, context: ToolContext) {
  if (!context.projectRoot) throw new Error("Open a project before transferring Outlook attachments.");
  const fs = await getFs(registry, context);
  if (context.executionNodeId && context.executionNodeId !== "gateway" && !(fs instanceof RemoteFileSystemSurface)) {
    throw new Error("Open the remote project on its device before transferring Outlook attachments.");
  }
  const root = fs.snapshot().metadata?.projectRoot;
  const normalize = (path: string) => path.replace(/\\/g, "/").replace(/\/+$/, "");
  if (typeof root !== "string" || normalize(root) !== normalize(context.projectRoot)) {
    throw new Error("The filesystem surface must belong to the active project before transferring Outlook attachments.");
  }
  return fs;
}

export function createOutlookTools(email: EmailService, refresh: RefreshMailbox, registry?: SurfaceRegistry): ToolDefinition[] {
  function outlook<S extends z.ZodRawShape>(
    name: string,
    description: string,
    shape: S,
    risk: NonNullable<ToolDefinition["risk"]>,
    success: string,
    operation: (client: OutlookClient, token: string, input: z.output<z.ZodObject<S>>, context: ToolContext, account: EmailAccount) => Promise<object | void>,
    options: { rules?: boolean; mailboxWrite?: boolean } = {},
  ) {
    const schema = z.strictObject({ ...shape, accountId });
    return mailboxTool(name, description, schema, risk, async (parsed, context) => {
      const input = parsed as unknown as z.output<z.ZodObject<S>> & { accountId?: string };
      const write = options.mailboxWrite ?? (risk !== "low");
      const result = await email.withOutlook(context.userId ?? null, input.accountId,
        (client, token, account) => operation(client, token, input, context, account), { write, rules: options.rules });
      if (write) refresh(context, result.accountId);
      const data = { ...result.result, accountId: result.accountId };
      if (result.result && "folder" in result.result && result.result.folder === "drafts" &&
          "messageId" in result.result && typeof result.result.messageId === "string") {
        return {
          message: success,
          data: withJaitDestination(data, "email.message", { accountId: result.accountId, messageId: result.result.messageId }, "Open draft in Email"),
        };
      }
      return { message: success, data };
    });
  }

  const tools: ToolDefinition[] = [
    mailboxTool("email_folders", "List mailbox folders with IDs. For Outlook, pass parentFolderId to list subfolders and use nextCursor to page.",
      z.strictObject({ accountId, parentFolderId: folderId.optional(), cursor }), "low", async (input, context) => {
        const data = await email.listFolderPage(context.userId ?? null, input.accountId, input.parentFolderId, input.cursor);
        return { message: `${data.folders.length} folder(s).`, data };
      }),
    outlook("email_folder_create", "Create a top-level Outlook folder or a subfolder under parentFolderId.",
      { name: displayName, parentFolderId: folderId.optional() }, "medium", "Outlook folder created.",
      (client, token, input) => client.createFolder(token, input.name, input.parentFolderId)),
    outlook("email_folder_rename", "Rename an Outlook folder.",
      { folderId, name: displayName }, "medium", "Outlook folder renamed.",
      (client, token, input) => client.renameFolder(token, input.folderId, input.name)),
    outlook("email_folder_move", "Move an Outlook folder and its contents under a different parent. Use msgfolderroot for the mailbox root.",
      { folderId, destinationId: folderId }, "medium", "Outlook folder moved.",
      (client, token, input) => client.transferFolder(token, input.folderId, "move", input.destinationId)),
    outlook("email_folder_copy", "Copy an Outlook folder and its contents under a different parent. Use msgfolderroot for the mailbox root.",
      { folderId, destinationId: folderId }, "medium", "Outlook folder copied.",
      (client, token, input) => client.transferFolder(token, input.folderId, "copy", input.destinationId)),
    outlook("email_folder_delete", "Delete an Outlook folder and its contents.",
      { folderId }, "high", "Outlook folder deleted.",
      (client, token, input) => client.deleteFolder(token, input.folderId)),
    outlook("email_message_transfer", "Move or copy an Outlook message to a folder. To archive, use move and destinationId 'archive'. To restore a message or move it out of Junk, use its current message ID and move it to 'inbox' or another folder. Returns the new message ID.",
      { id, action: transferAction, destinationId },
      "medium", "Outlook message transferred.",
      (client, token, input, context) => client.transferMessage(token, input.id, input.action, input.destinationId, context.signal)),
    mailboxTool("email_message_transfer_many", "Move or copy up to 10 explicitly selected Outlook messages, in order. Stops at the first error and returns each successful transfer's new message ID and the remaining IDs. Use email_list to find existing messages matching a rule.",
      z.strictObject({ accountId, ids: z.array(id).min(1).max(10).refine((ids) => new Set(ids).size === ids.length, "Provide distinct message IDs."),
        action: transferAction, destinationId }), "medium", async (input, context) => {
        const { accountId, result } = await email.withOutlook(context.userId ?? null, input.accountId, async (client, token) => {
          const transferred = [];
          for (const [index, sourceId] of input.ids.entries()) {
            if (context.signal?.aborted) return { transferred, remainingIds: input.ids.slice(index), error: "Transfer cancelled." };
            try {
              const result = await client.transferMessage(token, sourceId, input.action, input.destinationId, context.signal);
              transferred.push({ sourceId, ...result });
            } catch (error) {
              return {
                transferred, remainingIds: input.ids.slice(index + 1), unconfirmedId: sourceId,
                error: error instanceof Error ? error.message : "Message transfer failed.",
              };
            }
          }
          return { transferred, remainingIds: [] };
        }, { write: true });
        refresh(context, accountId);
        const count = `${result.transferred.length}/${input.ids.length} Outlook messages transferred.`;
        return {
          ok: !result.error,
          message: result.error ? `${count} ${result.error}${result.unconfirmedId ? " Check the destination for the unconfirmed message before retrying." : ""}` : count,
          data: { accountId, ...result },
        };
      }),
    outlook("email_message_state", "Mark an Outlook message read/unread set its importance, or set, clear or complete its native follow-up flag. Provide at least one change.",
      { id, isRead: z.boolean().optional(), flagStatus: z.enum(["flagged", "notFlagged", "complete"]).optional(),
        importance: z.enum(["low", "normal", "high"]).optional() }, "medium", "Outlook message updated.",
      (client, token, input) => {
        const { isRead, flagStatus, importance } = input;
        if (isRead === undefined && flagStatus === undefined && importance === undefined) {
          throw new Error("Provide isRead, flagStatus or importance.");
        }
        return client.setMessageState(token, input.id, { isRead, flagStatus, importance });
      }),
    outlook("email_conversation_draft", "Save an unsent Outlook reply, reply-all, or forward draft from an existing message. Outlook supplies the quoted message. Forward requires recipients.",
      { id, action: z.enum(["reply", "replyAll", "forward"]), comment: content.optional().describe(plainEmailBodyGuidance), to: recipients.optional() }, "medium", "Outlook conversation draft saved.",
      (client, token, input) => {
        if (input.action === "forward" ? !input.to : input.to !== undefined) {
          throw new Error("Provide to for a forward. Outlook supplies recipients for replies.");
        }
        if (!input.comment?.trim()) {
          throw new Error("Provide a formatted comment for the conversation draft; without one only the quoted message would be saved.");
        }
        assertEmailBodyFormatting(input.comment);
        return client.createConversationDraft(token, input.id, input.action, input.comment, input.to);
      }),
    outlook("email_draft_update", "Edit an Outlook draft in place. Omitted fields stay unchanged. Set patch.includeSignature to add the saved Jait signature to the supplied body. Empty recipient fields clear those recipients.",
      { id, patch: draftPatch }, "medium", "Outlook draft updated.",
      (client, token, input, _context, account) => {
        const { includeSignature, ...patch } = input.patch;
        assertEmailBodyFormatting(patch.body, patch.html);
        if (includeSignature) {
          if (patch.body === undefined) throw new Error("Include a body when requesting the saved signature.");
          patch.body = email.draftBodyWithSignature(account, patch.body, patch.html);
        }
        return client.updateDraft(token, input.id, patch);
      }),
    outlook("email_draft_send", "Send an existing Outlook draft as it currently stands, including its recipients, body and attachments. Use email_read and email_attachments to review it first.",
      { id }, "high", "Outlook accepted the draft for sending.",
      (client, token, input) => client.sendDraft(token, input.id)),
    outlook("email_attachments", "List Outlook message attachments with IDs and sizes. Pass nextCursor to page.",
      { id, cursor }, "low", "Outlook attachments listed.",
      (client, token, input) => client.listAttachments(token, input.id, input.cursor)),
    outlook("email_draft_attachment_remove", "Remove an attachment from an unsent Outlook draft.",
      { id, attachmentId }, "medium", "Outlook draft attachment removed.",
      (client, token, input) => client.removeDraftAttachment(token, input.id, input.attachmentId)),
    outlook("email_rules", "List Outlook inbox rules, their order, enabled state, conditions, exceptions and actions.",
      { cursor }, "low", "Outlook inbox rules listed.", (client, token, input) => client.listRules(token, input.cursor), { rules: true }),
    outlook("email_rule_create", "Create a server-side Outlook rule for future inbox mail. Specify sequence, enabled state, conditions and actions. Conditions {} match all incoming messages.",
      { rule: z.strictObject(outlookRuleFields) }, "high", "Outlook inbox rule created.",
      (client, token, input) => client.createRule(token, input.rule), { rules: true }),
    outlook("email_rule_update", "Update an Outlook inbox rule. Enable or disable it with isEnabled, reorder it with sequence, or replace its conditions, exceptions or actions. Omitted fields stay as they are.",
      { ruleId, patch: rulePatch }, "high", "Outlook inbox rule updated.",
      (client, token, input) => client.updateRule(token, input.ruleId, input.patch), { rules: true }),
    outlook("email_rule_delete", "Delete an Outlook inbox rule permanently.",
      { ruleId }, "high", "Outlook inbox rule deleted.",
      (client, token, input) => client.deleteRule(token, input.ruleId), { rules: true }),
  ];
  if (registry) {
    tools.push(
      outlook("email_attachment_save", "Save an Outlook attachment up to 25 MiB to a new file in the gateway-local active project. Use a project-relative path, normally under .jait/artifacts/.",
        { id, attachmentId, path: projectPath }, "medium", "Outlook attachment saved to the project.",
        async (client, token, input, context) => {
          const fs = await projectFilesystem(registry, context);
          if (!(fs instanceof FileSystemSurface)) throw new Error("Saving Outlook attachments requires a gateway-local project.");
          const { metadata, bytes } = await client.downloadAttachment(token, input.id, input.attachmentId, context.signal);
          await fs.writeNewBinary(input.path, bytes);
          return { path: input.path, name: metadata.name, contentType: metadata.contentType, size: bytes.byteLength };
        }, { mailboxWrite: false }),
      outlook("email_draft_attachment_add", "Attach a project file up to 25 MiB to an unsent Outlook draft. The file is uploaded to your Outlook mailbox for later sending.",
        { id, path: projectPath }, "high", "File attached to the Outlook draft.",
        async (client, token, input, context) => {
          const fs = await projectFilesystem(registry, context);
          const info = await fs.statFile(input.path);
          if (info.isDirectory || info.size > OUTLOOK_ATTACHMENT_SIZE_LIMIT) throw new Error("Choose a project file up to 25 MiB.");
          return client.addDraftAttachment(token, input.id, basename(input.path.replace(/\\/g, "/")), await fs.readBinary(input.path), context.signal);
        }),
    );
  }
  return tools;
}
