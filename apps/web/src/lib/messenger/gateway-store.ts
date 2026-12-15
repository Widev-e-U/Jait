import { Capacitor } from '@capacitor/core';
import { formatMessengerMentions, messengerAttachmentNotificationText, messengerNotificationPreview } from '@jait/shared';
import type { MessengerStoreApi, MessengerLogin } from './store';
import { subscribeGatewayEvents } from '@/lib/gateway-events';
import { getApiUrl } from '@/lib/gateway-url';
import { getAuthToken } from '@/lib/auth-token';
import { getNotifications } from '@/lib/notification-center';
import { revokeSystemNotification, triggerSystemNotification } from '@/lib/system-notifications';
import { messengerReadLink } from './notification-actions';
import type { MessengerSnapshot, MessengerMessage, MessengerRoom } from './model';
import { splitMentions } from './mentions';
import { cachedBlob, clearBlobCache } from './blob-cache';
import { notificationAvatarUrl, notificationImageDataUrl } from './notification-avatar';

/** Bridge-generated IDs are not useful as notification sender names. */
function notificationSenderName(value?: string): string | undefined {
  const name = value?.trim();
  if (!name || /^@[^:]+:[^:]+$/.test(name) || /^(?:@?[^:]*?)?[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}(?::[^\s]+)?$/i.test(name)) return undefined;
  return name;
}

/** Id prefix for messages that only exist locally until the gateway confirms. */
const LOCAL_ECHO_PREFIX = '~local:';

/** Notification center id of a room's newest message; each new message replaces it. */
function roomNotificationId(roomId: string): string {
  return 'matrix-room:' + roomId;
}

/** Compare gateway JSON by value, including edits to nested message and room fields. */
function sameGatewayData(left: unknown, right: unknown): boolean {
  if (left === right) return true;
  if (left == null || right == null || typeof left !== 'object' || typeof right !== 'object') return false;
  if (Array.isArray(left)) {
    return Array.isArray(right) && left.length === right.length &&
      left.every((value, index) => sameGatewayData(value, right[index]));
  }
  if (Array.isArray(right)) return false;
  const leftRecord = left as Record<string, unknown>;
  const rightRecord = right as Record<string, unknown>;
  const keys = Object.keys(leftRecord);
  return keys.length === Object.keys(rightRecord).length &&
    keys.every(key => Object.hasOwn(rightRecord, key) && sameGatewayData(leftRecord[key], rightRecord[key]));
}

/** Thin authenticated view of a gateway-owned Matrix device. Disposing a view never logs Matrix out. */
export class GatewayMessengerStore implements MessengerStoreApi {
  private remoteSnapshot: MessengerSnapshot = {
    status: 'disconnected',
    error: null,
    session: null,
    rooms: [],
    messages: [],
    selectedRoomId: null,
    notifications: false,
    assistantAccess: false,
    loaded: false,
  };
  private remoteListeners = new Set<() => void>();
  private stopped = false;
  private unsubscribe?: () => void;
  private refreshPending = false;
  private refreshing = false;
  private pageActive = false;
  private foreground = false;
  private pendingReactions = new Map<string, {
    roomId: string; eventId: string; key: string; own: boolean;
  }>();
  private roomCache = new Map<string, MessengerMessage[]>();
  private requestGeneration = 0;
  private visible: string | null = null;
  private started = false;
  private notificationKey: string | null = null;
  /** Last ready snapshot for this account, retained across reconnections. */
  private notificationRooms: Map<string, MessengerRoom> | null = null;
  private pausedReads = new Set<string>();
  private activeSearch = '';
  /**
   * Messages shown before the gateway confirms them. The gateway snapshot only
   * contains confirmed timeline events, so without this overlay an outgoing
   * message stays invisible for a full round trip (send and sync).
   */
  private optimistic = new Map<
    string,
    { roomId: string; message: MessengerMessage }
  >();
  private optimisticIds = 0;
  private searchResults: Array<{
    roomId: string;
    roomName: string;
    message: MessengerMessage;
  }> = [];
  private async refreshSearch(query: string) {
    const result = await this.request(
      '/search?query=' + encodeURIComponent(query),
    );
    if (query === this.activeSearch && !sameGatewayData(this.searchResults, result.results)) {
      this.searchResults = result.results;
      this.publish({});
    }
  }
  private onStorage = (event: StorageEvent) => {
    try {
      if (event.storageArea === window.localStorage &&
          event.key === this.notificationKey && this.notificationKey) {
        this.publish({ notifications: event.newValue === '1' });
      }
    } catch { /* Storage may be unavailable. */ }
  };
  constructor(private owner: string) {}
  private preferenceKey(session: MessengerSnapshot['session']) {
    if (!session) return null;
    return 'jait.messenger.notifications.' +
      [this.owner, session.homeserver, session.userId].map(encodeURIComponent).join('.');
  }
  private readNotificationPreference(key: string | null) {
    if (!key) return false;
    // On unless the user muted it explicitly.
    try { return window.localStorage.getItem(key) !== '0'; } catch { return true; }
  }
  subscribe = (listener: () => void) => {
    this.remoteListeners.add(listener);
    return () => {
      this.remoteListeners.delete(listener);
    };
  };
  getSnapshot = () => this.remoteSnapshot;
  private publish(patch: Partial<MessengerSnapshot>, { skipUnchanged = false } = {}) {
    if (this.stopped) return;
    const next = { ...this.remoteSnapshot, ...patch };
    if (skipUnchanged && sameGatewayData(this.remoteSnapshot, next)) return;
    this.remoteSnapshot = next;
    this.remoteListeners.forEach((listener) => listener());
  }
  private withReaction(messages: MessengerMessage[], eventId: string, key: string, own: boolean) {
    const userId = this.remoteSnapshot.session?.userId;
    return messages.map(message => {
      if (message.id !== eventId) return message;
      const reactions = [...(message.reactions ?? [])];
      const index = reactions.findIndex(item => item.key === key);
      const old = reactions[index];
      if (!!old?.own === own) return message;
      if (!old) reactions.push({ key, own, count: 1, senders: ['You'] });
      else if (!own && old.count === 1) reactions.splice(index, 1);
      else reactions[index] = {
        ...old, own, count: old.count + (own ? 1 : -1),
        senders: own ? [...old.senders, 'You'] : old.senders.filter(id => id !== userId && id !== 'You'),
      };
      return { ...message, reactions };
    });
  }
  /** Server messages plus local echoes the gateway has not delivered yet. */
  private withOptimistic(roomId: string, messages: MessengerMessage[]) {
    for (const pending of this.pendingReactions.values()) {
      if (pending.roomId === roomId)
        messages = this.withReaction(messages, pending.eventId, pending.key, pending.own);
    }
    if (this.optimistic.size === 0) return messages;
    const known = new Set(messages.map((message) => message.id));
    const merged = [...messages];
    for (const [id, entry] of this.optimistic) {
      if (entry.roomId !== roomId) continue;
      if (known.has(entry.message.id)) {
        // The gateway reports the real event now, so drop the local copy.
        this.optimistic.delete(id);
        continue;
      }
      let index = merged.length;
      while (index > 0 && merged[index - 1]!.timestamp > entry.message.timestamp)
        index--;
      merged.splice(index, 0, entry.message);
    }
    return merged;
  }
  private publishMessages(roomId: string) {
    if (this.remoteSnapshot.selectedRoomId !== roomId) return;
    // Fall back to what is on screen when the room cache is still empty (for
    // example right after selecting a room), ignoring other local echoes so
    // withOptimistic() does not see them twice.
    const base =
      this.roomCache.get(roomId) ??
      this.remoteSnapshot.messages.filter(
        (message) => !message.id.startsWith(LOCAL_ECHO_PREFIX),
      );
    this.publish({ messages: this.withOptimistic(roomId, base) });
  }
  /**
   * Show an outgoing message immediately, then swap its local id for the
   * gateway event id once the send resolves. Failures drop the local echo so
   * the caller can restore the draft.
   */
  private async sendOptimistic(
    roomId: string,
    body: string,
    request: () => Promise<{ eventId?: string }>,
    replyTo?: MessengerMessage['replyTo'],
    formattedBody?: string,
  ) {
    const localId =
      LOCAL_ECHO_PREFIX + roomId + ':' + ++this.optimisticIds + ':' + Date.now();
    this.optimistic.set(localId, {
      roomId,
      message: {
        id: localId,
        sender: this.remoteSnapshot.session?.userId ?? 'You',
        body,
        timestamp: Date.now(),
        own: true,
        encrypted: false,
        unableToDecrypt: false,
        pending: true,
        failed: false,
        ...(replyTo ? { replyTo } : {}),
        ...(formattedBody ? { formattedBody } : {}),
      },
    });
    this.publishMessages(roomId);
    let eventId: string | undefined;
    try {
      eventId = (await request()).eventId;
    } catch (error) {
      this.dropOptimistic(localId);
      throw error;
    }
    const current = this.optimistic.get(localId);
    if (current) {
      if (eventId)
        this.optimistic.set(localId, {
          roomId,
          message: { ...current.message, id: eventId, pending: false },
        });
      else this.optimistic.delete(localId);
      this.publishMessages(roomId);
    }
    void this.refreshRemote().catch(() => {});
  }
  private dropOptimistic(localId: string) {
    const entry = this.optimistic.get(localId);
    if (!entry) return;
    this.optimistic.delete(localId);
    this.publishMessages(entry.roomId);
  }
  private forgetRoom(roomId: string) {
    for (const [id, entry] of this.optimistic)
      if (entry.roomId === roomId) this.optimistic.delete(id);
    for (const [id, entry] of this.pendingReactions)
      if (entry.roomId === roomId) this.pendingReactions.delete(id);
    this.roomCache.delete(roomId);
  }
  private async request(path: string, method = 'GET', body?: unknown) {
    const token = getAuthToken();
    if (!token) throw new Error('Sign in to Jait to use Messenger.');
    const response = await fetch(getApiUrl() + '/api/messenger' + path, {
      method,
      credentials: 'include',
      headers: {
        Authorization: 'Bearer ' + token,
        ...(body === undefined ? {} : { 'Content-Type': 'application/json' }),
      },
      ...(body === undefined ? {} : { body: JSON.stringify(body) }),
      signal: AbortSignal.timeout(30000),
    });
    if (!response.ok)
      throw new Error(
        'The gateway could not complete the Matrix request. Check your connection and credentials.',
      );
    return response.json();
  }
  private async refreshRemote(includeSelectedRoom = this.pageActive) {
    if (this.stopped) return;
    const generation = ++this.requestGeneration;
    const roomId = includeSelectedRoom ? this.remoteSnapshot.selectedRoomId : null;
    const result = await this.request(
      roomId ? '?roomId=' + encodeURIComponent(roomId) : '',
    );
    if (this.stopped || generation !== this.requestGeneration) return;
    const snapshot: MessengerSnapshot = result.snapshot;
    this.dismissVisibleRoomNotification();
    const key = this.preferenceKey(snapshot.session);
    const sameAccount = key !== null && key === this.notificationKey;
    const notifications = sameAccount
      ? this.remoteSnapshot.notifications
      : this.readNotificationPreference(key);
    if (!sameAccount) this.notificationRooms = null;
    if (snapshot.status === 'ready' && key && this.notificationRooms && notifications) {
      for (const room of snapshot.rooms) {
        if (room.hidden) continue;
        const old = this.notificationRooms.get(room.id);
        const focused = this.visible === room.id &&
          document.visibilityState === 'visible' &&
          document.hasFocus();
        // Reactions never raise unread counts, so they get their own signal.
        if (old && !focused && (room.reactionsToMe ?? 0) > (old.reactionsToMe ?? 0)) {
          const peerName = notificationSenderName(room.peer?.name);
          const reactionAvatar = room.peer?.avatarUrl || room.avatarUrl;
          void notificationAvatarUrl(reactionAvatar, url => this.avatarBlob(url)).then(iconUrl => {
            if (this.stopped || !this.remoteSnapshot.notifications ||
                (this.visible === room.id && document.visibilityState === 'visible' && document.hasFocus())) return;
            return triggerSystemNotification({
              ...(iconUrl ? { iconUrl } : {}),
              id: 'matrix-reaction:' + room.id + ':' + room.reactionsToMe,
              replaceId: roomNotificationId(room.id),
              title: room.peer ? peerName ?? room.name : room.name,
              body: messengerNotificationPreview(room.latestReaction
                ? room.latestReaction.emoji + ' Reacted to your message: ' + room.latestReaction.messageBody
                : 'Reacted to your message'),
              independentOfAttention: true,
              link: '/messenger?roomId=' + encodeURIComponent(room.id),
              ...(room.latestReaction?.latestEventId && snapshot.session
                ? {
                    markReadLink: messengerReadLink(
                      room.id,
                      room.latestReaction.latestEventId,
                      snapshot.session.userId,
                      snapshot.session.homeserver,
                    ),
                  }
                : {}),
            });
          }).catch(() => {});
        }
        if (
          (old && room.timestamp <= old.timestamp) ||
          (old ? room.unread <= old.unread : !room.unread) ||
          (this.visible === room.id &&
            document.visibilityState === 'visible' &&
            document.hasFocus())
        )
          continue;
        const message = snapshot.messages.at(-1);
        const sender = notificationSenderName(room.latestSender);
        const peerName = notificationSenderName(room.peer?.name);
        const groupSender = room.peer ? undefined : sender?.slice(0, 60);
        const preview = room.latestAttachment
          ? messengerAttachmentNotificationText(room.preview, room.latestAttachment)
          : room.preview || 'New message';
        const senderAvatar = room.latestSenderAvatarUrl || (room.peer && (!room.latestSender || room.latestSender === room.peer.name || room.latestSender === room.peer.userId) ? room.peer.avatarUrl || room.avatarUrl : undefined);
        const browserImage = room.latestAttachment?.image && room.latestEventId &&
          window.Notification?.permission === 'granted' && !window.jaitDesktop?.notify && !Capacitor.isNativePlatform()
          ? this.browserNotificationImage(room.id, room.latestEventId)
          : undefined;
        void Promise.all([
          notificationAvatarUrl(senderAvatar, url => this.avatarBlob(url)),
          browserImage,
        ]).then(([iconUrl, browserImageUrl]) => {
          const current = this.remoteSnapshot.rooms.find(entry => entry.id === room.id);
          if (this.stopped || !this.remoteSnapshot.notifications || !current?.unread || current.timestamp !== room.timestamp ||
              (this.visible === room.id && document.visibilityState === 'visible' && document.hasFocus())) return;
          return triggerSystemNotification({
            ...(iconUrl ? { iconUrl } : {}),
            ...(browserImageUrl ? { browserImageUrl } : {}),
            id: room.latestEventId ? 'matrix-message:' + room.latestEventId : 'matrix-room-event:' + room.id + ':' + room.timestamp,
            replaceId: roomNotificationId(room.id),
            title: room.peer ? sender ?? peerName ?? room.name : room.name,
            body: messengerNotificationPreview(groupSender ? `${groupSender}: ${preview}` : preview),
            ...(room.latestEventId ? {
              roomId: room.id, eventId: room.latestEventId, imageAvailable: room.latestAttachment?.image,
              groupSender, groupSenderId: groupSender ? room.latestSenderId : undefined, timestamp: room.timestamp,
            } : {}),
            independentOfAttention: true,
            link: '/messenger?roomId=' + encodeURIComponent(room.id),
            ...(message && snapshot.selectedRoomId === room.id && snapshot.session
              ? {
                  markReadLink: messengerReadLink(
                    room.id,
                    message.id,
                    snapshot.session.userId,
                    snapshot.session.homeserver,
                  ),
                }
              : {}),
          });
        }).catch(() => {});
      }
    }
    if (includeSelectedRoom && this.pageActive && this.activeSearch)
      void this.refreshSearch(this.activeSearch).catch(() => {});
    if (snapshot.status === 'ready' && key) {
      this.notificationRooms = new Map(snapshot.rooms.map(room => [room.id, room]));
    }
    this.notificationKey = key;
    if (!sameAccount) {
      this.roomCache.clear();
      this.pendingReactions.clear();
    }
    const current = this.remoteSnapshot;
    const selectedRoomId = current.selectedRoomId;
    const includesTimeline = !!roomId && roomId === selectedRoomId && !!snapshot.session;
    const keepTimeline = !!selectedRoomId && sameAccount && !includesTimeline;
    if (includesTimeline) this.roomCache.set(roomId, snapshot.messages);
    this.publish({
      ...snapshot,
      rooms: sameGatewayData(current.rooms, snapshot.rooms) ? current.rooms : snapshot.rooms,
      messages: includesTimeline
        ? this.withOptimistic(roomId, snapshot.messages)
        : keepTimeline ? current.messages : [],
      typing: includesTimeline ? snapshot.typing : keepTimeline ? current.typing : [],
      mentionMembers: includesTimeline ? snapshot.mentionMembers : keepTimeline ? current.mentionMembers : undefined,
      hasEarlier: includesTimeline ? snapshot.hasEarlier : keepTimeline && current.hasEarlier,
      historyLimited: includesTimeline ? snapshot.historyLimited : keepTimeline && current.historyLimited,
      selectedRoomId,
      notifications,
      loaded: true,
    }, { skipUnchanged: true });
  }
  setPageActive(active: boolean) {
    this.pageActive = active;
  }
  private onAttentionChange = () => {
    const foreground = document.visibilityState === 'visible' && document.hasFocus();
    const returned = foreground && !this.foreground;
    this.foreground = foreground;
    // Hidden tabs refresh the inbox only. Catch up the selected timeline even
    // when the gateway has no new change event to send on return.
    if (returned && this.pageActive && this.remoteSnapshot.selectedRoomId) {
      void this.refreshOnChange();
    }
  };
  private async refreshOnChange() {
    this.refreshPending = true;
    if (this.refreshing) return;
    this.refreshing = true;
    try {
      while (this.refreshPending && !this.stopped) {
        this.refreshPending = false;
        try {
          const pageVisible = typeof document === 'undefined' || document.visibilityState !== 'hidden';
          await this.refreshRemote(this.pageActive && pageVisible);
        } catch {
          if (!this.stopped && !this.remoteSnapshot.loaded) {
            this.publish({ status: 'reconnecting', error: 'Gateway connection interrupted.' });
          }
        }
      }
    } finally {
      this.refreshing = false;
    }
  }
  async resume() {
    if (this.started) return;
    this.started = true;
    this.stopped = false;
    this.unsubscribe = subscribeGatewayEvents(['messenger.changed', 'gateway.connected', 'gateway.disconnected'], ({ type }) => {
      if (type !== 'gateway.disconnected') {
        void this.refreshOnChange();
      } else if (this.remoteSnapshot.session) {
        this.publish({ status: 'reconnecting', error: 'Gateway connection interrupted.' });
      }
    });
    if (typeof window !== 'undefined') {
      this.foreground = document.visibilityState === 'visible' && document.hasFocus();
      window.addEventListener('storage', this.onStorage);
      window.addEventListener('focus', this.onAttentionChange);
      window.addEventListener('blur', this.onAttentionChange);
      document.addEventListener('visibilitychange', this.onAttentionChange);
    }
    // Chrome only shows the permission prompt from a user gesture.
    if (typeof window !== 'undefined' && Capacitor.getPlatform() !== 'android' && 'Notification' in window && !window.jaitDesktop?.notify && Notification.permission === 'default')
      window.addEventListener('pointerdown', () => { void Notification.requestPermission().catch(() => {}); }, { once: true });
    await this.refreshOnChange();
  }
  async connect(input: MessengerLogin) {
    this.publish({ status: 'connecting', error: null });
    try {
      await this.request('', 'POST', input);
      await this.refreshRemote();
    } catch (error) {
      this.publish({
        status: 'error',
        error:
          'Matrix sign-in failed. Check credentials and homeserver availability.',
      });
      throw error;
    }
  }
  private async action(body: unknown) {
    const result = await this.request('/command', 'POST', body);
    await this.refreshRemote();
    return result;
  }
  selectRoom(id: string | null) {
    if (id) this.pausedReads.delete(id);
    if (id !== this.remoteSnapshot.selectedRoomId) {
      this.publish({
        selectedRoomId: id,
        mentionMembers: undefined,
        typing: [],
        messages: id ? this.withOptimistic(id, this.roomCache.get(id) ?? []) : [],
        hasEarlier: false,
        historyLimited: false,
      });
    }
    // The store already loads and refreshes the inbox through gateway events.
    // Closing a conversation can leave any in-flight list refresh intact.
    if (id) void this.refreshRemote(true).catch(() => {});
  }
  async send(roomId: string, text: string, replyTo?: NonNullable<MessengerMessage['replyTo']>) {
    const body = text.trim();
    if (!body) return;
    const mentionParts = this.remoteSnapshot.selectedRoomId === roomId
      ? splitMentions(body, this.remoteSnapshot.mentionMembers ?? []) : undefined;
    await this.sendOptimistic(
      roomId,
      body,
      () =>
        this.request('/command', 'POST', {
          action: 'send',
          roomId,
          text: body,
          ...(replyTo ? { replyToEventId: replyTo.id } : {}),
          ...(mentionParts ? { mentionParts } : {}),
        }),
      replyTo,
      mentionParts && formatMessengerMentions(mentionParts).formatted_body,
    );
  }
  async edit(roomId: string, eventId: string, text: string) {
    await this.action({ action: 'edit', roomId, eventId, text });
  }
  async react(roomId: string, eventId: string, key: string) {
    const id = JSON.stringify([roomId, eventId, key]);
    const pending = this.pendingReactions.get(id);
    if (pending) {
      pending.own = !pending.own;
      this.publishMessages(roomId);
      return;
    }
    const message = this.roomCache.get(roomId)?.find(item => item.id === eventId);
    const change = { roomId, eventId, key, own: !message?.reactions?.some(r => r.key === key && r.own) };
    this.pendingReactions.set(id, change);
    this.publishMessages(roomId);
    // The gateway toggles. Serialize taps on this emoji and skip cancelling pairs.
    try {
      let sent: boolean;
      do {
        sent = change.own;
        await this.request('/command', 'POST', { action: 'react', roomId, eventId, key });
        if (this.pendingReactions.get(id) !== change) return;
        const cached = this.roomCache.get(roomId);
        if (cached) this.roomCache.set(roomId, this.withReaction(cached, eventId, key, sent));
      } while (sent !== change.own);
    } finally {
      if (this.pendingReactions.get(id) === change) {
        this.pendingReactions.delete(id);
        this.publishMessages(roomId);
        void this.refreshRemote().catch(() => {});
      }
    }
  }
  async remove(roomId: string) {
    await this.request('/command', 'POST', { action: 'remove', roomId });
    this.forgetRoom(roomId);
    if (this.remoteSnapshot.selectedRoomId === roomId) this.selectRoom(null);
    await this.refreshRemote();
  }
  /** Hidden state lives in Matrix account data, so every client of the account sees it. */
  async setHidden(roomId: string, hidden: boolean) {
    const rooms = this.remoteSnapshot.rooms.map((room) => room.id === roomId ? { ...room, hidden } : room);
    this.publish({ rooms });
    try {
      await this.request('/command', 'POST', { action: hidden ? 'hide' : 'unhide', roomId });
    } finally {
      await this.refreshRemote().catch(() => {});
    }
  }
  async join(roomId: string) {
    await this.action({ action: 'join', roomId });
  }
  async leave(roomId: string) {
    await this.action({ action: 'leave', roomId });
    this.forgetRoom(roomId);
  }
  async openDirect(userId: string, select = true) {
    const result = await this.action({ action: 'open', userId });
    if (select) this.selectRoom(result.roomId);
    return result.roomId as string;
  }
  async loadEarlier() {
    if (this.remoteSnapshot.selectedRoomId)
      await this.action({
        action: 'earlier',
        roomId: this.remoteSnapshot.selectedRoomId,
      });
  }
  async markRead(
    roomId = this.remoteSnapshot.selectedRoomId,
    eventId?: string,
    _automatic = false,
  ) {
    if (!roomId || (_automatic && this.pausedReads.has(roomId))) return;
    if (eventId) this.pausedReads.add(roomId);
    await this.action({
      action: 'read',
      roomId,
      ...(eventId ? { eventId } : {}),
    });
  }
  async markUnread(roomId: string) {
    this.pausedReads.add(roomId);
    await this.action({ action: 'unread', roomId });
  }
  setVisibleRoom(id: string | null) {
    this.visible = id;
    this.dismissVisibleRoomNotification();
  }
  /**
   * Viewing a room reads it, so the room's notification leaves the center and
   * toast. Only a focused, visible page counts as viewing; a room open in an
   * unfocused window keeps its entry until the window is focused again.
   */
  private dismissVisibleRoomNotification() {
    const roomId = this.visible;
    if (!roomId || document.visibilityState !== 'visible' || !document.hasFocus()) return;
    const id = roomNotificationId(roomId);
    if (getNotifications().some(item => item.id === id)) void revokeSystemNotification(id);
  }
  setAssistantAccess(enabled: boolean) {
    void this.action({ action: 'assistantAccess', enabled }).catch(() => {});
  }
  async assistantCommand(): Promise<
    import('@jait/shared').MessengerToolResponse
  > {
    return {
      ok: false,
      message: 'Assistant commands are executed by the gateway.',
    };
  }
  searchLoadedMessages(query: string) {
    if (query !== this.activeSearch) {
      this.activeSearch = query;
      this.searchResults = [];
      if (query.trim()) void this.refreshSearch(query).catch(() => {});
    }
    return this.searchResults;
  }
  async enableNotifications(enabled: boolean) {
    const key = this.notificationKey;
    if (!key) throw new Error('Connect to Matrix first.');
    if (
      enabled &&
      Capacitor.getPlatform() !== 'android' &&
      'Notification' in window &&
      !window.jaitDesktop?.notify &&
      (await Notification.requestPermission()) !== 'granted'
    )
      throw new Error('Allow notifications in your device settings first.');
    if (key !== this.notificationKey) throw new Error('The Matrix account changed.');
    try { window.localStorage.setItem(key, enabled ? '1' : '0'); } catch { /* Keep the preference for this session. */ }
    this.publish({ notifications: enabled });
  }
  async sendAttachment(
    roomId: string,
    file: File,
    options: { caption?: string; viewOnce?: boolean } = {},
  ) {
    if (file.size > 20 * 1024 * 1024)
      throw new Error('Attachments must be 20 MB or smaller.');
    const caption = options.caption?.trim();
    await this.sendOptimistic(roomId, caption || file.name, async () => {
      const data = await new Promise<string>((resolve, reject) => {
        const reader = new FileReader();
        reader.onload = () => resolve(String(reader.result).split(',')[1]!);
        reader.onerror = reject;
        reader.readAsDataURL(file);
      });
      return this.request('/command', 'POST', {
        action: 'attachment',
        roomId,
        data,
        name: file.name,
        mime: file.type,
        ...(caption ? { caption } : {}),
        ...(options.viewOnce ? { viewOnce: true } : {}),
      });
    });
  }
  async attachmentBlob(
    attachment: NonNullable<MessengerMessage['attachment']>,
  ) {
    return cachedBlob(`att:${attachment.url}`, async () => {
      const result = await this.request('/media', 'POST', {
        url: attachment.url,
        file: attachment.file,
      });
      const bytes = Uint8Array.from(atob(result.data), (c) => c.charCodeAt(0));
      return new Blob([bytes], { type: attachment.mime });
    });
  }
  private async browserNotificationImage(roomId: string, eventId: string): Promise<string | undefined> {
    const token = getAuthToken();
    if (!token) return undefined;
    try {
      const response = await fetch(getApiUrl() + '/api/messenger/notification-image', {
        method: 'POST',
        credentials: 'include',
        redirect: 'error',
        headers: { Authorization: 'Bearer ' + token, 'Content-Type': 'application/json' },
        body: JSON.stringify({ roomId, eventId }),
        signal: AbortSignal.timeout(3000),
      });
      if (!response.ok || response.headers.get('content-type') !== 'image/jpeg') return undefined;
      return await notificationImageDataUrl(await response.blob(), 256 * 1024);
    } catch {
      return undefined;
    }
  }
  async avatarBlob(mxcUrl: string) {
    return cachedBlob(`avatar:${mxcUrl}`, async () => {
      const result = await this.request('/media', 'POST', { url: mxcUrl });
      const bytes = Uint8Array.from(atob(result.data), (c) => c.charCodeAt(0));
      return new Blob([bytes]);
    });
  }
  async restoreKeys(recoveryKey: string) {
    await this.request('/keys', 'POST', { recoveryKey });
    await this.refreshRemote();
  }
  async disconnect() {
    ++this.requestGeneration;
    await this.request('', 'DELETE');
    clearBlobCache();
    this.roomCache.clear();
    this.optimistic.clear();
    this.pendingReactions.clear();
    await this.refreshRemote();
  }
  dispose() {
    if (typeof window !== 'undefined') {
      window.removeEventListener('storage', this.onStorage);
      window.removeEventListener('focus', this.onAttentionChange);
      window.removeEventListener('blur', this.onAttentionChange);
      document.removeEventListener('visibilitychange', this.onAttentionChange);
    }
    this.stopped = true;
    ++this.requestGeneration;
    this.unsubscribe?.();
    this.started = false;
    this.refreshPending = false;
    this.roomCache.clear();
    this.optimistic.clear();
    this.pendingReactions.clear();
    this.remoteListeners.clear();
  }
}
