import { afterEach, describe, expect, it, vi } from "vitest";
import { createHomeAssistantAssistTool, createHomeAssistantStatesTool } from "./homeassistant-tools.js";
import type { ToolContext } from "./contracts.js";

function context(apiKeys: Record<string, string>): ToolContext {
  return {
    userId: "u1",
    sessionId: "s1",
    apiKeys,
    signal: new AbortController().signal,
  } as ToolContext;
}

afterEach(() => {
  vi.unstubAllGlobals();
  delete process.env["HA_URL"];
  delete process.env["HA_TOKEN"];
  delete process.env["HASS_URL"];
  delete process.env["HASS_TOKEN"];
});

describe("Home Assistant tools", () => {
  it.each([
    ["action_done", "Turned on the bedroom lights", true],
    ["query_answer", "The bedroom lights are on", true],
    ["error", "No exposed lights in Bedroom", false],
  ])("posts the targeted sentence to Assist and handles %s", async (response_type, speech, ok) => {
    const fetchMock = vi.fn().mockResolvedValue(Response.json({ response: { response_type, speech: { plain: { speech } } } }));
    vi.stubGlobal("fetch", fetchMock);
    const result = await createHomeAssistantAssistTool().execute(
      { text: "Turn on the bedroom lights", language: "en" },
      context({ HA_URL: "http://homeassistant.local:8123", HA_TOKEN: "test-token" }),
    );
    expect(result).toMatchObject({ ok, message: speech });
    expect(fetchMock).toHaveBeenCalledExactlyOnceWith(
      "http://homeassistant.local:8123/api/conversation/process",
      expect.objectContaining({
        method: "POST",
        headers: expect.objectContaining({ Authorization: "Bearer test-token" }),
        body: JSON.stringify({ text: "Turn on the bedroom lights", language: "en" }),
      }),
    );
  });

  it("uses the HA_URL and HA_TOKEN names exposed by Settings", async () => {
    const fetchMock = vi.fn().mockResolvedValue(new Response(JSON.stringify({
      entity_id: "person.alice",
      state: "home",
      attributes: { friendly_name: "Alice" },
    }), { status: 200 }));
    vi.stubGlobal("fetch", fetchMock);

    const result = await createHomeAssistantStatesTool().execute(
      { entity_id: "person.alice" },
      context({ HA_URL: "http://homeassistant.local:8123/", HA_TOKEN: "secret-token" }),
    );

    expect(result).toEqual(expect.objectContaining({ ok: true, message: "person.alice = home" }));
    expect(fetchMock).toHaveBeenCalledWith(
      "http://homeassistant.local:8123/api/states/person.alice",
      expect.objectContaining({
        headers: expect.objectContaining({ Authorization: "Bearer secret-token" }),
      }),
    );
  });

  it("keeps legacy HASS_URL and HASS_TOKEN environment support", async () => {
    process.env["HASS_URL"] = "http://legacy-ha:8123";
    process.env["HASS_TOKEN"] = "legacy-token";
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response("[]", { status: 200 })));

    const result = await createHomeAssistantStatesTool().execute({}, context({}));

    expect(result).toEqual(expect.objectContaining({ ok: true, message: "Fetched 0 entities from Home Assistant." }));
  });

  it("returns a settings-oriented error when credentials are missing", async () => {
    const result = await createHomeAssistantStatesTool().execute({}, context({}));
    expect(result).toEqual({ ok: false, message: "Home Assistant URL not configured. Set HA_URL in Settings → API keys." });
  });
});
