import type { ChannelManager } from "../channels/manager.js";
import { extractBotToken } from "../channels/telegram/connector.js";
import type { ChannelConfig } from "../channels/types.js";
import { emailAccountSettingsSchema } from "../services/email/connection.js";
import { jaitDestinationHref, withJaitDestination } from "@jait/shared";
import type { EmailService } from "../services/email/index.js";
import type { UserSecretService } from "../services/user-secrets.js";
import type { ToolPropertySchema, ToolResult } from "./contracts.js";

type AccountSettings = Pick<EmailService, "listAccounts" | "getAccount" | "updateAccount">;
type ChannelSettings = Pick<ChannelManager, "get" | "list" | "setConfig">;

export interface SettingsIntegrations {
  email?: AccountSettings;
  meetingSecrets?: UserSecretService;
  getChannels?: () => ChannelSettings | undefined;
}

const ID = { type: "string", minLength: 1, maxLength: 128 } as const;
const TEXT = { type: "string", maxLength: 4096 } as const;
const BOOLEAN = { type: "boolean" } as const;
const STRINGS = { type: "array", items: TEXT, maxItems: 200 } as const;
export const EMAIL_SETTINGS: ToolPropertySchema = {
  type: "object", required: ["id"],
  description: "Update an existing email account's display name or signature.",
  properties: { id: ID, displayName: { type: "string", maxLength: 200 }, signature: { type: "string", maxLength: 10_000 }, signatureEnabled: BOOLEAN },
};
export const CHANNEL_SETTINGS: ToolPropertySchema = {
  type: "object", required: ["id"],
  description: "Patch one gateway channel's saved settings. Requires the gateway owner. Set credential to prompt privately or clear it.",
  properties: {
    id: ID, enabled: BOOLEAN, allowedSenders: STRINGS, respondToAll: BOOLEAN, tools: STRINGS,
    autoApprove: BOOLEAN, progress: BOOLEAN, notifications: BOOLEAN, model: TEXT, modelProvider: TEXT,
    fallbackModel: TEXT, fallbackModelProvider: TEXT, timeZone: TEXT,
    credential: { type: "string", enum: ["prompt", "clear"] },
  },
};

export function channelSnapshots(channels: ChannelSettings | undefined) {
  return channels?.list().map(({ id, label, status, config: { token, ...config } }) => ({
    id, label, status, config, hasCredential: !!token,
  }));
}

function isSettingsPatch(input: unknown, schema: ToolPropertySchema): input is { id: string } & Record<string, unknown> {
  return !!input && typeof input === "object" && !Array.isArray(input) && Object.keys(input).length > 1 &&
    Object.entries(input).every(([key, value]) => value != null && Object.hasOwn(schema.properties!, key));
}

export function updateEmailSettings(email: AccountSettings | undefined, userId: string, input: unknown): ToolResult {
  if (!email) return { ok: false, message: "Email settings are unavailable." };
  if (!isSettingsPatch(input, EMAIL_SETTINGS)) return { ok: false, message: "Provide supported email account settings." };
  const { id, ...patch } = input;
  const parsed = emailAccountSettingsSchema.safeParse(patch);
  if (!parsed.success) return { ok: false, message: "Invalid email account settings." };
  if (!email.getAccount(userId, id)) return { ok: false, message: "Email account not found." };
  email.updateAccount(userId, id, parsed.data);
  const signatureChanged = parsed.data.signature !== undefined || parsed.data.signatureEnabled !== undefined;
  const destination = signatureChanged ? "email.signature" : "email.account";
  const parameters = { accountId: id };
  const href = jaitDestinationHref(destination, parameters) ?? "/settings?tab=email";
  const data = withJaitDestination({ id, changed: Object.keys(patch), href }, destination, parameters,
    signatureChanged ? "View updated signature" : "View updated email account");
  return { ok: true, message: "Saved email settings", data, changeFields: Object.keys(parsed.data) };
}

export async function updateChannelSettings(
  channels: ChannelSettings | undefined, input: unknown, askSecret: () => Promise<string | undefined>, signal?: AbortSignal,
): Promise<ToolResult> {
  if (!channels) return { ok: false, message: "Channel settings are unavailable." };
  if (!isSettingsPatch(input, CHANNEL_SETTINGS)) return { ok: false, message: "Provide supported channel settings." };
  const { id, credential, ...patch } = input;
  if (!channels.get(id)) return { ok: false, message: "Channel not found." };
  const update: Partial<ChannelConfig> = patch;
  if (credential === "prompt") {
    const value = await askSecret();
    if (!value) return { ok: false, message: "No channel credential was saved." };
    if (!channels.get(id)) return { ok: false, message: "Channel not found." };
    update.token = extractBotToken(value) ?? value.trim();
  } else if (credential === "clear") {
    update.token = "";
  }
  if (signal?.aborted) return { ok: false, message: "Cancelled" };
  channels.setConfig(id, update);
  const parameters = { channelId: id };
  const href = jaitDestinationHref("settings.channel", parameters) ?? "/settings?tab=channels";
  return { ok: true, message: "Saved channel settings", changeFields: Object.keys(patch).concat(credential ? ["credential"] : []),
    data: withJaitDestination({ id, changed: Object.keys(update), href }, "settings.channel", parameters, "View updated channel") };
}
