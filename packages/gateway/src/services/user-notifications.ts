import type { UserNotification } from "@jait/shared";
import type { JaitDB } from "../db/connection.js";
import { SessionStateService } from "./session-state.js";

const KEY = "notification.delivery";
const MAX_ENTRIES = 256;
const TTL = 7 * 24 * 60 * 60 * 1000;

interface Delivery {
  id: string;
  createdAt: number;
  notification?: UserNotification;
  external?: true;
}

/** A bounded inbox per authenticated owner. Read entries keep only a receipt. */
export class UserNotifications {
  private readonly storage?: SessionStateService;
  private readonly fallback = new Map<string, Delivery[]>();

  constructor(db?: JaitDB) {
    if (db) this.storage = new SessionStateService(db);
  }

  list(userId: string): Delivery[] {
    const stored = this.storage
      ? this.storage.get(`notifications:${userId}`, [KEY])[KEY]
      : this.fallback.get(userId);
    const cutoff = Date.now() - TTL;
    return Array.isArray(stored) ? (stored as Delivery[]).filter(entry => entry.createdAt >= cutoff) : [];
  }

  publish(userId: string, notification: UserNotification): boolean {
    return this.insert(userId, { id: notification.id, createdAt: Date.now(), notification });
  }

  /** A producer with its own transport can still use the same receipt state. */
  track(userId: string, id: string): void {
    this.insert(userId, { id, createdAt: Date.now(), external: true });
  }

  isRead(userId: string, id: string): boolean {
    const entry = this.list(userId).find(delivery => delivery.id === id);
    return !!entry && !entry.external && !entry.notification;
  }

  private insert(userId: string, entry: Delivery): boolean {
    const deliveries = this.list(userId);
    if (deliveries.some(previous => previous.id === entry.id)) return false;
    this.save(userId, [entry, ...deliveries].slice(0, MAX_ENTRIES));
    return true;
  }

  read(userId: string, id: string): boolean {
    const deliveries = this.list(userId);
    const entry = deliveries.find(delivery => delivery.id === id);
    if (!entry || (!entry.notification && !entry.external)) return false;
    delete entry.notification;
    delete entry.external;
    this.save(userId, deliveries);
    return true;
  }

  private save(userId: string, deliveries: Delivery[]): void {
    if (this.storage) this.storage.set(`notifications:${userId}`, { [KEY]: deliveries });
    else this.fallback.set(userId, deliveries);
  }
}
