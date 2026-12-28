import { afterEach, describe, expect, it, vi } from "vitest";
import { requestBrowserApproval, savedBrowserApprovalIsActive } from "../bin/node-browser-approval.mjs";

vi.mock("node:timers/promises", () => ({
  setTimeout: vi.fn().mockResolvedValue(undefined),
}));

const base = new URL("https://gateway.example/");
const device = { id: "fixture-node", name: "Fixture node", platform: "linux", capabilities: ["filesystem", "terminal"] };
const pollToken = "jait-pair-fixture_terminal_secret";
const requestId = "fixture-approval";
const credential = "jait-node-fixture";
const chatToken = "jait-terminal-chat-fixture";

function gatewayReplies(decision: { status: "approved"; credential: string; chatToken: string } | { status: "denied" }) {
  const started = {
    requestId,
    pollToken,
    expiresAt: Math.floor(Date.now() / 1000) + 60,
  };
  const fetch = vi.fn()
    .mockResolvedValueOnce(Response.json(started))
    .mockResolvedValueOnce(Response.json({ status: "pending" }))
    .mockResolvedValueOnce(Response.json(decision));
  vi.stubGlobal("fetch", fetch);
  return fetch;
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("terminal browser approval", () => {
  it("prints the approval link and keeps the polling secret and credentials private", async () => {
    const output = vi.spyOn(console, "error").mockImplementation(() => {});
    const fetch = gatewayReplies({ status: "approved", credential, chatToken });

    await expect(requestBrowserApproval(base, device, new AbortController().signal))
      .resolves.toEqual({ credential, chatToken });
    expect(fetch).toHaveBeenNthCalledWith(1, new URL("api/nodes/pairing", base), expect.objectContaining({
      method: "POST",
      body: JSON.stringify(device),
      headers: { "content-type": "application/json" },
      redirect: "error",
    }));
    expect(fetch).toHaveBeenNthCalledWith(3, new URL(`api/nodes/pairing/${requestId}/poll`, base), expect.objectContaining({
      method: "POST",
      credentials: "omit",
      headers: { authorization: `Bearer ${pollToken}` },
      redirect: "error",
    }));
    const instructions = output.mock.calls.flat().join("\n");
    expect(instructions).toContain(`https://gateway.example/node-pairing?requestId=${requestId}`);
    expect(instructions).not.toContain("Confirmation code");
    for (const secret of [pollToken, credential, chatToken]) expect(instructions).not.toContain(secret);
  });

  it.each([401, 404, 405])("uses terminal sign-in when the initial probe receives HTTP %i", async (status) => {
    const fetch = vi.fn().mockResolvedValue(new Response(null, { status }));
    vi.stubGlobal("fetch", fetch);

    await expect(requestBrowserApproval(base, device, new AbortController().signal))
      .resolves.toBeUndefined();
    expect(fetch).toHaveBeenCalledOnce();
  });

  it("ends the setup when the browser denies the request", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const fetch = gatewayReplies({ status: "denied" });

    await expect(requestBrowserApproval(base, device, new AbortController().signal))
      .rejects.toThrow("Node approval was denied in the browser.");
    expect(fetch).toHaveBeenCalledTimes(3);
  });
});

describe("saved terminal approval", () => {
  it.each([[200, true], [401, false], [403, false]] as const)(
    "checks scoped settings with the chat token (HTTP %i)",
    async (status, active) => {
      const fetch = vi.fn().mockResolvedValue(new Response(null, { status }));
      vi.stubGlobal("fetch", fetch);
      await expect(savedBrowserApprovalIsActive(base, chatToken, new AbortController().signal))
        .resolves.toBe(active);
      expect(fetch).toHaveBeenCalledTimes(1);
      const request = new Request(...fetch.mock.calls[0] as [URL, RequestInit]);
      expect(request.url).toBe(new URL("api/terminal-chat/auth/settings", base).href);
      expect(request.method).toBe("GET");
      expect(request.redirect).toBe("error");
      expect(request.credentials).toBe("omit");
      expect(request.headers.get("authorization")).toBe(`Bearer ${chatToken}`);
    },
  );

  it("reports a server error separately from revoked approval", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response(null, { status: 503 })));
    await expect(savedBrowserApprovalIsActive(base, chatToken, new AbortController().signal))
      .rejects.toThrow("HTTP 503");
  });
});
