import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createWebFetchTool, createWebSearchTool } from "./browser-tools.js";
import { createWebTool } from "./core/web.js";
const context = { sessionId: "web-tests", actionId: "web-action", projectRoot: "/project", requestedBy: "test" };
const fetch = vi.fn();
beforeEach(() => { fetch.mockReset(); vi.stubGlobal("fetch", fetch); vi.stubEnv("WEB_FETCH_IGNORE_TLS_ERRORS", "false"); vi.stubEnv("OPENAI_BASE_URL", ""); });
afterEach(() => { vi.unstubAllGlobals(); vi.unstubAllEnvs(); });
describe("web.fetch", () => {
  it("returns HTTP status and bounded page content", async () => {
    fetch.mockResolvedValue(new Response("Inventory fixture page", { headers: { "Content-Type": "text/plain" } }));
    expect(await createWebFetchTool().execute({ url: "https://example.com/", maxBytes: 9 }, context)).toMatchObject({
      ok: true, data: { url: "https://example.com/", status: 200, body: "Inventory", insecureTlsUsed: false },
    });
  });
  it.each(["http://127.0.0.1/", "http://169.254.169.254/", "file:///etc/passwd"])("blocks disallowed target %s before fetching", async (url) => {
    await expect(createWebFetchTool().execute({ url }, context)).rejects.toThrow();
    expect(fetch).not.toHaveBeenCalled();
  });
  it("does not report HTTP failures as success", async () => {
    fetch.mockResolvedValue(new Response("Unavailable", { status: 503 }));
    expect(await createWebFetchTool().execute({ url: "https://example.com/" }, context)).toMatchObject({ ok: false, data: { status: 503 } });
  });
  it("returns a network error instead of throwing", async () => {
    fetch.mockRejectedValue(new Error("Network offline"));
    expect(await createWebFetchTool().execute({ url: "https://example.com/" }, context)).toMatchObject({ ok: false, message: "Fetch failed: Network offline" });
  });
  it("honors cancellation without contacting a server", async () => {
    expect(await createWebFetchTool().execute({ url: "https://example.com/" }, { ...context, signal: AbortSignal.abort() })).toEqual({ ok: false, message: "Cancelled" });
    expect(fetch).not.toHaveBeenCalled();
  });
});
describe("web.search", () => {
  it.each([
    ["brave", "BRAVE_API_KEY", 502, "<html>Bad gateway</html>"],
    ["perplexity", "PERPLEXITY_API_KEY", 429, '{"error":{"message":"Rate limit"}}'],
    ["grok", "XAI_API_KEY", 503, "Service unavailable"],
    ["gemini", "GEMINI_API_KEY", 403, '{"error":{"message":"Forbidden"}}'],
    ["kimi", "MOONSHOT_API_KEY", 401, '{"error":{"message":"Unauthorized"}}'],
  ] as const)("reports %s HTTP failures without parsing them as search results", async (provider, key, status, body) => {
    vi.stubEnv(key, "test-key");
    fetch.mockResolvedValue(new Response(body, { status }));

    const result = await createWebSearchTool().execute({ query: "asset inventory", provider }, context);

    expect(result).toMatchObject({
      ok: false,
      data: { provider, code: "upstream_http", status, query: "asset inventory", results: [] },
    });
    expect(result.message).toContain(`HTTP ${status}`);
  });
  it("reports both the requested provider and missing fallback credentials", async () => {
    for (const key of ["GEMINI_API_KEY", "OPENAI_API_KEY"]) vi.stubEnv(key, "");
    const result = await createWebSearchTool().execute({ query: "asset inventory", provider: "gemini" }, context);
    expect(result).toMatchObject({ ok: false, data: { requestedProvider: "gemini", provider: "openai", fallbackReason: "missing_provider_key", code: "missing_api_key" } });
    expect(result.message).toContain("Missing GEMINI_API_KEY");
    expect(result.message).toContain("Missing OPENAI_API_KEY");
    expect(fetch).not.toHaveBeenCalled();
  });
  it("auto prefers openai over perplexity via openrouter", async () => {
    for (const key of ["BRAVE_API_KEY", "PERPLEXITY_API_KEY", "XAI_API_KEY", "GEMINI_API_KEY", "MOONSHOT_API_KEY"]) vi.stubEnv(key, "");
    vi.stubEnv("OPENROUTER_API_KEY", "test-openrouter-key");
    vi.stubEnv("OPENAI_API_KEY", "test-openai-key");
    fetch.mockResolvedValue(new Response(JSON.stringify({
      output_text: "Inventory result",
      output: [{ action: { sources: [{ url: "https://example.com/inventory", title: "Inventory" }] } }],
    }), { headers: { "Content-Type": "application/json" } }));

    const result = await createWebSearchTool().execute({ query: "asset inventory" }, context);

    expect(result).toMatchObject({ ok: true, data: { provider: "openai", query: "asset inventory" } });
    expect(fetch).toHaveBeenCalledTimes(1);
    expect(String(fetch.mock.calls[0]?.[0])).toContain("api.openai.com");
  });
  it("auto still uses perplexity via openrouter when no openai key is configured", async () => {
    for (const key of ["BRAVE_API_KEY", "PERPLEXITY_API_KEY", "OPENAI_API_KEY", "XAI_API_KEY", "GEMINI_API_KEY", "MOONSHOT_API_KEY"]) vi.stubEnv(key, "");
    vi.stubEnv("OPENROUTER_API_KEY", "test-openrouter-key");
    fetch.mockResolvedValue(new Response(JSON.stringify({
      choices: [{ message: { content: "Inventory result" } }],
      citations: ["https://example.com/inventory"],
    }), { headers: { "Content-Type": "application/json" } }));

    const result = await createWebSearchTool().execute({ query: "asset inventory" }, context);

    expect(result).toMatchObject({ ok: true, data: { provider: "perplexity", query: "asset inventory" } });
    expect(String(fetch.mock.calls[0]?.[0])).toContain("openrouter.ai");
  });
  it("auto falls back to openai when the resolved provider fails upstream", async () => {
    for (const key of ["BRAVE_API_KEY", "OPENROUTER_API_KEY", "XAI_API_KEY", "GEMINI_API_KEY", "MOONSHOT_API_KEY"]) vi.stubEnv(key, "");
    vi.stubEnv("PERPLEXITY_API_KEY", "test-perplexity-key");
    vi.stubEnv("OPENAI_API_KEY", "test-openai-key");
    fetch
      .mockResolvedValueOnce(new Response(JSON.stringify({ error: { message: "Insufficient credits" } }), { status: 402, headers: { "Content-Type": "application/json" } }))
      .mockResolvedValueOnce(new Response(JSON.stringify({
        output_text: "Inventory result",
        output: [{ action: { sources: [{ url: "https://example.com/inventory", title: "Inventory" }] } }],
      }), { headers: { "Content-Type": "application/json" } }));

    const result = await createWebSearchTool().execute({ query: "asset inventory" }, context);

    expect(result).toMatchObject({
      ok: true,
      data: { provider: "openai", requestedProvider: "perplexity", fallbackReason: "upstream_http", query: "asset inventory" },
    });
    expect(result.message).toContain("falling back to openai");
    expect(fetch).toHaveBeenCalledTimes(2);
  });
  it("does not fall back when a provider was requested explicitly", async () => {
    for (const key of ["BRAVE_API_KEY", "OPENROUTER_API_KEY", "XAI_API_KEY", "GEMINI_API_KEY", "MOONSHOT_API_KEY"]) vi.stubEnv(key, "");
    vi.stubEnv("PERPLEXITY_API_KEY", "test-perplexity-key");
    vi.stubEnv("OPENAI_API_KEY", "test-openai-key");
    fetch.mockResolvedValue(new Response(JSON.stringify({ error: { message: "Insufficient credits" } }), { status: 402, headers: { "Content-Type": "application/json" } }));

    const result = await createWebSearchTool().execute({ query: "asset inventory", provider: "perplexity" }, context);

    expect(result).toMatchObject({ ok: false, data: { provider: "perplexity", code: "upstream_http", status: 402, query: "asset inventory", results: [] } });
    expect(fetch).toHaveBeenCalledTimes(1);
  });
  it("honors cancellation without sending API requests", async () => {
    expect(await createWebSearchTool().execute({ query: "asset inventory" }, { ...context, signal: AbortSignal.abort() })).toEqual({ ok: false, message: "Cancelled" });
    expect(fetch).not.toHaveBeenCalled();
  });
});
describe("web", () => {
  it("infers fetch mode and delegates to the protected fetch path", async () => {
    fetch.mockResolvedValue(new Response("Inventory ready"));
    expect(await createWebTool().execute({ url: "https://example.com/" }, context)).toMatchObject({ ok: true, data: { body: "Inventory ready" } });
  });
  it("requires a query or URL", async () => {
    expect((await createWebTool().execute({}, context)).ok).toBe(false);
    expect(fetch).not.toHaveBeenCalled();
  });
});
