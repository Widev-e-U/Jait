import {
  JAIT_BACKENDS, JAIT_PAGES, parseJaitRenderedLink, normalizeJaitBackendBaseUrl, parseJaitBackendInstances, serializeJaitBackendInstances,
  type JaitBackendInstanceConfig,
} from "@jait/shared";
import { z } from "zod";
import { meetingSettingsSchema, meetingSetup, obsidianTokenSchema, patchMeetingConfiguration, readMeetingConfiguration } from "../meetings/configuration.js";
import { meetingEndpoint } from "../meetings/endpoints.js";
import type { SecretInputService } from "../services/secret-input.js";
import { CHAT_STREAMING_ACTION_VALUES, REASONING_EFFORT_VALUES, type UserService } from "../services/users.js";
import type { UserSecretService } from "../services/user-secrets.js";
import type { ToolContext, ToolDefinition, ToolParametersSchema, ToolResult } from "./contracts.js";
import { isUtcpToolVisibleToUser, type ToolRegistry } from "./registry.js";
import { CHANNEL_SETTINGS, EMAIL_SETTINGS, channelSnapshots, updateChannelSettings, updateEmailSettings, type SettingsIntegrations } from "./settings-integrations.js";
import { validateToolInput } from "./validate.js";

export const SETTINGS_GET = "settings.get";
export const SETTINGS_UPDATE = "settings.update";

const CONFIG_FIELDS = [
  "ANTHROPIC_BASE_URL", "ANTHROPIC_MODEL", "GEMINI_BASE_URL", "GEMINI_MODEL", "GROK_MODEL",
  "KIMI_BASE_URL", "KIMI_MODEL", "MOONSHOT_BASE_URL", "MOONSHOT_MODEL", "OLLAMA_URL", "OLLAMA_MODEL", "OLLAMA_NUM_CTX",
  "OMNIROUTE_BASE_URL", "OMNIROUTE_MODEL", "OPENAI_BASE_URL", "OPENAI_MODEL", "PERPLEXITY_MODEL", "XAI_BASE_URL",
  "JAIT_MAX_ROUNDS", "SYSTEM_ONE_BASE_URL", "SYSTEM_ONE_MODEL", "SYSTEM_ONE_TIMEOUT_MS",
  "JEV_MODEL", "OPENAI_WEB_SEARCH_MODEL", "OPENAI_REALTIME_MODEL", "OPENAI_REALTIME_VOICE",
  "OPENAI_REALTIME_TRANSCRIBE_MODEL", "OPENAI_REALTIME_TURN_DETECTION", "OPENAI_REALTIME_SEMANTIC_EAGERNESS",
  "STT_PROMPT", "WHISPER_URL", "OPENAI_TRANSCRIBE_MODEL", "HA_URL", "HA_STT_ENTITY",
  "ELEVENLABS_STT_MODEL", "ELEVENLABS_STT_URL", "ELEVENLABS_LANGUAGE_CODE",
];
const CREDENTIAL_FIELDS = [
  "ANTHROPIC_API_KEY", "GEMINI_API_KEY", "MOONSHOT_API_KEY", "OMNIROUTE_API_KEY", "OPENROUTER_API_KEY",
  "OPENAI_API_KEY", "PERPLEXITY_API_KEY", "XAI_API_KEY", "SYSTEM_ONE_API_KEY", "JEV_API_KEY", "BRAVE_API_KEY",
  "HA_TOKEN", "ELEVENLABS_API_KEY", "ARTIFICIAL_ANALYSIS_API_KEY",
];
const BACKEND_INSTANCES_KEY = "JAIT_BACKEND_INSTANCES";
const TEXT = { type: "string", maxLength: 4096 } as const;
const NULLABLE_TEXT = { type: ["string", "null"], maxLength: 4096 };
const MEETING_TEXT = { type: "string", maxLength: 500 } as const;
const meetingPatchSchema = meetingSettingsSchema.omit({ obsidianToken: true }).partial().extend({
  learnMeetingVoices: z.boolean().optional(),
  obsidianCredential: z.enum(["prompt", "clear"]).optional(),
}).strict();
const UPDATE_SCHEMA: ToolParametersSchema = {
  type: "object",
  properties: {
    channel: CHANNEL_SETTINGS,
    emailAccount: EMAIL_SETTINGS,
    meetingRecording: {
      type: "object",
      description: "Patch meeting recording or voice profile settings in a separate call. Requires the gateway owner.",
      properties: {
        parakeetUrl: { ...MEETING_TEXT, description: "Parakeet URL. Changing the endpoint resets training for your own voice profile." },
        nemotronUrl: MEETING_TEXT,
        nemotronModel: MEETING_TEXT,
        obsidianUrl: MEETING_TEXT,
        obsidianVault: MEETING_TEXT,
        dictationVoiceLabel: { type: "string", maxLength: 80, description: "Your own speaker name. An empty string removes your voice profile." },
        learnMeetingVoices: { type: "boolean", description: "Collect profiles for other meeting voices. Enabling requires your own trained voice profile." },
        obsidianCredential: { type: "string", enum: ["prompt", "clear"], description: "Prompt privately for the Obsidian token, or clear it. Use this field on its own." },
      },
    },
    theme: { type: "string", enum: ["system", "light", "dark"] },
    defaultChatRuntimeMode: { type: "string", enum: ["supervised", "full-access"], description: "Set the default access mode for new chats. Requires explicit approval." },
    defaultAgentSandbox: { type: "boolean", description: "Run agent shell commands in the local Docker sandbox container by default. Requires explicit approval." },
    sttProvider: { type: "string", enum: ["whisper", "wyoming", "gpt", "elevenlabs"] },
    chatStreamingAction: { type: "string", enum: [...CHAT_STREAMING_ACTION_VALUES] },
    chatProvider: { ...TEXT, pattern: "\\S" },
    jaitBackend: { type: "string", enum: [...JAIT_BACKENDS] },
    selectedModel: NULLABLE_TEXT,
    reasoningEffort: { type: ["string", "null"], enum: [...REASONING_EFFORT_VALUES] },
    recentModels: { type: "array", items: TEXT, maxItems: 20 },
    projectPickerPath: NULLABLE_TEXT,
    projectPickerNodeId: NULLABLE_TEXT,
    navigationOrder: { type: "array", items: { type: "string", minLength: 1, maxLength: 64 }, maxItems: 50 },
    disabledTools: { type: "array", items: TEXT, description: "Complete replacement list of disabled non-core tools. Use [] to enable all tools." },
    config: {
      type: "object",
      description: "Patch API, agent and voice options by key. Use null to clear a saved override.",
      properties: Object.fromEntries(CONFIG_FIELDS.map(key => [key, NULLABLE_TEXT])),
    },
    backendInstances: {
      type: "array", maxItems: 50,
      description: "Replace the configured Jait backend instances. Private credentials are preserved for an unchanged id, backend type and URL.",
      items: {
        type: "object", required: ["id", "type", "name", "baseUrl"],
        properties: {
          id: { type: "string", pattern: "^[a-zA-Z0-9._-]{1,128}$" },
          type: { type: "string", enum: [...JAIT_BACKENDS] },
          name: { ...TEXT, pattern: "\\S" }, baseUrl: { ...TEXT, pattern: "\\S" }, model: TEXT,
          numCtx: { type: "integer", description: "Ollama context window. Minimum 2048." },
        },
      },
    },
    backendCredential: {
      type: "string", maxLength: 128, description: "Backend instance ID. Prompt the user privately for this backend's API key. Use this field on its own.",
    },
    clearBackendCredential: {
      type: "string", maxLength: 128, description: "Backend instance ID whose saved API key to clear. Use this field on its own.",
    },
    credential: {
      type: "string", enum: CREDENTIAL_FIELDS,
      description: "Prompt the user to enter this credential privately. Never send credential values as arguments. Use this field on its own.",
    },
    clearCredential: { type: "string", enum: CREDENTIAL_FIELDS, description: "Clear this saved credential. Use this field on its own." },
  },
};

function accountSnapshot(users: UserService, userId: string, integrations: SettingsIntegrations) {
  const { apiKeys, userId: _userId, ...settings } = users.getSettings(userId);
  return {
    ...settings,
    config: Object.fromEntries(CONFIG_FIELDS.map(key => [key, publicConfigValue(key, apiKeys[key])])),
    backendInstances: parseJaitBackendInstances(apiKeys[BACKEND_INSTANCES_KEY]).map(({ apiKey, ...backend }) => ({
      ...backend, baseUrl: publicConfigValue("BASE_URL", backend.baseUrl), hasCredential: !!apiKey,
    })),
    configuredCredentials: CREDENTIAL_FIELDS.filter(key => !!apiKeys[key]),
    meetingRecording: users.isOwner(userId) && integrations.meetingSecrets
      ? meetingSetup(readMeetingConfiguration(integrations.meetingSecrets, userId)) : undefined,
    emailAccounts: integrations.email?.listAccounts(userId),
    channels: users.isOwner(userId) ? channelSnapshots(integrations.getChannels?.()) : undefined,
  };
}

function authorizedAccount(users: UserService, context: ToolContext): string | undefined {
  if (context.requestedBy === "mcp-client" && !context.settingsAccess) return undefined;
  return context.userId && users.findById(context.userId) ? context.userId : undefined;
}

function record(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function publicConfigValue(key: string, value: string | undefined): string | null {
  if (!value) return null;
  if (!key.endsWith("_URL")) return value;
  try {
    const url = new URL(normalizeJaitBackendBaseUrl(value));
    return ["http:", "https:"].includes(url.protocol) && !url.username && !url.password && !url.search && !url.hash ? value : null;
  } catch {
    return null;
  }
}

function normalizeBackends(input: JaitBackendInstanceConfig[]): JaitBackendInstanceConfig[] | undefined {
  const ids = new Set<string>();
  const result: JaitBackendInstanceConfig[] = [];
  const fields = UPDATE_SCHEMA.properties.backendInstances!.items!.properties!;
  for (const backend of input) {
    if (!record(backend) || Object.entries(backend).some(([key, value]) => value == null || !Object.hasOwn(fields, key))) return;
    if (ids.has(backend.id) || !publicConfigValue("BASE_URL", backend.baseUrl) ||
      (backend.numCtx !== undefined && (backend.type !== "ollama" || backend.numCtx < 2048))) return;
    const baseUrl = normalizeJaitBackendBaseUrl(backend.baseUrl, backend.type);
    if (!/^https?:\/\//i.test(baseUrl)) return;
    ids.add(backend.id);
    result.push({ ...backend, baseUrl });
  }
  return result;
}

function sameBackend(a: JaitBackendInstanceConfig, b: JaitBackendInstanceConfig): boolean {
  return a.id === b.id && a.type === b.type && a.baseUrl === b.baseUrl;
}

async function askCredential(secrets: SecretInputService, context: ToolContext, userId: string, label: string) {
  return (await secrets.requestSecret({
    sessionId: context.consentSessionId ?? context.sessionId, userId,
    title: `Enter ${label}`, prompt: `Enter the value to save in your Jait account for ${label}.`,
    requestedBy: SETTINGS_UPDATE,
  }))?.trim();
}

async function updateMeetingSettings(
  storage: UserSecretService, userId: string, input: unknown, context: ToolContext, secrets?: SecretInputService,
): Promise<ToolResult> {
  const parsed = meetingPatchSchema.safeParse(input);
  if (!parsed.success || Object.keys(parsed.data).length === 0) {
    return { ok: false, message: "Provide supported meeting settings. Use obsidianCredential to manage the token privately." };
  }
  const { obsidianCredential, ...patch } = parsed.data;
  const previous = readMeetingConfiguration(storage, userId);
  let obsidianToken: string | undefined;
  if (obsidianCredential) {
    if (Object.keys(patch).length) return { ok: false, message: "Update the Obsidian credential in a separate call." };
    if (obsidianCredential === "clear") obsidianToken = "";
    else {
      if (!previous.obsidianUrl) return { ok: false, message: "Save the Obsidian URL before entering the token." };
      if (!secrets) return { ok: false, message: "Private credential entry is unavailable." };
      const token = obsidianTokenSchema.safeParse(await askCredential(secrets, context, userId, `the Obsidian token for ${previous.obsidianUrl}`));
      if (!token.success || !token.data) return { ok: false, message: "No valid Obsidian token was saved." };
      if (readMeetingConfiguration(storage, userId).obsidianUrl !== previous.obsidianUrl) {
        return { ok: false, message: "The Obsidian URL changed while waiting for the token. Review it and try again." };
      }
      obsidianToken = token.data;
    }
  } else if (previous.obsidianToken && patch.obsidianUrl !== undefined && patch.obsidianUrl !== previous.obsidianUrl) {
    // Tool calls must not redirect an existing credential to a different endpoint.
    let sameEndpoint = false;
    try { sameEndpoint = meetingEndpoint(patch.obsidianUrl) === meetingEndpoint(previous.obsidianUrl); } catch { /* Invalid or empty endpoint. */ }
    if (!sameEndpoint) return { ok: false, message: "Clear the saved Obsidian token before changing its endpoint." };
  }
  if (context.signal?.aborted) return { ok: false, message: "Cancelled" };
  const result = patchMeetingConfiguration(storage, userId, { ...patch, ...(obsidianToken === undefined ? {} : { obsidianToken }) });
  if ("error" in result) return { ok: false, message: result.error };
  const voiceChanged = patch.learnMeetingVoices !== undefined || patch.dictationVoiceLabel !== undefined;
  const destination = voiceChanged ? { href: JAIT_PAGES.memory.path, label: "Biometric data in Memory" }
    : { href: `${JAIT_PAGES.settings.path}?tab=api`, label: "Meeting recording settings" };
  const link = parseJaitRenderedLink(destination);
  return { ok: true, message: "Saved meeting settings", data: { meetingRecording: result.setup, destinationLinks: link ? [link] : [] } };
}

type UpdatePatch = Omit<Parameters<UserService["updateSettings"]>[1], "apiKeys">;

export function createSettingsTools(
  users: UserService, registry: ToolRegistry, secrets?: SecretInputService, integrations: SettingsIntegrations = {},
): ToolDefinition[] {
  return [{
    name: SETTINGS_GET,
    displayName: "Read account settings",
    description: "Read the current user's saved Jait preferences, provider/model, API, voice and meeting options, disabled tools, connected email and channel settings, and credential status.",
    category: "gateway", risk: "low", defaultConsentLevel: "none",
    parameters: { type: "object", properties: {} },
    async execute(_input, context) {
      const userId = authorizedAccount(users, context);
      if (!userId) return { ok: false, message: "Settings require an authenticated account or a managed Jait chat." };
      return { ok: true, message: "Saved account settings", data: accountSnapshot(users, userId, integrations) };
    },
  }, {
    name: SETTINGS_UPDATE,
    displayName: "Update account settings",
    description: "Set the current user's Jait preferences, provider/model, disabled tools, API, voice or meeting options, and connected email and channel settings. Requests approval in supervised mode and always for changing the default chat access mode. Credentials are entered privately.",
    category: "gateway", risk: "high", defaultConsentLevel: "dangerous",
    parameters: UPDATE_SCHEMA,
    async execute(input, context) {
      const userId = authorizedAccount(users, context);
      if (!userId) return { ok: false, message: "Settings require an authenticated account or a managed Jait chat." };
      if (!record(input) || !Object.keys(input).length || Object.keys(input).some(key => !Object.hasOwn(UPDATE_SCHEMA.properties, key))) {
        return { ok: false, message: "Provide at least one supported settings field." };
      }
      if (Object.entries(input).some(([key, value]) => value === null && !["selectedModel", "reasoningEffort", "projectPickerPath", "projectPickerNodeId"].includes(key))) {
        return { ok: false, message: "Null is only supported for clearable settings." };
      }
      const validation = validateToolInput(UPDATE_SCHEMA, input);
      if (!validation.valid) return { ok: false, message: "Check the settings fields against the tool schema." };
      if (input.meetingRecording !== undefined) {
        if (Object.keys(input).length !== 1) return { ok: false, message: "Update meeting settings in a separate call." };
        if (!users.isOwner(userId)) return { ok: false, message: "Meeting settings require the gateway owner." };
        if (!integrations.meetingSecrets) return { ok: false, message: "Meeting settings are unavailable." };
        return updateMeetingSettings(integrations.meetingSecrets, userId, input.meetingRecording, context, secrets);
      }
      if (input.channel !== undefined || input.emailAccount !== undefined) {
        if (Object.keys(input).length !== 1) return { ok: false, message: "Update one integration in a separate call." };
        if (input.emailAccount !== undefined) return updateEmailSettings(integrations.email, userId, input.emailAccount);
        if (!users.isOwner(userId)) return { ok: false, message: "Channel settings require the gateway owner." };
        return updateChannelSettings(integrations.getChannels?.(), input.channel, async () =>
          secrets && askCredential(secrets, context, userId, "the channel token"), context.signal);
      }
      const { config, backendInstances, backendCredential, clearBackendCredential, credential, clearCredential, ...patch } = input as UpdatePatch & {
        config?: Record<string, string | null>;
        backendInstances?: JaitBackendInstanceConfig[];
        backendCredential?: string;
        clearBackendCredential?: string;
        credential?: string;
        clearCredential?: string;
      };
      if (config !== undefined && (!record(config) || !Object.keys(config).length || Object.keys(config).some(key => !CONFIG_FIELDS.includes(key)) ||
        Object.entries(config).some(([key, value]) => typeof value === "string" && value.trim() && !publicConfigValue(key, value)))) {
        return { ok: false, message: "Provide supported keys in config. Enter secrets using credential instead." };
      }
      if (patch.disabledTools) {
        const toggleable = new Set(registry.listInfo().filter(tool => tool.tier !== "core" && isUtcpToolVisibleToUser(tool, userId)).map(tool => tool.name));
        if (patch.disabledTools.some(name => !toggleable.has(name))) {
          return { ok: false, message: "The disabledTools list contains an unknown or locked tool." };
        }
        patch.disabledTools = [...new Set(patch.disabledTools)];
      }
      if (patch.navigationOrder) patch.navigationOrder = [...new Set(patch.navigationOrder)];
      if (patch.chatProvider) patch.chatProvider = patch.chatProvider.trim();
      for (const key of ["selectedModel", "projectPickerPath", "projectPickerNodeId"] as const) {
        if (typeof patch[key] === "string") patch[key] = patch[key].trim() || null;
      }
      const credentialAction = credential ?? clearCredential ?? backendCredential ?? clearBackendCredential;
      if (credentialAction !== undefined && (Object.keys(input).length !== 1 || !credentialAction.trim())) {
        return { ok: false, message: "Update one credential at a time." };
      }
      const updates = new Map(Object.entries(config ?? {}));
      const instances = backendInstances && normalizeBackends(backendInstances);
      if (backendInstances && !instances) return { ok: false, message: "Check backend IDs, URLs and options." };
      const backendId = backendCredential ?? clearBackendCredential;
      const backendBefore = backendId ? parseJaitBackendInstances(users.getSettings(userId).apiKeys[BACKEND_INSTANCES_KEY])
        .find(backend => backend.id === backendId) : undefined;
      if (backendId && !backendBefore) return { ok: false, message: "Unknown backend instance." };
      let secret: string | null = null;
      if (credential || backendCredential) {
        if (!secrets) return { ok: false, message: "Private credential entry is unavailable." };
        secret = await askCredential(secrets, context, userId, credential ?? `backend ${backendId}`) || null;
        if (!secret) return { ok: false, message: "No credential was saved." };
      }
      if (credential || clearCredential) updates.set((credential ?? clearCredential)!, secret);
      if (context.signal?.aborted) return { ok: false, message: "Cancelled" };
      // Read after any async user input. Other settings changes made while the prompt was open survive.
      if (updates.size || instances || backendBefore) {
        const apiKeys = users.getSettings(userId).apiKeys;
        const current = parseJaitBackendInstances(apiKeys[BACKEND_INSTANCES_KEY]);
        const selected = backendBefore && current.find(backend => sameBackend(backend, backendBefore));
        if (backendBefore && !selected) return { ok: false, message: "The backend changed while waiting for the credential. Review it and try again." };
        if (selected) {
          if (secret) selected.apiKey = secret;
          else delete selected.apiKey;
          updates.set(BACKEND_INSTANCES_KEY, serializeJaitBackendInstances(current));
        } else if (instances) {
          for (const backend of instances) {
            const apiKey = current.find(saved => sameBackend(saved, backend))?.apiKey;
            if (apiKey) backend.apiKey = apiKey;
          }
          updates.set(BACKEND_INSTANCES_KEY, serializeJaitBackendInstances(instances));
        }
        for (const [key, value] of updates) {
          if (value === null || !value.trim()) delete apiKeys[key];
          else apiKeys[key] = value.trim();
        }
        users.updateSettings(userId, { ...patch, apiKeys });
      } else {
        users.updateSettings(userId, patch);
      }
      const href = JAIT_PAGES.settings.path;
      const link = parseJaitRenderedLink({ href, label: "Account settings" });
      return { ok: true, message: "Saved account settings", data: {
        changed: [...Object.keys(patch), ...updates.keys()], href, destinationLinks: link ? [link] : [],
      } };
    },
  }];
}
