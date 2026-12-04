import { z } from "zod";

const keywords = z.array(z.string().trim().min(1).max(255)).max(25).optional();
const importance = z.enum(["low", "normal", "high"]);
const recipients = z.array(z.strictObject({
  emailAddress: z.strictObject({ address: z.email(), name: z.string().max(255).optional() }),
})).max(25).optional();
const optionalBoolean = z.boolean().optional();

export const outlookRulePredicates = z.strictObject({
  bodyContains: keywords,
  bodyOrSubjectContains: keywords,
  categories: keywords,
  fromAddresses: recipients,
  hasAttachments: optionalBoolean,
  headerContains: keywords,
  importance: importance.optional(),
  isApprovalRequest: optionalBoolean,
  isAutomaticForward: optionalBoolean,
  isAutomaticReply: optionalBoolean,
  isEncrypted: optionalBoolean,
  isMeetingRequest: optionalBoolean,
  isMeetingResponse: optionalBoolean,
  isNonDeliveryReport: optionalBoolean,
  isPermissionControlled: optionalBoolean,
  isReadReceipt: optionalBoolean,
  isSigned: optionalBoolean,
  isVoicemail: optionalBoolean,
  messageActionFlag: z.enum([
    "any", "call", "doNotForward", "followUp", "fyi", "forward", "noResponseNecessary",
    "read", "reply", "replyToAll", "review",
  ]).optional(),
  notSentToMe: optionalBoolean,
  recipientContains: keywords,
  senderContains: keywords,
  sensitivity: z.enum(["normal", "personal", "private", "confidential"]).optional(),
  sentCcMe: optionalBoolean,
  sentOnlyToMe: optionalBoolean,
  sentToAddresses: recipients,
  sentToMe: optionalBoolean,
  sentToOrCcMe: optionalBoolean,
  subjectContains: keywords,
  withinSizeRange: z.strictObject({
    minimumSize: z.int32().nonnegative().optional(),
    maximumSize: z.int32().nonnegative().optional(),
  }).refine(({ minimumSize, maximumSize }) =>
    (minimumSize !== undefined || maximumSize !== undefined) &&
    (minimumSize === undefined || maximumSize === undefined || minimumSize <= maximumSize),
  "Provide valid message-size bounds in kilobytes.").optional(),
});

export const outlookRuleActions = z.strictObject({
  assignCategories: keywords,
  copyToFolder: z.string().min(1).max(2048).optional().describe("Destination folder ID."),
  delete: optionalBoolean.describe("Move matching messages to Deleted Items."),
  forwardAsAttachmentTo: recipients,
  forwardTo: recipients,
  markAsRead: optionalBoolean,
  markImportance: importance.optional(),
  moveToFolder: z.string().min(1).max(2048).optional().describe("Destination folder ID."),
  permanentDelete: optionalBoolean.describe("Permanently delete matching messages."),
  redirectTo: recipients,
  stopProcessingRules: optionalBoolean,
}).refine((actions) => Object.values(actions).some((value) => Array.isArray(value) ? value.length > 0 : Boolean(value)),
  "Specify at least one action for incoming messages.");

export const outlookRuleFields = {
  displayName: z.string().trim().min(1).max(255),
  sequence: z.int32().min(1).describe("Position in Outlook's inbox rule order, starting at 1."),
  isEnabled: z.boolean(),
  conditions: outlookRulePredicates.describe("Replacement conditions. An empty object matches all incoming messages."),
  exceptions: outlookRulePredicates.optional().describe("Replacement exceptions. Use an empty object to clear them."),
  actions: outlookRuleActions.describe("Replacement actions for matching incoming messages."),
};
