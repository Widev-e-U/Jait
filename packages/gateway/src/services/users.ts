import { and, eq, sql, asc, gt, or, isNull } from "drizzle-orm";
import { createHash, randomBytes, scryptSync, timingSafeEqual } from "node:crypto";
import type { JaitBackend, RuntimeMode } from "@jait/shared/types";
import type { JaitDB } from "../db/connection.js";
import { authOidcIdentities, authPasskeys, accountInvitations, messages, sessions, userSettings, users } from "../db/schema.js";
import { uuidv7 } from "../db/uuidv7.js";

export type ThemeMode = "light" | "dark" | "system";
export type SttProvider = "wyoming" | "whisper" | "gpt" | "elevenlabs";
export type ChatProvider = string;
/** Re-exported from @jait/shared so gateway and web validate the same set. */
export type { JaitBackend };
/** Reasoning effort levels for reasoning-capable models (OpenAI o-series / GPT-5, etc). */
export type ReasoningEffort = "minimal" | "low" | "medium" | "high";

export const REASONING_EFFORT_VALUES = new Set<ReasoningEffort>(["minimal", "low", "medium", "high"]);

/** Composer action while the agent is streaming: steer the run, queue the message, or start a thread. */
export type ChatStreamingAction = "steer" | "queue" | "thread";

export const CHAT_STREAMING_ACTION_VALUES = new Set<ChatStreamingAction>(["steer", "queue", "thread"]);

function normalizeSttProvider(value: string | null | undefined): SttProvider {
  if (value === "gpt") return "gpt";
  if (value === "elevenlabs") return "elevenlabs";
  return value === "wyoming" ? "wyoming" : "whisper";
}

export interface UserRecord {
  id: string;
  username: string;
  createdAt: string;
  updatedAt: string;
}

export interface UserSettingsRecord {
  userId: string;
  theme: ThemeMode;
  apiKeys: Record<string, string>;
  disabledTools: string[];
  sttProvider: SttProvider;
  defaultChatRuntimeMode: RuntimeMode;
  defaultAgentSandbox: boolean;
  chatStreamingAction: ChatStreamingAction;
  chatProvider: ChatProvider;
  jaitBackend: JaitBackend;
  recentModels: string[];
  selectedModel: string | null;
  reasoningEffort: ReasoningEffort | null;
  projectPickerPath: string | null;
  projectPickerNodeId: string | null;
  navigationOrder?: string[];
  modelFavorites?: ModelPinRecord[];
  modelRecents?: ModelRecentRecord[];
  updatedAt: string;
}

const HASH_PREFIX = "scrypt";

function normalizeUsername(username: string): string {
  return username.trim().toLowerCase();
}

function parseApiKeys(raw: string | null): Record<string, string> {
  if (!raw) return {};
  try {
    const parsed = JSON.parse(raw) as unknown;
    if (!parsed || typeof parsed !== "object") return {};
    const out: Record<string, string> = {};
    for (const [key, value] of Object.entries(parsed as Record<string, unknown>)) {
      if (typeof value === "string") out[key] = value;
    }
    return out;
  } catch {
    return {};
  }
}

function parseStringArray(raw: string | null): string[] {
  if (!raw) return [];
  try {
    const parsed = JSON.parse(raw) as unknown;
    if (!Array.isArray(parsed)) return [];
    return parsed.filter((v): v is string => typeof v === "string");
  } catch {
    return [];
  }
}

/**
 * A model the user starred or picked recently in the model picker. Provider is
 * part of the key because the same model id can be served by several providers.
 */
export interface ModelPinRecord {
  provider: string;
  modelId: string;
}

export interface ModelRecentRecord extends ModelPinRecord {
  /** Unix epoch milliseconds of the most recent pick. */
  at: number;
}

const MODEL_PIN_LIMIT = 50;

function parseModelPins<T extends ModelPinRecord>(raw: string | null, withTimestamp: boolean): T[] {
  if (!raw) return [];
  try {
    const parsed = JSON.parse(raw) as unknown;
    if (!Array.isArray(parsed)) return [];
    const out: T[] = [];
    const seen = new Set<string>();
    for (const entry of parsed) {
      if (!entry || typeof entry !== "object") continue;
      const { provider, modelId, at } = entry as Record<string, unknown>;
      if (typeof provider !== "string" || !provider || typeof modelId !== "string" || !modelId) continue;
      const key = `${provider}\u0000${modelId}`;
      if (seen.has(key)) continue;
      seen.add(key);
      out.push({
        provider,
        modelId,
        ...(withTimestamp ? { at: typeof at === "number" && Number.isFinite(at) ? at : 0 } : {}),
      } as T);
      if (out.length >= MODEL_PIN_LIMIT) break;
    }
    return out;
  } catch {
    return [];
  }
}

function hashPassword(password: string): string {
  const salt = randomBytes(16).toString("hex");
  const digest = scryptSync(password, salt, 64).toString("hex");
  return `${HASH_PREFIX}$${salt}$${digest}`;
}

function verifyPasswordHash(password: string, encoded: string): boolean {
  const [prefix, salt, digest] = encoded.split("$");
  if (prefix !== HASH_PREFIX || !salt || !digest) return false;
  // Buffer.from(hex) silently truncates malformed hex, including to zero bytes.
  // Only complete 64-byte digests emitted by hashPassword are valid credentials.
  if (!/^[a-f0-9]{128}$/i.test(digest)) return false;
  const expected = Buffer.from(digest, "hex");
  const actual = scryptSync(password, salt, expected.length);
  if (expected.length !== actual.length) return false;
  return timingSafeEqual(expected, actual);
}

export class UserService {
  constructor(private readonly db: JaitDB) {}

  listPasskeys(userId: string) {
    return this.db.select().from(authPasskeys).where(eq(authPasskeys.userId, userId)).all();
  }

  findPasskey(id: string) {
    return this.db.select().from(authPasskeys).where(eq(authPasskeys.id, id)).get();
  }

  addPasskey(passkey: typeof authPasskeys.$inferInsert): boolean {
    return this.db.insert(authPasskeys).values(passkey).onConflictDoNothing().run().changes === 1;
  }

  updatePasskeyCounter(id: string, previous: number, counter: number): boolean {
    return this.db.update(authPasskeys).set({ counter })
      .where(and(eq(authPasskeys.id, id), eq(authPasskeys.counter, previous))).run().changes === 1;
  }

  removePasskey(userId: string, id: string): boolean {
    return this.db.delete(authPasskeys).where(and(eq(authPasskeys.userId, userId), eq(authPasskeys.id, id))).run().changes === 1;
  }

  findOidcUser(issuer: string, subject: string) {
    const link = this.db.select().from(authOidcIdentities)
      .where(and(eq(authOidcIdentities.issuer, issuer), eq(authOidcIdentities.subject, subject))).get();
    return link ? this.findById(link.userId) : null;
  }

  hasOidcLink(userId: string, issuer: string): boolean {
    return Boolean(this.db.select().from(authOidcIdentities)
      .where(and(eq(authOidcIdentities.issuer, issuer), eq(authOidcIdentities.userId, userId))).get());
  }

  linkOidcUser(userId: string, issuer: string, subject: string): boolean {
    return this.db.insert(authOidcIdentities).values({ userId, issuer, subject })
      .onConflictDoNothing().run().changes === 1;
  }

  unlinkOidcUser(userId: string, issuer: string): void {
    this.db.delete(authOidcIdentities)
      .where(and(eq(authOidcIdentities.issuer, issuer), eq(authOidcIdentities.userId, userId))).run();
  }

  isOwner(userId: string): boolean {
    return this.db.select({ id: users.id }).from(users).orderBy(asc(users.createdAt), asc(users.id)).get()?.id === userId;
  }

  createInvitation(userId: string): string | null {
    if (!this.isOwner(userId)) return null;
    const invitation = randomBytes(24).toString("base64url");
    this.db.insert(accountInvitations).values({
      tokenHash: createHash("sha256").update(invitation).digest("hex"),
      createdBy: userId,
      expiresAt: new Date(Date.now() + 24 * 60 * 60 * 1000).toISOString(),
    }).run();
    return invitation;
  }

  consumeInvitation(invitation: string): boolean {
    const hash = createHash("sha256").update(invitation).digest("hex");
    const consumed = this.db.delete(accountInvitations).where(and(
      eq(accountInvitations.tokenHash, hash), gt(accountInvitations.expiresAt, new Date().toISOString()),
    )).returning().get();
    return Boolean(consumed);
  }

  countUsers(): number {
    const row = this.db.select({ n: sql<number>`count(*)` }).from(users).get();
    return row?.n ?? 0;
  }

  findByUsername(username: string): UserRecord | null {
    const normalized = normalizeUsername(username);
    const row = this.db.select().from(users).where(eq(users.username, normalized)).get();
    if (!row) return null;
    return {
      id: row.id,
      username: row.username,
      createdAt: row.createdAt,
      updatedAt: row.updatedAt,
    };
  }

  findById(id: string): UserRecord | null {
    const row = this.db.select().from(users).where(eq(users.id, id)).get();
    if (!row) return null;
    return {
      id: row.id,
      username: row.username,
      createdAt: row.createdAt,
      updatedAt: row.updatedAt,
    };
  }

  provisionOidcUser(issuer: string, subject: string, preferredUsername: unknown): UserRecord | null {
    return this.db.transaction(tx => {
      const service = new UserService(tx);
      const existing = service.findOidcUser(issuer, subject);
      if (existing) return existing;
      if (!service.countUsers()) return null;

      const prefix = typeof preferredUsername === "string"
        ? preferredUsername.split("@", 1)[0]?.slice(0, 40).replace(/[^a-zA-Z0-9_-]/g, "") ?? ""
        : "";
      const id = uuidv7();
      const user = service.insertUser(`${prefix || "sso"}-${id.slice(-12)}`, "!", id);
      if (service.isOwner(user.id) || !service.linkOidcUser(user.id, issuer, subject)) {
        throw new Error("Could not provision the OIDC account");
      }
      return user;
    }, { behavior: "immediate" });
  }

  createUser(username: string, password: string): UserRecord {
    return this.insertUser(username, hashPassword(password), uuidv7());
  }

  private insertUser(username: string, passwordHash: string, id: string): UserRecord {
    const normalized = normalizeUsername(username);
    const now = new Date().toISOString();
    this.db.insert(users).values({
      id,
      username: normalized,
      passwordHash,
      createdAt: now,
      updatedAt: now,
    }).run();
    this.db.insert(userSettings).values({
      userId: id,
      theme: "system",
      apiKeys: JSON.stringify({}),
      sttProvider: "whisper",
      chatStreamingAction: "steer",
      projectPickerPath: null,
      projectPickerNodeId: null,
      updatedAt: now,
    }).run();
    return this.findById(id)!;
  }

  verifyCredentials(username: string, password: string): UserRecord | null {
    const normalized = normalizeUsername(username);
    const row = this.db.select().from(users).where(eq(users.username, normalized)).get();
    if (!row) return null;
    if (!verifyPasswordHash(password, row.passwordHash)) return null;
    return {
      id: row.id,
      username: row.username,
      createdAt: row.createdAt,
      updatedAt: row.updatedAt,
    };
  }

  getSettings(userId: string): UserSettingsRecord {
    const row = this.db.select().from(userSettings).where(eq(userSettings.userId, userId)).get();
    if (!row) {
      const now = new Date().toISOString();
      this.db.insert(userSettings).values({
        userId,
        theme: "system",
        apiKeys: JSON.stringify({}),
        disabledTools: JSON.stringify([]),
        sttProvider: "whisper",
        chatStreamingAction: "steer",
        chatProvider: "jait",
        jaitBackend: "openai",
        recentModels: JSON.stringify([]),
        selectedModel: null,
        reasoningEffort: null,
        projectPickerPath: null,
        projectPickerNodeId: null,
        updatedAt: now,
      }).run();
      return {
        userId,
        theme: "system",
        apiKeys: {},
        disabledTools: [],
        defaultChatRuntimeMode: "supervised",
        defaultAgentSandbox: false,
        sttProvider: "whisper",
        chatStreamingAction: "steer",
        chatProvider: "jait",
        jaitBackend: "openai",
        recentModels: [],
        selectedModel: null,
        reasoningEffort: null,
        projectPickerPath: null,
        projectPickerNodeId: null,
        updatedAt: now,
      };
    }
    return {
      userId: row.userId,
      theme: (row.theme as ThemeMode) || "system",
      apiKeys: parseApiKeys(row.apiKeys),
      disabledTools: parseStringArray((row as any).disabledTools ?? null),
      sttProvider: normalizeSttProvider(typeof (row as any).sttProvider === "string" ? (row as any).sttProvider : null),
      defaultChatRuntimeMode: row.defaultChatRuntimeMode === "full-access" ? "full-access" : "supervised",
      defaultAgentSandbox: Boolean((row as any).defaultAgentSandbox),
      chatStreamingAction: CHAT_STREAMING_ACTION_VALUES.has((row as any).chatStreamingAction)
        ? (row as any).chatStreamingAction
        : "steer",
      chatProvider: ((row as any).chatProvider as ChatProvider) || "jait",
      jaitBackend: ((row as any).jaitBackend as JaitBackend) || "openai",
      recentModels: parseStringArray((row as any).recentModels ?? null),
      selectedModel: typeof (row as any).selectedModel === "string" ? (row as any).selectedModel : null,
      reasoningEffort: REASONING_EFFORT_VALUES.has((row as any).reasoningEffort) ? (row as any).reasoningEffort : null,
      projectPickerPath: typeof (row as any).projectPickerPath === "string" ? (row as any).projectPickerPath : null,
      projectPickerNodeId: typeof (row as any).projectPickerNodeId === "string" ? (row as any).projectPickerNodeId : null,
      navigationOrder: parseStringArray((row as any).navigationOrder ?? null),
      modelFavorites: parseModelPins<ModelPinRecord>((row as any).modelFavorites ?? null, false),
      modelRecents: parseModelPins<ModelRecentRecord>((row as any).modelRecents ?? null, true),
      updatedAt: row.updatedAt,
    };
  }

  updateSettings(
    userId: string,
    patch: {
      theme?: ThemeMode;
      apiKeys?: Record<string, string>;
      disabledTools?: string[];
      sttProvider?: SttProvider;
      defaultChatRuntimeMode?: RuntimeMode;
      defaultAgentSandbox?: boolean;
      chatStreamingAction?: ChatStreamingAction;
      chatProvider?: ChatProvider;
      jaitBackend?: JaitBackend;
      recentModels?: string[];
      selectedModel?: string | null;
      reasoningEffort?: ReasoningEffort | null;
      projectPickerPath?: string | null;
      projectPickerNodeId?: string | null;
      navigationOrder?: string[];
      modelFavorites?: ModelPinRecord[];
      modelRecents?: ModelRecentRecord[];
    },
  ): UserSettingsRecord {
    const existing = this.getSettings(userId);
    const theme = patch.theme ?? existing.theme;
    const apiKeys = patch.apiKeys ?? existing.apiKeys;
    const disabledTools = patch.disabledTools ?? existing.disabledTools;
    const sttProvider = patch.sttProvider ?? existing.sttProvider;
    const chatStreamingAction = patch.chatStreamingAction ?? existing.chatStreamingAction;
    const chatProvider = patch.chatProvider ?? existing.chatProvider;
    const jaitBackend = patch.jaitBackend ?? existing.jaitBackend;
    const recentModels = patch.recentModels ?? existing.recentModels;
    const selectedModel = patch.selectedModel !== undefined
      ? patch.selectedModel
      : existing.selectedModel;
    const reasoningEffort = patch.reasoningEffort !== undefined
      ? patch.reasoningEffort
      : existing.reasoningEffort;
    const projectPickerPath = patch.projectPickerPath !== undefined
      ? patch.projectPickerPath
      : existing.projectPickerPath;
    const projectPickerNodeId = patch.projectPickerNodeId !== undefined
      ? patch.projectPickerNodeId
      : existing.projectPickerNodeId;
    const navigationOrder = patch.navigationOrder ?? existing.navigationOrder ?? [];
    const modelFavorites = patch.modelFavorites ?? existing.modelFavorites ?? [];
    const modelRecents = patch.modelRecents ?? existing.modelRecents ?? [];
    const now = new Date().toISOString();
    this.db
      .update(userSettings)
      .set({
        theme,
        apiKeys: JSON.stringify(apiKeys),
        disabledTools: JSON.stringify(disabledTools),
        sttProvider,
        defaultChatRuntimeMode: patch.defaultChatRuntimeMode ?? existing.defaultChatRuntimeMode,
        defaultAgentSandbox: (patch.defaultAgentSandbox ?? existing.defaultAgentSandbox) ? 1 : 0,
        chatStreamingAction,
        chatProvider,
        jaitBackend,
        recentModels: JSON.stringify(recentModels),
        selectedModel,
        reasoningEffort,
        projectPickerPath,
        projectPickerNodeId,
        navigationOrder: JSON.stringify(navigationOrder),
        modelFavorites: JSON.stringify(modelFavorites),
        modelRecents: JSON.stringify(modelRecents),
        updatedAt: now,
      } as any)
      .where(eq(userSettings.userId, userId))
      .run();
    return this.getSettings(userId);
  }

  /**
   * The explicit last project/session the user picked in the UI, distinct
   * from session activity (which includes background automation runs).
   */
  getLastSelection(userId: string): { projectId: string | null; sessionId: string | null } {
    const row = this.db.select().from(userSettings).where(eq(userSettings.userId, userId)).get();
    return {
      projectId: typeof (row as any)?.lastSelectedProjectId === "string" ? (row as any).lastSelectedProjectId : null,
      sessionId: typeof (row as any)?.lastSelectedSessionId === "string" ? (row as any).lastSelectedSessionId : null,
    };
  }

  setLastSelection(userId: string, projectId: string | null, sessionId: string | null): void {
    this.getSettings(userId); // ensure a settings row exists
    this.db
      .update(userSettings)
      .set({
        lastSelectedProjectId: projectId,
        lastSelectedSessionId: sessionId,
        lastSelectedAt: new Date().toISOString(),
      } as any)
      .where(eq(userSettings.userId, userId))
      .run();
  }

  bindSessionToUser(userId: string, sessionId: string): boolean {
    // Claim legacy unowned sessions or keep the current owner's binding.
    // Check in the UPDATE so concurrent claims cannot transfer ownership.
    const updated = this.db
      .update(sessions)
      .set({ userId })
      .where(and(
        eq(sessions.id, sessionId),
        or(isNull(sessions.userId), eq(sessions.userId, userId)),
      ))
      .returning({ id: sessions.id })
      .get();
    return Boolean(updated);
  }

  clearArchivedSessions(userId: string): number {
    const archived = this.db
      .select({ id: sessions.id })
      .from(sessions)
      .where(and(eq(sessions.userId, userId), eq(sessions.status, "archived")))
      .all();
    if (archived.length === 0) return 0;

    const ids = archived.map((row) => row.id);
    for (const id of ids) {
      this.db.delete(messages).where(eq(messages.sessionId, id)).run();
      this.db.delete(sessions).where(and(eq(sessions.id, id), eq(sessions.userId, userId))).run();
    }
    return ids.length;
  }
}
