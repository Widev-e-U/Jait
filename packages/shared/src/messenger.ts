import { z } from "zod";

const roomId = z.string().min(3).max(512).startsWith("!");
const limit = z.number().int().min(1).max(50).default(20);
export const messengerCommandSchema = z.discriminatedUnion("action", [
  z.object({ action: z.literal("status") }).strict(),
  z.object({ action: z.literal("recover") }).strict(),
  z.object({ action: z.literal("rooms"), query: z.string().max(200).default(""), service: z.string().max(100).optional(), limit }).strict(),
  z.object({ action: z.literal("messages"), roomId, limit, earlier: z.boolean().default(false), attachmentsOnly: z.boolean().default(false) }).strict(),
  z.object({ action: z.literal("attachment"), roomId, eventId: z.string().min(1).max(512) }).strict(),
  z.object({ action: z.literal("search"), query: z.string().trim().min(1).max(200), roomId: roomId.optional(), limit }).strict(),
  z.object({ action: z.literal("send"), roomId, text: z.string().min(1).max(10_000).refine(text => !!text.trim()) }).strict(),
  z.object({ action: z.literal("open"), userId: z.string().max(512).regex(/^@[^:\s]+:[^\s]+$/) }).strict(),
]);
export type MessengerCommand = z.infer<typeof messengerCommandSchema>;
export interface MessengerRequest {
  requestId: string;
  expiresAt: number;
  command: MessengerCommand;
}
export interface MessengerToolResponse {
  ok: boolean;
  message: string;
  data?: unknown;
}

/** Connection setup links never contain credentials. They do not sign in. */
export function messengerConnectionLink(homeserver: string, username?: string): string {
  const url = new URL(homeserver);
  if (url.username || url.password || url.search || url.hash
      || !(url.protocol === "https:" || (url.protocol === "http:" && ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname)))) {
    throw new Error("Use HTTPS for Matrix, or HTTP on loopback. Do not include credentials or URL parameters.");
  }
  const params = new URLSearchParams({ homeserver: url.toString().replace(/\/$/, "") });
  if (username) params.set("username", username);
  return "/messenger?" + params;
}

export interface MessengerSession {
  homeserver: string
  userId: string
  deviceId: string
  accessToken: string
  cryptoStore: string
}

export interface MessengerReadReceipt {
  userId: string
  name: string
  timestamp: number | null
  /** False means this is a later read watermark, not the exact first-read time. */
  exact: boolean
}

/**
 * Matrix presence of a single user. `unknown` means the homeserver exposes no
 * presence for that user, which is the normal case for bridged contacts.
 */
export type MessengerPresence = 'online' | 'unavailable' | 'offline' | 'unknown'

/** The single other participant of a direct Matrix conversation. */
export interface MessengerRoomPeer {
  userId: string
  name: string
  /** Matrix `mxc://` avatar, resolved through the gateway media route. */
  avatarUrl?: string
  presence: MessengerPresence
  /** Milliseconds since the peer was last active, when the homeserver reports it. */
  lastActiveAgo?: number
}

export interface MessengerMentionMember { userId: string; name: string }

export const messengerMentionPartsSchema = z.array(z.object({
  text: z.string().min(1).max(10_000),
  userId: z.string().min(1).max(512).optional(),
}).strict()).min(1).max(101)

export type MessengerMentionPart = z.infer<typeof messengerMentionPartsSchema>[number]

export function formatMessengerMentions(parts: readonly MessengerMentionPart[]) {
  const escape = (text: string) => text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;')
  const userIds = new Set<string>()
  const html = parts.map(({ text, userId }) => {
    const label = escape(text).replace(/\n/g, '<br>')
    if (!userId) return label
    userIds.add(userId)
    return `<a href="https://matrix.to/#/${encodeURIComponent(userId)}">${label}</a>`
  }).join('')
  return { format: 'org.matrix.custom.html', formatted_body: html, 'm.mentions': { user_ids: [...userIds] } }
}

export interface MessengerMessage {
  id: string
  sender: string
  /** Stable Matrix user ID, when available, for distinguishing contacts with the same name. */
  senderId?: string
  /** Matrix media URL for the sender’s profile photo. */
  senderAvatarUrl?: string
  /** Presence reported by the homeserver for this sender. */
  senderPresence?: MessengerPresence
  body: string
  /** `body` rebuilt with Markdown links when the sender's rich text carried link targets. */
  linkedBody?: string
  /** Matrix custom HTML, converted to safe links by the Messenger renderer. */
  formattedBody?: string
  timestamp: number
  own: boolean
  encrypted: boolean
  unableToDecrypt: boolean
  pending: boolean
  failed: boolean
  edited?: boolean
  /** Matrix thread root, even when the root has not been loaded yet. */
  threadRootId?: string
  /** The message this one answers, when it is loaded. */
  replyTo?: { id: string; sender: string; body: string }
  reactions?: { key: string; count: number; own: boolean; senders: string[] }[]
  readBy?: MessengerReadReceipt[]
  /** Status reported by the room's bridge; delivery requires an explicit recipient acknowledgement. */
  bridgeStatus?: 'pending' | 'sent' | 'delivered' | 'failed'
  attachment?: {
    url: string
    name: string
    mime: string
    image: boolean
    size?: number
    file?: Record<string, unknown>
  }
}

/**
 * The single delivery indicator used across Jait (messenger chats, the chat list
 * and LLM chats): one check = sent, two grey checks = received, two blue = read.
 */
export type DeliveryState = 'sending' | 'sent' | 'received' | 'read' | 'failed'

const DELIVERY_RANK: Record<DeliveryState, number> = { failed: -1, sending: 0, sent: 1, received: 2, read: 3 }

/** Whether `next` is further along than `current`; a failure never advances. */
export function deliveryAdvances(current: DeliveryState | undefined, next: DeliveryState): boolean {
  if (next === 'failed') return false
  return current === undefined || DELIVERY_RANK[next] > DELIVERY_RANK[current]
}

/** Delivery state of one of the user's own messenger messages. */
export function messengerDeliveryState(message: Pick<MessengerMessage, 'pending' | 'failed' | 'readBy' | 'bridgeStatus'>): DeliveryState {
  if (message.failed || message.bridgeStatus === 'failed') return 'failed'
  if (message.pending) return 'sending'
  if (message.readBy?.length) return 'read'
  if (message.bridgeStatus === 'delivered') return 'received'
  if (message.bridgeStatus === 'pending') return 'sending'
  return 'sent'
}

/** Detect the pseudo-room used by the WhatsApp bridge for status updates. */
export function isStatusRoom(room: { name?: string | null; topic?: string | null }): boolean {
  return /status broadcast/i.test(String(room.name ?? '')) || /status updates from your contacts/i.test(String(room.topic ?? ''))
}

/** Beyond plain chats: WhatsApp stories, and team-platform hubs (spaces) with their channels. */
export type MessengerRoomKind = 'chat' | 'status' | 'team' | 'channel'

export interface MessengerRoom {
  id: string
  name: string
  service: string
  network: string
  unread: number
  markedUnread?: boolean
  /** Reactions from other people on the user's own messages; a rise means someone just reacted. */
  reactionsToMe?: number
  /** Newest reaction to one of the user's messages: the emoji, that message's text and the room's newest message id. */
  latestReaction?: { emoji: string; messageBody: string; latestEventId?: string }
  /** Hidden from the chat list; synced through Matrix room account data. */
  hidden?: boolean
  membership: string
  encrypted: boolean
  timestamp: number
  preview: string
  /** Event ID of the latest message, for notification deduplication. */
  latestEventId?: string
  /** Display metadata for the latest attachment, without a media URL or keys. */
  latestAttachment?: { name: string; image: boolean }
  /** Sender of the latest message, for notification display. */
  latestSender?: string
  latestSenderId?: string
  /** Avatar of the latest message sender (`mxc://`). */
  latestSenderAvatarUrl?: string
  /** WhatsApp status broadcasts have no real timeline; they get a dedicated read-only view. */
  status?: boolean
  /** Structural shape of the room. Absent means a plain chat. */
  kind?: MessengerRoomKind
  /** Team/workspace this room belongs to (Slack workspace, Teams team, Discord guild). */
  team?: string
  /** Room topic, surfaced on channel headers. */
  topic?: string
  /** Room avatar, or the counterpart's avatar for direct chats (`mxc://`). */
  avatarUrl?: string
  /** Set for direct conversations with exactly one other participant. */
  peer?: MessengerRoomPeer
  /** Delivery state of the room's newest message when the user sent it; absent when someone else did. */
  latestDelivery?: DeliveryState
  /** Names of other people currently typing in this room. */
  typing?: string[]
}

export interface MessengerSnapshot {
  status: 'disconnected' | 'connecting' | 'syncing' | 'ready' | 'reconnecting' | 'error'
  error: string | null
  session: Pick<MessengerSession, 'homeserver' | 'userId' | 'deviceId'> | null
  rooms: MessengerRoom[]
  selectedRoomId: string | null
  mentionMembers?: MessengerMentionMember[]
  messages: MessengerMessage[]
  hasEarlier?: boolean
  historyLimited?: boolean
  notifications: boolean
  assistantAccess: boolean
  /** False until the gateway has answered once; an empty session before then is unknown, not disconnected. */
  loaded?: boolean
  /** Names of other people currently typing in the selected room. */
  typing?: string[]
}

export function messengerAttachmentNotificationText(text: string, attachment: { name: string; image: boolean }): string {
  const caption = text.trim()
  const name = attachment.name.trim()
  if (attachment.image) return caption && caption !== name ? caption : 'Photo'
  if (!name) return caption || 'Attachment'
  return caption && caption !== name ? `${name} · ${caption}` : name
}

/**
 * Bound message previews across desktop and push notifications. The cut has no
 * ellipsis: Android wraps the text itself when the notification is expanded. The
 * cap keeps the FCM data payload (4 KB limit) well under its size even for
 * multi-byte text: 500 code points is at most 2000 UTF-8 bytes.
 */
export function messengerNotificationPreview(text: string, limit = 500): string {
  return Array.from(text.replace(/\s+/g, ' ').trim()).slice(0, Math.max(0, limit)).join('')
}
