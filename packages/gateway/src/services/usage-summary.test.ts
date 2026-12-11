import { describe, expect, it } from "vitest";
import { humanizeProviderType, summarizeProviderUsage } from "./usage-summary.js";

describe("summarizeProviderUsage", () => {
  it("groups subscription limits by provider profile and puts Ollama under Jait backend", () => {
    const codexQuota = {
      accountId: "codex-1",
      rateLimitType: "five_hour",
      providerType: "codex",
      status: "allowed",
      utilization: 0.25,
      resetsAt: null,
      isUsingOverage: false,
      updatedAt: "2026-09-09T12:00:00.000Z",
      planType: "plus",
      windowDurationMins: 300,
      credits: null,
      models: [],
      activityCost: null,
    };
    const weeklyQuota = {
      ...codexQuota,
      rateLimitType: "seven_day",
      planType: "prolite",
      windowDurationMins: 10_080,
      updatedAt: "2026-09-09T12:15:00.000Z",
    };
    const ollamaQuota = {
      ...codexQuota,
      accountId: "jait-backend:ollama",
      providerType: "ollama",
      rateLimitType: "monthly",
      utilization: 0.4,
    };

    const result = summarizeProviderUsage(
      [
        {
          id: "codex-1",
          providerType: "codex",
          label: "Personal",
          nodeId: "gateway",
        },
        {
          id: "claude-1",
          providerType: "claude-code",
          label: "Work",
          nodeId: "laptop",
        },
        {
          id: "antigravity-1",
          providerType: "antigravity-acp",
          label: "Privat",
          nodeId: "gateway",
        },
      ],
      [codexQuota, weeklyQuota, ollamaQuota],
      {
        nodeNames: new Map([["laptop", "Windows PC"]]),
        quotaErrors: { "claude-1": "No live snapshot" },
        jaitBackendProfiles: [{
          id: "jait-backend:ollama",
          providerType: "ollama",
          providerLabel: "Ollama",
          profileLabel: "Local Ollama",
          quotaAccountId: "jait-backend:ollama",
        }],
      },
    );

    expect(result.profiles).toEqual([
      expect.objectContaining({
        id: "codex-1",
        providerLabel: "Codex",
        profileLabel: "Personal",
        locationLabel: "Gateway profile",
        nodeId: "gateway",
        nodeName: "Gateway",
        planType: "prolite",
        quotas: [weeklyQuota],
      }),
      expect.objectContaining({
        id: "claude-1",
        providerLabel: "Claude Code",
        profileLabel: "Work",
        locationLabel: "Remote profile",
        nodeId: "laptop",
        nodeName: "Windows PC",
        quotas: [],
        error: "No live snapshot",
      }),
      expect.objectContaining({
        id: "antigravity-1",
        providerLabel: "Google Antigravity",
        profileLabel: "Privat",
        locationLabel: "Gateway profile",
        quotas: [],
      }),
      expect.objectContaining({
        id: "jait-backend:ollama",
        providerLabel: "Ollama",
        profileLabel: "Local Ollama",
        locationLabel: "Jait backend",
        nodeId: "gateway",
        quotas: [ollamaQuota],
      }),
    ]);
  });

  it("labels and icons every provider type from definitions, with honest support flags", () => {
    const result = summarizeProviderUsage(
      [
        { id: "muse-1", providerType: "muse-code", label: "Privat", nodeId: "gateway" },
        { id: "future-1", providerType: "future-acp", label: "Work", nodeId: "gateway" },
        { id: "bare-1", providerType: "bare-agent", label: "Solo", nodeId: "gateway" },
      ],
      [],
      {
        providerTypeLabels: new Map([["future-acp", "Future Agent"]]),
        providerTypeIcons: new Map([["muse-code", "https://cdn.example.com/muse-code.svg"]]),
        usageSupportedTypes: new Set(["muse-code", "muse"]),
      },
    );

    expect(result.profiles).toEqual([
      expect.objectContaining({
        id: "muse-1",
        providerLabel: "Muse Code",
        iconUrl: "https://cdn.example.com/muse-code.svg",
        usageSupported: true,
        quotas: [],
      }),
      expect.objectContaining({
        id: "future-1",
        providerLabel: "Future Agent",
        iconUrl: null,
        usageSupported: false,
        quotas: [],
      }),
      expect.objectContaining({
        id: "bare-1",
        providerLabel: "Bare Agent",
        iconUrl: null,
        usageSupported: false,
        quotas: [],
      }),
    ]);
  });

  it("humanizes unknown provider types instead of leaking raw ids", () => {
    expect(humanizeProviderType("muse-code")).toBe("Muse Code");
    expect(humanizeProviderType("junie")).toBe("Junie");
    expect(humanizeProviderType("some_new-agent-acp")).toBe("Some New Agent");
  });
});
