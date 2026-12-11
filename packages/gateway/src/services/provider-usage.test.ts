import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { migrateDatabase, openDatabase, type JaitDB } from "../db/connection.js";
import type { SqliteDatabase } from "../db/sqlite-shim.js";
import { providerUsage } from "../db/schema.js";
import { ProviderUsageService } from "./provider-usage.js";

let sqlite: SqliteDatabase;
let db: JaitDB;

beforeEach(async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
});

afterEach(() => {
  sqlite.close();
});

describe("ProviderUsageService", () => {
  it("removes absent quotas when a fresh balance replaces previous limits", () => {
    const service = new ProviderUsageService(db);
    service.recordOllamaUsage("ollama", { limits: { session: { usage: 0.5, models: [] }, weekly: { usage: 0.8, models: [] } } });
    service.recordOllamaUsage("ollama", { source: "balance", limits: { monthly: { usage: 0.2, models: [] } } } as any);
    expect(service.listForUser(["ollama"]).map((row) => row.rateLimitType)).toEqual(["monthly"]);
  });

  it("stores Go windows and provider-reported Ollama resets", () => {
    const service = new ProviderUsageService(db);
    const window = { status: "ok" as const, percent: 20, resetsAt: "2026-10-09T12:00:00Z" };
    service.recordOpenCodeGoUsage("go", { usage: { rolling: window, weekly: { ...window, percent: 90 }, monthly: { ...window, status: "rate-limited", percent: 100 } } });
    expect(service.listForUser(["go"])).toEqual(expect.arrayContaining([
      expect.objectContaining({ providerType: "opencode-go", rateLimitType: "five_hour", utilization: 0.2, resetsAt: window.resetsAt, resetSource: "provider-reported" }),
      expect.objectContaining({ rateLimitType: "seven_day", utilization: 0.9, status: "allowed_warning" }),
      expect.objectContaining({ rateLimitType: "monthly", utilization: 1, status: "rejected" }),
    ]));
    service.recordOllamaUsage("ollama", { source: "settings", limits: {
      session: { usage: 0.4, models: [], resetsAt: window.resetsAt }, weekly: { usage: 0.8, models: [], resetsAt: null },
    } });
    expect(service.listForUser(["ollama"])).toEqual(expect.arrayContaining([
      expect.objectContaining({ rateLimitType: "five_hour", resetsAt: window.resetsAt, resetSource: "provider-reported" }),
      expect.objectContaining({ rateLimitType: "seven_day", resetsAt: null, resetSource: null }),
    ]));
  });
  it("preserves session usage when refresh temporarily returns request activity", () => {
    const service = new ProviderUsageService(db);
    vi.useFakeTimers();
    try {
      vi.setSystemTime(new Date("2026-10-07T10:00:00Z"));
      service.recordOllamaUsage("ollama", { limits: { session: { usage: 0.42, models: [] } } });
      vi.setSystemTime(new Date("2026-10-07T10:01:00Z"));
      service.recordOllamaUsage("ollama", { range: "7d", scope: "self", granularity: "day", from: "2026-09-30T00:00:00Z", until: "2026-10-07T10:01:00Z", totals: { request_count: 50 }, buckets: [] });
      expect(service.listForUser(["ollama"])).toEqual(expect.arrayContaining([expect.objectContaining({ rateLimitType: "five_hour", utilization: 0.42, updatedAt: "2026-10-07T10:00:00.000Z", quotaRefreshMissing: true })]));
      service.recordOllamaUsage("ollama", { limits: { session: { usage: 0.5, models: [] } } });
      expect(service.listForUser(["ollama"])).toEqual([expect.objectContaining({ rateLimitType: "five_hour", utilization: 0.5, quotaRefreshMissing: false })]);
    } finally { vi.useRealTimers(); }
  });
  it("prioritizes quota limits when response also contains request totals", () => {
    const service = new ProviderUsageService(db);
    service.recordOllamaUsage("ollama", { limits: { session: { usage: 0.42, models: [] } }, totals: { request_count: 50 } } as any);
    expect(service.listForUser(["ollama"])).toEqual([expect.objectContaining({ rateLimitType: "five_hour", utilization: 0.42 })]);
  });
  it("stores request activity separately without inventing quota or resetting cached limits", () => {
    const service = new ProviderUsageService(db);
    service.recordOllamaUsage("ollama-1", { limits: { weekly: { usage: 0.8, models: [] } } });
    const activity = {
      range: "7d", scope: "self", granularity: "day",
      from: "2026-09-30T00:00:00Z", until: "2026-10-07T11:29:42Z",
      totals: { request_count: 10388 }, buckets: [],
    };
    service.recordOllamaUsage("ollama-1", activity, "pro", "test@example.com");
    service.recordOllamaUsage("ollama-1", activity, "pro", "test@example.com");
    expect(service.listForUser(["ollama-1"])).toEqual(expect.arrayContaining([expect.objectContaining({ rateLimitType: "seven_day", utilization: 0.8, quotaRefreshMissing: true }), expect.objectContaining({
      rateLimitType: "request_activity", utilization: null, resetsAt: null, status: null,
      requestCount: 10388, planType: "pro", accountLabel: "test@example.com",
      usagePeriod: { from: activity.from, until: activity.until, range: "7d" },
    })]));
    service.recordOllamaUsage("ollama-1", { limits: { weekly: { usage: 0.2, models: [] } } });
    expect(service.listForUser(["ollama-1"])).toEqual([expect.objectContaining({ rateLimitType: "seven_day", utilization: 0.2, requestCount: null })]);
  });

  it("inserts a new snapshot and lists it back for the owning account", () => {
    const service = new ProviderUsageService(db);
    service.recordClaudeRateLimit("account-1", "claude", {
      status: "allowed",
      rateLimitType: "five_hour",
      utilization: 0.4,
      resetsAt: 1_700_000_000,
    });

    const snapshots = service.listForUser(["account-1"]);
    expect(snapshots).toHaveLength(1);
    expect(snapshots[0]).toMatchObject({
      accountId: "account-1",
      rateLimitType: "five_hour",
      providerType: "claude",
      status: "allowed",
      utilization: 0.4,
      isUsingOverage: false,
    });
    expect(snapshots[0].resetsAt).toBe(new Date(1_700_000_000 * 1000).toISOString());
  });

  it("upserts an existing row instead of duplicating it", () => {
    const service = new ProviderUsageService(db);
    service.recordClaudeRateLimit("account-1", "claude", {
      status: "allowed",
      rateLimitType: "seven_day",
      utilization: 0.2,
    });
    service.recordClaudeRateLimit("account-1", "claude", {
      status: "allowed_warning",
      rateLimitType: "seven_day",
      utilization: 0.95,
    });

    const snapshots = service.listForUser(["account-1"]);
    expect(snapshots).toHaveLength(1);
    expect(snapshots[0].status).toBe("allowed_warning");
    expect(snapshots[0].utilization).toBe(0.95);
  });

  it("filters snapshots by the requested account ids", () => {
    const service = new ProviderUsageService(db);
    service.recordClaudeRateLimit("account-1", "claude", {
      status: "allowed",
      rateLimitType: "five_hour",
    });
    service.recordClaudeRateLimit("account-2", "claude", {
      status: "allowed",
      rateLimitType: "five_hour",
    });

    expect(service.listForUser(["account-1"])).toHaveLength(1);
    expect(service.listForUser(["account-1", "account-2"])).toHaveLength(2);
    expect(service.listForUser([])).toHaveLength(0);
  });

  it("stores Codex session and weekly subscription windows", () => {
    const service = new ProviderUsageService(db);
    service.recordCodexRateLimits("codex-account", {
      rateLimits: {
        primary: {
          usedPercent: 12,
          windowDurationMins: 300,
          resetsAt: 1_700_000_000,
        },
        secondary: {
          usedPercent: 34,
          windowDurationMins: 10_080,
          resetsAt: 1_700_100_000,
        },
        planType: "plus",
        credits: { hasCredits: true, balance: "7.50" },
      },
    });

    const snapshots = service.listForUser(["codex-account"]);
    expect(snapshots).toHaveLength(2);
    expect(snapshots).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          rateLimitType: "five_hour",
          utilization: 0.12,
          planType: "plus",
          resetsAt: new Date(1_700_000_000 * 1000).toISOString(),
          resetSource: "provider-reported",
        }),
        expect.objectContaining({
          rateLimitType: "seven_day",
          utilization: 0.34,
          credits: { hasCredits: true, balance: "7.50" },
          resetSource: "provider-reported",
        }),
      ]),
    );
  });

  it("replaces Codex windows when an account switches to a weekly-only plan", () => {
    const service = new ProviderUsageService(db);
    const fiveHour = { usedPercent: 10, windowDurationMins: 300, resetsAt: 1_700_000_000 };
    const weekly = { usedPercent: 22, windowDurationMins: 10_080, resetsAt: 1_700_100_000 };
    service.recordCodexRateLimits("privat", {
      rateLimits: { primary: fiveHour, secondary: weekly, planType: "plus" },
    });
    service.recordCodexRateLimits("other", { rateLimits: { primary: fiveHour } });
    service.recordCodexRateLimits("privat", {
      rateLimits: { primary: { ...weekly, usedPercent: 0 }, secondary: null, planType: "prolite" },
    });

    expect(service.listForUser(["privat"])).toEqual([
      expect.objectContaining({ rateLimitType: "seven_day", planType: "prolite", utilization: 0 }),
    ]);
    expect(service.listForUser(["other"])).toHaveLength(1);
  });

  it("keeps Codex reset credits available to spend on every window row", () => {
    const service = new ProviderUsageService(db);
    service.recordCodexRateLimits("codex-account", {
      rateLimits: {
        primary: { usedPercent: 12, windowDurationMins: 300, resetsAt: 1_700_000_000 },
      },
      rateLimitResetCredits: {
        availableCount: 2,
        credits: [
          {
            id: "RateLimitResetCredit_1",
            resetType: "codexRateLimits",
            status: "available",
            grantedAt: 1_700_000_000,
            expiresAt: 1_702_000_000,
            title: "Full reset (Weekly + 5 hr)",
          },
        ],
      },
    });

    const snapshots = service.listForUser(["codex-account"]);
    expect(snapshots).toHaveLength(1);
    expect(snapshots[0]?.resetCredits).toEqual({
      availableCount: 2,
      credits: [
        expect.objectContaining({ title: "Full reset (Weekly + 5 hr)", status: "available" }),
      ],
    });
  });

  it.each([true, undefined])("keeps included Codex usage available without extra credits (ordinaryUsageAllowed=%s)", (ordinaryUsageAllowed) => {
    const service = new ProviderUsageService(db);
    service.recordCodexRateLimits("codex-plus", {
      ordinaryUsageAllowed,
      rateLimits: {
        primary: { usedPercent: 15, windowDurationMins: 300 },
        secondary: { usedPercent: 18, windowDurationMins: 10_080 },
        planType: "plus",
        credits: { hasCredits: false, unlimited: false, balance: "0" },
      },
    });

    expect(service.listForUser(["codex-plus"])).toEqual([
      expect.objectContaining({ rateLimitType: "five_hour", utilization: 0.15, status: "allowed" }),
      expect.objectContaining({ rateLimitType: "seven_day", utilization: 0.18, status: "allowed" }),
    ]);
  });

  it.each([
    { ordinaryUsageAllowed: false, rateLimits: {} },
    { rateLimits: { spendControlReached: true } },
    { rateLimits: { rateLimitReachedType: "workspace_member_credits_depleted" } },
  ])("honors explicit Codex account blocks below the window limit: %j", (block) => {
    const service = new ProviderUsageService(db);
    service.recordCodexRateLimits("codex-blocked", {
      ...block,
      rateLimits: {
        ...block.rateLimits,
        primary: { usedPercent: 15, windowDurationMins: 300 },
      },
    });
    expect(service.listForUser(["codex-blocked"])[0].status).toBe("rejected");
  });

  it("updates Codex window status after a fresh quota report", () => {
    const service = new ProviderUsageService(db);
    for (const [usedPercent, status] of [[100, "rejected"], [95, "allowed_warning"], [15, "allowed"]] as const) {
      service.recordCodexRateLimits("codex-plus", {
        rateLimits: {
          primary: { usedPercent, windowDurationMins: 300 },
          credits: { hasCredits: false },
        },
      });
      expect(service.listForUser(["codex-plus"])[0].status).toBe(status);
    }
  });

  it("marks every Codex window as full when workspace credits are depleted", () => {
    const service = new ProviderUsageService(db);
    // Shape reported by the live Work (team) account: the workspace blocks
    // ordinary usage even though only the 5h window sits at 100%.
    service.recordCodexRateLimits("codex-work", {
      ordinaryUsageAllowed: false,
      rateLimits: {
        primary: {
          usedPercent: 100,
          windowDurationMins: 300,
          resetsAt: 1_792_364_608,
        },
        secondary: {
          usedPercent: 63,
          windowDurationMins: 10_080,
          resetsAt: 1_792_500_000,
        },
        planType: "team",
        rateLimitReachedType: "workspace_member_credits_depleted",
        spendControlReached: false,
        credits: { hasCredits: false },
      },
    });

    const snapshots = service.listForUser(["codex-work"]);
    expect(snapshots).toHaveLength(2);
    expect(snapshots).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          rateLimitType: "five_hour",
          utilization: 1,
          status: "rejected",
          planType: "team",
        }),
        expect.objectContaining({
          rateLimitType: "seven_day",
          utilization: 0.63,
          status: "rejected",
        }),
      ]),
    );
  });

  it("stores Ollama session, weekly and monthly usage metadata", () => {
    const service = new ProviderUsageService(db);
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(new Date("2026-03-11T09:37:00.000Z"));
    try {
      service.recordOllamaUsage(
        "ollama",
        {
          limits: {
            session: {
              usage: 0.25,
              models: [{ name: "gpt-oss", request_count: 4 }],
            },
            weekly: { usage: 0.4, models: [] },
            monthly: { usage: 0.6, models: [] },
          },
          activity: {
            cost: "3.20",
            period: { ending_at: "2026-10-01T00:00:00.000Z" },
          },
        },
        "pro",
      );

      const snapshots = service.listForUser(["ollama"]);
      expect(snapshots).toHaveLength(3);
      // The reported activity period is *not* a reset time — echoing it made the
      // Usage modal claim the quota reset at fetch time. Each window instead gets
      // a reset derived from the boundaries Ollama exposes.
      expect(snapshots.map((snapshot) => snapshot.resetsAt)).toEqual([
        "2026-03-11T10:00:00.000Z",
        "2026-03-16T00:00:00.000Z",
        "2026-04-01T00:00:00.000Z",
      ]);
      expect(snapshots).toEqual(
        expect.arrayContaining([
          expect.objectContaining({
            rateLimitType: "five_hour",
            providerType: "ollama",
            utilization: 0.25,
            planType: "pro",
            models: [{ name: "gpt-oss", requestCount: 4 }],
          }),
          expect.objectContaining({
            rateLimitType: "monthly",
            utilization: 0.6,
            activityCost: "3.20",
          }),
        ]),
      );
    } finally {
      vi.useRealTimers();
    }
  });

  it("keeps an observed Ollama rollover instead of re-guessing the next reset", () => {
    const service = new ProviderUsageService(db);
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(new Date("2026-03-11T10:20:00.000Z"));
    try {
      db.insert(providerUsage).values({
        accountId: "ollama",
        rateLimitType: "five_hour",
        providerType: "ollama",
        utilization: 0.82,
        resetsAt: "2026-03-11T10:00:00.000Z",
        updatedAt: "2026-03-11T09:37:00.000Z",
        rawJson: JSON.stringify({ resetSource: "observed", windowStartAt: "2026-03-11T05:00:00.000Z" }),
      }).run();

      // Ollama reports 0.03 used: the quota demonstrably reset since the snapshot above.
      service.recordOllamaUsage(
        "ollama",
        {
          limits: {
            session: { usage: 0.03, models: [] },
            weekly: { usage: 0.4, models: [] },
            monthly: { usage: 0.6, models: [] },
          },
          activity: { cost: "0", period: { starting_at: "2026-03-09T00:00:00.000Z" } },
        },
        "pro",
      );

      const session = service
        .listForUser(["ollama"])
        .find((snapshot) => snapshot.rateLimitType === "five_hour");
      expect(session?.resetsAt).toBe("2026-03-11T15:00:00.000Z");
    } finally {
      vi.useRealTimers();
    }
  });
  it("exposes the stored quota reset date for cached Ollama snapshots", () => {
    db.insert(providerUsage).values({
      accountId: "ollama",
      rateLimitType: "five_hour",
      providerType: "ollama",
      utilization: 0.25,
      resetsAt: "2026-09-20T13:45:00.000Z",
      updatedAt: "2026-09-20T13:45:00.000Z",
      rawJson: "{}",
    }).run();
    const service = new ProviderUsageService(db);
    expect(service.listForUser(["ollama"])[0]).toMatchObject({
      resetsAt: "2026-09-20T13:45:00.000Z",
      updatedAt: "2026-09-20T13:45:00.000Z",
      utilization: 0.25,
    });
  });

  it("records Antigravity quota groups, converts remaining_fraction to utilization, and prunes removed buckets", async () => {
    const { parseAntigravityUsage } = await import("./provider-quota-fetchers.js");
    const parsed = parseAntigravityUsage({
      status: "SUCCESS",
      command: {
        name: "usage",
        data: {
          description: "Shared limits per group.",
          groups: [
            {
              name: "Gemini Models",
              description: "Models within this group: Gemini 4 Neon, Gemini 4 Carbon",
              buckets: [
                {
                  id: "gemini-weekly",
                  name: "Weekly Limit Remaining",
                  window: "weekly",
                  remaining_fraction: 0.92,
                  reset_time: "2026-12-09T16:08:54Z",
                },
                {
                  id: "gemini-5h",
                  name: "Five Hour Limit Remaining",
                  window: "5h",
                  remaining_fraction: 0.05,
                  reset_time: "2026-12-02T21:08:54Z",
                },
              ],
            },
            {
              name: "Claude and GPT models",
              description: "Models within this group: Claude Opus 5.5",
              buckets: [
                {
                  id: "3p-5h",
                  name: "Five Hour Limit Remaining",
                  window: "5h",
                  remaining_fraction: 1,
                  reset_time: "1970-01-01T00:00:00Z",
                },
              ],
            },
          ],
        },
      },
    });

    // 5h should be sorted before weekly inside each group.
    expect(parsed.groups[0]?.buckets.map((b) => b.id)).toEqual(["gemini-5h", "gemini-weekly"]);
    // Epoch 0 reset time must be normalized to null.
    expect(parsed.groups[1]?.buckets[0]?.resetsAt).toBeNull();

    const service = new ProviderUsageService(db);
    service.recordAntigravityUsage("antigravity-1", parsed);
    const snapshots = service.listForUser(["antigravity-1"]);
    expect(snapshots).toHaveLength(3);
    expect(snapshots).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          rateLimitType: "gemini-5h",
          providerType: "antigravity-acp",
          status: "allowed_warning",
          utilization: expect.closeTo(0.95, 5),
          resetsAt: "2026-12-02T21:08:54.000Z",
          resetSource: "provider-reported",
          windowDurationMins: 300,
          label: "5-hour limit",
          groupName: "Gemini Models",
          groupDescription: "Models within this group: Gemini 4 Neon, Gemini 4 Carbon",
        }),
        expect.objectContaining({
          rateLimitType: "gemini-weekly",
          providerType: "antigravity-acp",
          status: "allowed",
          utilization: expect.closeTo(0.08, 5),
          resetsAt: "2026-12-09T16:08:54.000Z",
          windowDurationMins: 10_080,
          label: "Weekly limit",
          groupName: "Gemini Models",
        }),
        expect.objectContaining({
          rateLimitType: "3p-5h",
          providerType: "antigravity-acp",
          status: "allowed",
          utilization: 0,
          resetsAt: null,
          resetSource: null,
          label: "5-hour limit",
          groupName: "Claude and GPT models",
        }),
      ]),
    );

    // Pruning stale buckets when a later response omits one.
    service.recordAntigravityUsage("antigravity-1", {
      description: null,
      groups: [{
        name: "Gemini Models",
        description: null,
        buckets: [{
          id: "gemini-5h",
          name: "Five Hour Limit Remaining",
          description: null,
          window: "5h",
          remainingFraction: 0,
          resetsAt: "2026-12-02T21:08:54.000Z",
        }],
      }],
    });
    const pruned = service.listForUser(["antigravity-1"]);
    expect(pruned).toHaveLength(1);
    expect(pruned[0]).toMatchObject({ rateLimitType: "gemini-5h", status: "rejected", utilization: 1 });
  });

  it("records Muse allowance windows and prunes windows no longer reported", () => {
    const service = new ProviderUsageService(db);
    service.recordMuseUsage("muse-1", {
      tier: "Muse Code High Usage",
      window: { usedPercent: 95, resetsAtMs: 1796926258000 },
      weekly: { usedPercent: 12.5, resetsAtMs: 1797206400000 },
    });
    const snapshots = service.listForUser(["muse-1"]);
    expect(snapshots).toEqual(expect.arrayContaining([
      expect.objectContaining({
        rateLimitType: "window",
        providerType: "muse-code",
        status: "allowed_warning",
        utilization: 0.95,
        resetsAt: new Date(1796926258000).toISOString(),
        resetSource: "provider-reported",
        windowDurationMins: null,
        planType: "Muse Code High Usage",
        label: "Session window",
      }),
      expect.objectContaining({
        rateLimitType: "seven_day",
        providerType: "muse-code",
        status: "allowed",
        utilization: 0.125,
        resetsAt: new Date(1797206400000).toISOString(),
        windowDurationMins: 10_080,
        planType: "Muse Code High Usage",
        label: "Weekly limit",
      }),
    ]));

    service.recordMuseUsage("muse-1", {
      tier: "Muse Code High Usage",
      weekly: { usedPercent: 100, resetsAtMs: 1797206400000 },
    });
    const pruned = service.listForUser(["muse-1"]);
    expect(pruned).toHaveLength(1);
    expect(pruned[0]).toMatchObject({ rateLimitType: "seven_day", status: "rejected", utilization: 1 });
  });

});
