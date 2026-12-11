import {afterEach, expect, it, vi} from "vitest";
import {runAgentLoop} from "../tools/agent-loop.js";
import {callJaitLlmCompletion} from "./jait-llm.js";
afterEach(() => vi.unstubAllGlobals());
const llm = {backend: "opencode-go" as const, openaiBaseUrl: "https://opencode.ai/zen/go/v1", openaiApiKey: "go-key", openaiModel: "glm-5.2", contextWindow: 128000};
it("identifies Jait and sends its conversation ID on Go streaming requests", async () => {
  const fetcher = vi.fn(async () => new Response('data: {"choices":[{"delta":{"content":"done"},"finish_reason":"stop"}]}\n\ndata: [DONE]\n\n', {headers:{"content-type":"text/event-stream"}}));
  vi.stubGlobal("fetch", fetcher);
  const result = await runAgentLoop({llm, sessionId:"go-conversation", history:[{role:"user",content:"Check code"}], toolSchemas:[], hasTools:false, abort:new AbortController()}, async () => ({ok:true,message:"ok"}));
  expect(result.content).toBe("done");
  const headers = new Headers(fetcher.mock.calls[0]?.[1]?.headers);
  expect(headers.get("x-opencode-session")).toBe("go-conversation");
  expect(headers.get("user-agent")).toMatch(/^jait\//);
});
it("sends session metadata on auxiliary Go completions too", async () => {
  const fetcher=vi.fn(async () => new Response(JSON.stringify({choices:[{message:{content:"Title"}}]})));
  vi.stubGlobal("fetch",fetcher);
  await callJaitLlmCompletion(llm,[{role:"user",content:"Name the code change"}],{sessionId:"go-title"});
  expect(new Headers(fetcher.mock.calls[0]?.[1]?.headers).get("x-opencode-session")).toBe("go-title");
});
it("falls back to the model-implied reasoning effort when a turn chooses none", async () => {
  const fetcher = vi.fn(async () => new Response('data: {"choices":[{"delta":{"content":"done"},"finish_reason":"stop"}]}\n\ndata: [DONE]\n\n', {headers:{"content-type":"text/event-stream"}}));
  vi.stubGlobal("fetch", fetcher);
  await runAgentLoop({llm: {...llm, openaiModel: "muse-ember-1.1-free", reasoningEffort: "max"}, sessionId:"go-variant", history:[{role:"user",content:"Check code"}], toolSchemas:[], hasTools:false, abort:new AbortController()}, async () => ({ok:true,message:"ok"}));
  const body = JSON.parse(String(fetcher.mock.calls[0]?.[1]?.body));
  expect(body.model).toBe("muse-ember-1.1-free");
  expect(body.reasoning_effort).toBe("max");
});
it("lets an explicit turn effort override the model-implied effort", async () => {
  const fetcher = vi.fn(async () => new Response('data: {"choices":[{"delta":{"content":"done"},"finish_reason":"stop"}]}\n\ndata: [DONE]\n\n', {headers:{"content-type":"text/event-stream"}}));
  vi.stubGlobal("fetch", fetcher);
  await runAgentLoop({llm: {...llm, openaiModel: "muse-ember-1.1-free", reasoningEffort: "max"}, sessionId:"go-variant-override", history:[{role:"user",content:"Check code"}], toolSchemas:[], hasTools:false, abort:new AbortController(), auth:{reasoningEffort:"low"}}, async () => ({ok:true,message:"ok"}));
  const body = JSON.parse(String(fetcher.mock.calls[0]?.[1]?.body));
  expect(body.reasoning_effort).toBe("low");
});
