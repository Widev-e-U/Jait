import { androidNotificationContent, type ChatNotificationState, type NotificationContext } from "@jait/shared";
import { and, eq } from "drizzle-orm";
import { SignJWT, importPKCS8 } from "jose";
import type { JaitDB } from "../db/index.js";
import { mobilePushRegistrations } from "../db/schema.js";
import type { AttentionCleared, AttentionItem } from "./attention.js";

interface FirebaseServiceAccount {
  project_id: string;
  client_email: string;
  private_key: string;
}

export interface PushRegistration {
  deviceId: string;
  userId: string;
  token: string;
}

/**
 * Devices that still need an attention item revoked. The device that resolved
 * the request already tore its own notification down locally, so re-sending to
 * it would race that teardown and can resurrect a dismissed card.
 */
export function attentionRevokeTargets(
  registrations: PushRegistration[],
  resolvedBy: string | null,
): PushRegistration[] {
  return registrations.filter((registration) => registration.deviceId !== resolvedBy);
}

export class MobilePushService {
  private accessToken: { value: string; expiresAt: number } | null = null;

  constructor(
    private readonly db: JaitDB,
    private readonly serviceAccount: FirebaseServiceAccount | null,
    private readonly fetchImpl: typeof fetch = fetch,
  ) {}

  static fromEnvironment(db: JaitDB): MobilePushService {
    const raw = process.env["JAIT_FIREBASE_SERVICE_ACCOUNT_JSON"]?.trim();
    if (!raw) return new MobilePushService(db, null);
    try {
      const account = JSON.parse(raw) as FirebaseServiceAccount;
      if (!account.project_id || !account.client_email || !account.private_key) throw new Error("missing fields");
      return new MobilePushService(db, account);
    } catch (error) {
      console.warn("[mobile-push] JAIT_FIREBASE_SERVICE_ACCOUNT_JSON is invalid; push disabled", error);
      return new MobilePushService(db, null);
    }
  }

  register(deviceId: string, userId: string, token: string): PushRegistration {
    const now = new Date().toISOString();
    this.db.delete(mobilePushRegistrations).where(eq(mobilePushRegistrations.token, token)).run();
    this.db.insert(mobilePushRegistrations).values({
      deviceId, userId, token, platform: "android", enabled: 1,
      createdAt: now, updatedAt: now, lastSeenAt: now,
    }).onConflictDoUpdate({
      target: mobilePushRegistrations.deviceId,
      set: { userId, token, enabled: 1, updatedAt: now, lastSeenAt: now },
    }).run();
    return { deviceId, userId, token };
  }

  unregister(deviceId: string, userId: string): boolean {
    const result = this.db.delete(mobilePushRegistrations).where(and(
      eq(mobilePushRegistrations.deviceId, deviceId),
      eq(mobilePushRegistrations.userId, userId),
    )).run();
    return result.changes > 0;
  }

  list(userId: string): PushRegistration[] {
    return this.db.select().from(mobilePushRegistrations).where(and(
      eq(mobilePushRegistrations.userId, userId),
      eq(mobilePushRegistrations.enabled, 1),
    )).all().map((row) => ({ deviceId: row.deviceId, userId: row.userId, token: row.token }));
  }

  async scheduleAlarm(userId: string, alarm: { id: string; at: number; title: string; body: string }): Promise<number> {
    if (!this.serviceAccount) return 0;
    const targets = this.list(userId);
    await Promise.all(targets.map((entry) => this.sendAlarm(entry, alarm)));
    return targets.length;
  }

  /**
   * Deliver an attention item as a high-priority data message. The device uses
   * `key` as its notification id so the matching `attention.cleared` push can
   * cancel the exact same notification (and its Wear mirror) later.
   */
  async sendAttention(item: AttentionItem): Promise<void> {
    if (!this.serviceAccount || !item.userId) return;
    // Questions have no deadline; do not manufacture one for their notification.
    const ttl = item.expiresAt === null
      ? undefined
      : `${Math.max(0, Math.floor((Date.parse(item.expiresAt) - Date.now()) / 1000))}s`;
    await Promise.all(this.list(item.userId).map((registration) => this.sendData(
      registration,
      { type: "attention.raised", key: item.key, item: JSON.stringify(item) },
      ttl,
    )));
  }

  /**
   * Revoke an attention item on every device except the one that resolved it —
   * that device already dismissed its own notification locally, and re-sending
   * would race its UI teardown.
   */
  async sendAttentionCleared(event: AttentionCleared): Promise<void> {
    if (!this.serviceAccount || !event.userId) return;
    const targets = attentionRevokeTargets(this.list(event.userId), event.resolvedBy);
    await Promise.all(targets.map((registration) => this.sendData(
      registration,
      {
        type: "attention.cleared",
        key: event.key,
        kind: event.kind,
        requestId: event.requestId,
        reason: event.reason,
      },
      "60s",
    )));
  }

  /**
   * Tell the chat owner's devices that an agent turn finished. Best effort:
   * one stale registration failing must not suppress the toast on healthy
   * devices, and devices owned by other users never receive it.
   */
  async sendChatCompleted(userId: string, notification: { id: string; title: string; body: string; roomId?: string; eventId?: string; imageAvailable?: boolean; timestamp?: number; groupSender?: string; groupSenderId?: string } & NotificationContext): Promise<number> {
    if (!this.serviceAccount) return 0;
    const content = androidNotificationContent(notification);
    const targets = this.list(userId);
    await Promise.all(targets.map(async (registration) => {
      try {
        await this.sendData(registration, {
          type: "chat.completed",
          ...(notification.synchronized ? { synchronized: "true" } : {}),
          id: notification.id,
          ...content,
          ...(notification.link ? { link: notification.link } : {}),
          ...(notification.replaceId ? { replaceId: notification.replaceId } : {}),
          ...(notification.sessionId ? { sessionId: notification.sessionId } : {}),
          // Android resolves the avatar name against the packaged profile artwork.
          ...(notification.agentId ? { agentId: notification.agentId } : {}),
          ...(notification.agentName ? { agentName: notification.agentName } : {}),
          ...(notification.agentRole ? { agentRole: notification.agentRole } : {}),
          ...(notification.agentAvatar ? { agentAvatar: notification.agentAvatar } : {}),
          ...(notification.roomId ? { roomId: notification.roomId } : {}),
          ...(notification.eventId ? { eventId: notification.eventId } : {}),
          ...(notification.imageAvailable ? { imageAvailable: "true" } : {}),
          ...(notification.groupSender ? { groupSender: notification.groupSender } : {}),
          ...(notification.groupSenderId ? { groupSenderId: notification.groupSenderId } : {}),
          ...(notification.timestamp ? { timestamp: String(notification.timestamp) } : {}),
        }, "3600s");
      } catch (error) {
        console.warn("[mobile-push] chat completion push failed for", registration.deviceId, error);
      }
    }));
    return targets.length;
  }

  /**
   * Alert the owner's phones about a new chat message, even when the app is
   * asleep. Reuses the completion payload so the installed app shows it as-is;
   * `replaceId` collapses a burst from one room into a single card.
   */
  async sendMessengerMessage(
    userId: string,
    message: { roomId: string; eventId: string; title: string; body: string; image?: boolean; timestamp?: number; groupSender?: string; groupSenderId?: string },
  ): Promise<number> {
    return this.sendChatCompleted(userId, {
      id: `matrix-message:${message.eventId}`,
      replaceId: `matrix-room:${message.roomId}`,
      title: message.title,
      body: message.body,
      roomId: message.roomId,
      eventId: message.eventId,
      imageAvailable: !!message.image,
      timestamp: message.timestamp,
      groupSender: message.groupSender,
      groupSenderId: message.groupSenderId,
      link: `/messenger?roomId=${encodeURIComponent(message.roomId)}`,
    });
  }

  /** WebSockets carry reads live; data push also reaches a sleeping Android app. */
  async sendChatNotificationRead(userId: string, state: ChatNotificationState): Promise<void> {
    if (!this.serviceAccount) return;
    await Promise.all(this.list(userId).map(async (registration) => {
      try {
        await this.sendData(registration, {
          type: "chat.notification-read", id: state.id,
          sessionId: state.sessionId, replaceId: state.replaceId,
        }, "3600s");
      } catch (error) {
        console.warn("[mobile-push] chat read push failed for", registration.deviceId, error);
      }
    }));
  }

  private async sendData(
    registration: PushRegistration,
    data: Record<string, string>,
    ttl?: string,
  ): Promise<void> {
    const account = this.serviceAccount;
    if (!account) return;
    const accessToken = await this.getAccessToken(account);
    const response = await this.fetchImpl(`https://fcm.googleapis.com/v1/projects/${encodeURIComponent(account.project_id)}/messages:send`, {
      method: "POST",
      headers: { Authorization: `Bearer ${accessToken}`, "Content-Type": "application/json" },
      body: JSON.stringify({
        message: { token: registration.token, data, android: { priority: "high", ttl } },
      }),
    });
    if (!response.ok) {
      const body = await response.text();
      // A malformed or oversized message can also produce INVALID_ARGUMENT.
      // Only remove the exact token FCM reported as no longer registered.
      if (response.status === 404 && isUnregisteredToken(body)) {
        this.db.delete(mobilePushRegistrations).where(and(
          eq(mobilePushRegistrations.deviceId, registration.deviceId),
          eq(mobilePushRegistrations.userId, registration.userId),
          eq(mobilePushRegistrations.token, registration.token),
        )).run();
      }
      throw new Error(`FCM send failed (${response.status}): ${body.slice(0, 300)}`);
    }
  }

  private async sendAlarm(registration: PushRegistration, alarm: { id: string; at: number; title: string; body: string }): Promise<void> {
    const account = this.serviceAccount;
    if (!account) return;
    const accessToken = await this.getAccessToken(account);
    const url = "https://fcm.googleapis.com/v1/projects/" + encodeURIComponent(account.project_id) + "/messages:send";
    const response = await this.fetchImpl(url, {
      method: "POST",
      headers: { Authorization: "Bearer " + accessToken, "Content-Type": "application/json" },
      body: JSON.stringify({ message: { token: registration.token, data: {
        type: "alarm.schedule", id: alarm.id, at: String(alarm.at), title: alarm.title, body: alarm.body,
      }, android: { priority: "high", ttl: "86400s" } } }),
    });
    if (!response.ok) throw new Error("FCM alarm send failed (" + response.status + ")");
  }

  private async getAccessToken(account: FirebaseServiceAccount): Promise<string> {
    if (this.accessToken && this.accessToken.expiresAt > Date.now() + 60_000) return this.accessToken.value;
    const now = Math.floor(Date.now() / 1000);
    const key = await importPKCS8(account.private_key, "RS256");
    const assertion = await new SignJWT({ scope: "https://www.googleapis.com/auth/firebase.messaging" })
      .setProtectedHeader({ alg: "RS256", typ: "JWT" })
      .setIssuer(account.client_email)
      .setSubject(account.client_email)
      .setAudience("https://oauth2.googleapis.com/token")
      .setIssuedAt(now)
      .setExpirationTime(now + 3600)
      .sign(key);
    const response = await this.fetchImpl("https://oauth2.googleapis.com/token", {
      method: "POST",
      headers: { "Content-Type": "application/x-www-form-urlencoded" },
      body: new URLSearchParams({ grant_type: "urn:ietf:params:oauth:grant-type:jwt-bearer", assertion }),
    });
    if (!response.ok) throw new Error(`Firebase OAuth failed (${response.status})`);
    const result = await response.json() as { access_token: string; expires_in?: number };
    this.accessToken = { value: result.access_token, expiresAt: Date.now() + (result.expires_in ?? 3600) * 1000 };
    return result.access_token;
  }
}

function isUnregisteredToken(body: string): boolean {
  try {
    const details: unknown = JSON.parse(body)?.error?.details;
    return Array.isArray(details) && details.some(detail =>
      detail?.["@type"] === "type.googleapis.com/google.firebase.fcm.v1.FcmError"
      && detail.errorCode === "UNREGISTERED");
  } catch {
    return false;
  }
}
