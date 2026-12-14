import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { migrateDatabase, openDatabase, type JaitDB } from "../../db/connection.js";
import type { SqliteDatabase } from "../../db/sqlite-shim.js";
import { UserSecretService } from "../user-secrets.js";
import { CalendarService } from "./service.js";

let sqlite: SqliteDatabase;
let db: JaitDB;
let secrets: UserSecretService;
let service: CalendarService;

beforeEach(async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
  secrets = new UserSecretService(db, "test-secret");
  service = new CalendarService(db, secrets);
  delete process.env["GOOGLE_CALENDAR_OAUTH_CLIENT_ID"];
  delete process.env["GOOGLE_CALENDAR_OAUTH_CLIENT_SECRET"];
  delete process.env["GMAIL_OAUTH_CLIENT_ID"];
  delete process.env["GMAIL_OAUTH_CLIENT_SECRET"];
});

afterEach(() => {
  sqlite.close();
});

describe("CalendarService", () => {
  it("reports whether Google OAuth is configured", () => {
    expect(service.isConfigured("u1")).toBe(false);
    service.saveAppCredentials("u1", { clientId: "calendar-id", clientSecret: "calendar-secret" });
    expect(service.isConfigured("u1")).toBe(true);
  });

  it("reuses the user's Gmail OAuth app credentials", () => {
    secrets.save({
      userId: "u1",
      type: "email-oauth-app",
      key: "gmail-client-id",
      label: "Gmail client id",
      value: "gmail-id",
    });
    secrets.save({
      userId: "u1",
      type: "email-oauth-app",
      key: "gmail-client-secret",
      label: "Gmail client secret",
      value: "gmail-secret",
    });
    expect(service.resolveCredentials("u1")).toEqual({ clientId: "gmail-id", clientSecret: "gmail-secret" });
  });

  it("builds a read-only Google Calendar authorization URL", () => {
    service.saveAppCredentials("u1", { clientId: "calendar-id", clientSecret: "calendar-secret" });
    const { authUrl } = service.startConnect({ userId: "u1", redirectUri: "https://jait.test/api/calendar/oauth/callback" });
    const url = new URL(authUrl);
    expect(url.origin + url.pathname).toBe("https://accounts.google.com/o/oauth2/v2/auth");
    expect(url.searchParams.get("client_id")).toBe("calendar-id");
    expect(url.searchParams.get("scope")).toContain("calendar.readonly");
    expect(url.searchParams.get("scope")).not.toContain("calendar.events");
    expect(url.searchParams.get("code_challenge_method")).toBe("S256");
  });

  it("rejects an unknown OAuth callback state", async () => {
    await expect(service.completeConnect({ code: "code", state: "unknown" })).rejects.toThrow(/invalid or expired/i);
  });

  it("scopes accounts to their owner and removes stored tokens on disconnect", () => {
    const privateService = service as unknown as {
      upsertAccount: (userId: string, email: string) => { id: string };
      storeTokens: (accountId: string, userId: string, tokens: unknown) => void;
    };
    const first = privateService.upsertAccount("u1", "one@example.com");
    privateService.upsertAccount("u2", "two@example.com");
    privateService.storeTokens(first.id, "u1", {
      accessToken: "access",
      refreshToken: "refresh",
      expiresAt: Date.now() + 60_000,
    });

    expect(service.listAccounts("u1").map((account) => account.email)).toEqual(["one@example.com"]);
    expect(service.listAccounts("u2").map((account) => account.email)).toEqual(["two@example.com"]);
    expect(secrets.list("u1", "calendar-account")).toHaveLength(1);
    expect(service.disconnect("u1", first.id)).toBe(true);
    expect(service.listAccounts("u1")).toHaveLength(0);
    expect(secrets.list("u1", "calendar-account")).toHaveLength(0);
  });

  it("persists, filters, and removes Android calendar snapshots", async () => {
    const account = service.syncDeviceCalendar("u1", {
      deviceId: "phone-1",
      deviceName: "Samsung Galaxy",
      calendars: [{
        id: "7",
        name: "Samsung Calendar",
        description: "com.samsung.android.calendar",
        timeZone: "Europe/Berlin",
        primary: true,
        selected: true,
        accessRole: "reader",
      }],
      events: [{
        id: "event-1",
        calendarId: "7",
        calendarName: "Samsung Calendar",
        title: "Early shift",
        description: "",
        location: "Office",
        start: "2026-08-02T05:00:00.000Z",
        end: "2026-08-02T13:00:00.000Z",
        allDay: false,
        status: "confirmed",
        organizer: "",
        attendees: [],
      }],
    });

    expect(account).toMatchObject({ provider: "android", displayName: "Samsung Galaxy" });
    await expect(service.listCalendars("u1", account.id)).resolves.toMatchObject({
      calendars: [expect.objectContaining({ name: "Samsung Calendar" })],
    });
    await expect(service.listEvents("u1", account.id, {
      timeMin: "2026-08-01T00:00:00.000Z",
      timeMax: "2026-08-03T00:00:00.000Z",
      query: "office",
    })).resolves.toMatchObject({
      events: [expect.objectContaining({ title: "Early shift" })],
    });
    expect(service.disconnect("u1", account.id)).toBe(true);
    expect(service.listAccounts("u1")).toHaveLength(0);
  });
});

it("rejects expired OAuth state before exchanging tokens and consumes it", async () => {
  vi.useFakeTimers({ toFake: ["Date"] });
  const started = new Date("2026-10-20T12:00:00.000Z");
  const fetchMock = vi.fn(async () => Response.json({ error: "synthetic_expired_fixture" }, { status: 400 }));
  vi.stubGlobal("fetch", fetchMock);
  try {
    vi.setSystemTime(started);
    service.saveAppCredentials("u1", { clientId: "synthetic-client", clientSecret: "synthetic-secret" });
    const { authUrl } = service.startConnect({ userId: "u1", redirectUri: "http://fixture.invalid/callback" });
    const state = new URL(authUrl).searchParams.get("state")!;
    vi.setSystemTime(new Date(started.getTime() + 10 * 60_000 + 1));
    await expect(service.completeConnect({ code: "synthetic-code", state })).rejects.toThrow(/invalid or expired/i);
    vi.setSystemTime(started);
    await expect(service.completeConnect({ code: "synthetic-code", state })).rejects.toThrow(/invalid or expired/i);
    expect(fetchMock).not.toHaveBeenCalled();
  } finally {
    vi.unstubAllGlobals();
    vi.useRealTimers();
  }
});

it("preserves the OAuth expiry boundary and rejects a repeated callback", async () => {
  vi.useFakeTimers({ toFake: ["Date"] });
  const started = new Date("2026-10-20T12:00:00.000Z");
  const fetchMock = vi.fn(async () => Response.json({ error: "synthetic_boundary_fixture" }, { status: 400 }));
  vi.stubGlobal("fetch", fetchMock);
  try {
    vi.setSystemTime(started);
    service.saveAppCredentials("u1", { clientId: "synthetic-client", clientSecret: "synthetic-secret" });
    const { authUrl } = service.startConnect({ userId: "u1", redirectUri: "http://fixture.invalid/callback" });
    const state = new URL(authUrl).searchParams.get("state")!;
    vi.setSystemTime(new Date(started.getTime() + 10 * 60_000));
    await expect(service.completeConnect({ code: "synthetic-code", state })).rejects.toThrow("Calendar OAuth token request failed: synthetic_boundary_fixture");
    await expect(service.completeConnect({ code: "synthetic-code", state })).rejects.toThrow(/invalid or expired/i);
    expect(fetchMock).toHaveBeenCalledTimes(1);
  } finally {
    vi.unstubAllGlobals();
    vi.useRealTimers();
  }
});

describe('Teams calendar', () => {
  beforeEach(() => {
    vi.stubEnv('OUTLOOK_OAUTH_CLIENT_ID', 'app');
    vi.stubEnv('OUTLOOK_OAUTH_CLIENT_SECRET', 'secret');
  });
  afterEach(() => {
    vi.unstubAllEnvs();
    vi.unstubAllGlobals();
  });
  function start() {
    const controller = new AbortController();
    const connection = service.startTeamsCalendar('u1', 'https://jait.test/api/email/oauth/callback', controller.signal)!;
    const url = new URL(connection.authUrl);
    expect(url.searchParams.get('scope')).toBe('offline_access User.Read Calendars.Read');
    expect(url.searchParams.get('code_challenge_method')).toBe('S256');
    return { controller, state: url.searchParams.get('state')!, result: connection.result };
  }
  it('discards denied and cancelled authorizations', async () => {
    const denied = start();
    expect(await service.completeTeamsCalendar(denied.state)).toBe(false);
    expect(await denied.result).toBe(false);
    const aborted = start();
    aborted.controller.abort();
    expect(await service.completeTeamsCalendar(aborted.state, 'late')).toBe(false);
    expect(await aborted.result).toBe(false);
    expect(service.listAccounts('u1')).toEqual([]);
  });
  it('links once per user, refreshes access and reads updated occurrences', async () => {
    const event = { id: '1', subject: 'Design', start: { dateTime: '2026-12-14T08:00:00.0000000' },
      end: { dateTime: '2026-12-14T09:00:00.0000000' }, isAllDay: false };
    const fetchMock = vi.fn(async (url: string, init: RequestInit) => {
      if (url.endsWith('/token')) return Response.json({ access_token: 'access', refresh_token: 'refresh', expires_in: 30 });
      expect(init.headers).toMatchObject({ Authorization: 'Bearer access' });
      if (url.includes('/me?')) return Response.json({ mail: 'Sam@example.com' });
      if (url.includes('/calendar?')) return Response.json({ id: 'primary' });
      if (url.endsWith('?page=2')) return Response.json({ value: [event] });
      return Response.json({ value: [{ ...event, isCancelled: true }], '@odata.nextLink': 'https://graph.microsoft.com/v1.0/me/calendarView?page=2' });
    });
    vi.stubGlobal('fetch', fetchMock);
    for (let i = 0; i < 2; i++) {
      const { state, result } = start();
      expect(await service.completeTeamsCalendar(state, 'code')).toBe(true);
      expect(await result).toBe(true);
      expect(await service.completeTeamsCalendar(state, 'code')).toBe(false);
    }
    expect(service.listAccounts('u1')).toMatchObject([{ provider: 'microsoft', email: 'sam@example.com' }]);
    const id = service.listAccounts('u1')[0]!.id;
    await expect(service.listEvents('u2', id)).rejects.toThrow('not found');
    expect((await service.listEvents('u1', id)).events).toMatchObject([{ title: 'Design', start: '2026-12-14T08:00:00.000Z' }]);
    expect(fetchMock.mock.calls.some(([, init]) => String(init.body).includes('grant_type=refresh_token'))).toBe(true);
    event.subject = 'Updated';
    expect((await service.listEvents('u1', id)).events[0]?.title).toBe('Updated');
    expect(service.disconnect('u1', id)).toBe(true);
    expect(service.listAccounts('u1')).toEqual([]);
  });
});
