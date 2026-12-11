/**
 * QA / SECURITY adversarial review of OpenCode-style `#variant` model
 * selection for the TypeScript Jait provider (Bugzilla slice, test-only).
 *
 * Happy-path coverage already lives in jait-llm.test.ts. This file pins the
 * edges that coverage does NOT reach. Several cases below are EXPECTED to
 * FAIL against current production code — each is a proven bug report for the
 * integration owner, with the file:line root cause named in the test.
 * Passing tests here pin behavior that must not regress.
 *
 * Slice constraints: TypeScript only, no production edits from this file.
 */
import {
  decodeJaitModelId,
  encodeJaitModelId,
  serializeJaitBackendInstances,
} from "@jait/shared";
import { describe, expect, it } from "vitest";
import {
  REASONING_EFFORT_VALUES,
  type ReasoningEffort,
} from "./users.js";
import {
  JaitConfigError,
  resolveJaitLlmConfig,
  splitJaitModelVariant,
} from "./jait-llm.js";

const config = {
  port: 0,
  wsPort: 0,
  host: "127.0.0.1",
  logLevel: "silent",
  corsOrigin: "*",
  nodeEnv: "test",
  jwtSecret: "test",
  llmProvider: "ollama" as const,
  ollamaUrl: "http://127.0.0.1:11434",
  ollamaModel: "dummy",
  openaiApiKey: "",
  openaiModel: "gpt-4o",
  openaiBaseUrl: "https://api.openai.com/v1",
  contextWindow: 128000,
  hookSecret: "test",
  heartbeatCron: "* * * * *",
  whisperUrl: "http://127.0.0.1:8178",
};

const GO_KEYS = { OPENCODE_GO_API_KEY: "go-key" };

function goResolve(requestedModel: string) {
  return resolveJaitLlmConfig({
    config,
    apiKeys: GO_KEYS,
    requestedModel,
    jaitBackend: "opencode-go",
  });
}

function goInstanceKeys(baseUrl = "https://opencode.ai/zen/go/v1") {
  return {
    JAIT_BACKEND_INSTANCES: serializeJaitBackendInstances([
      { id: "go", type: "opencode-go", name: "Go", baseUrl, apiKey: "go-key" },
    ]),
  };
}

describe("splitJaitModelVariant (unit)", () => {
  it("strips every known variant, cheapest first", () => {
    for (const v of ["minimal", "low", "medium", "high", "xhigh", "max"] as const) {
      expect(splitJaitModelVariant(`m#${v}`)).toEqual({ model: "m", variant: v });
    }
  });

  it("lowercases the suffix: #MAX / #Max / #HIGH all split", () => {
    expect(splitJaitModelVariant("m#MAX")).toEqual({ model: "m", variant: "max" });
    expect(splitJaitModelVariant("m#Max")).toEqual({ model: "m", variant: "max" });
    expect(splitJaitModelVariant("m#HIGH")).toEqual({ model: "m", variant: "high" });
  });

  it("unknown suffixes pass through untouched (#turbo)", () => {
    expect(splitJaitModelVariant("m#turbo")).toEqual({ model: "m#turbo" });
    expect(splitJaitModelVariant("m#maxx")).toEqual({ model: "m#maxx" });
  });

  it("trailing / empty # passes through untouched", () => {
    expect(splitJaitModelVariant("m#")).toEqual({ model: "m#" });
    expect(splitJaitModelVariant("#max")).toEqual({ model: "#max" });
    expect(splitJaitModelVariant("m#max#")).toEqual({ model: "m#max#" });
  });

  it("splits on the LAST hash only", () => {
    expect(splitJaitModelVariant("a#b#max")).toEqual({ model: "a#b", variant: "max" });
  });

  it("does NOT trim the suffix: '#max ' and '# max' stay literal (fail-closed only via backend 404)", () => {
    expect(splitJaitModelVariant("m#max ")).toEqual({ model: "m#max " });
    expect(splitJaitModelVariant("m# max")).toEqual({ model: "m# max" });
  });
});

describe("resolveJaitLlmConfig — Go variant wiring", () => {
  it("direct #max: stripped from wire model, carried as reasoningEffort=max", () => {
    const llm = goResolve("muse-ember-1.1-free#max");
    expect(llm.openaiModel).toBe("muse-ember-1.1-free");
    expect(llm.reasoningEffort).toBe("max");
    expect(llm.openaiModel).not.toContain("#");
  });

  it("uppercase #MAX resolves identically to #max (case-insensitive suffix)", () => {
    const llm = goResolve("muse-ember-1.1-free#MAX");
    expect(llm.openaiModel).toBe("muse-ember-1.1-free");
    expect(llm.reasoningEffort).toBe("max");
  });

  it("URL-encoded %23 in a BARE model id never splits (%23 is not '#')", () => {
    const llm = goResolve("muse-ember-1.1-free%23max");
    expect(llm.openaiModel).toBe("muse-ember-1.1-free%23max");
    expect(llm.reasoningEffort).toBeUndefined();
  });

  it("jait:// routed %23max round-trips exactly once: decode -> split -> effort", () => {
    const encoded = encodeJaitModelId("opencode-go", "go", "muse-ember-1.1-free#max");
    expect(decodeJaitModelId(encoded)?.model).toBe("muse-ember-1.1-free#max");
    const llm = resolveJaitLlmConfig({
      config,
      apiKeys: goInstanceKeys(),
      requestedModel: encoded,
    });
    expect(llm.openaiModel).toBe("muse-ember-1.1-free");
    expect(llm.reasoningEffort).toBe("max");
    expect(llm.openaiModel).not.toContain("%23");
  });

  it("double-encoded %2523max does NOT decode into a variant (no double-decode)", () => {
    const llm = resolveJaitLlmConfig({
      config,
      apiKeys: goInstanceKeys(),
      requestedModel: encodeJaitModelId("opencode-go", "go", "muse-ember-1.1-free%23max"),
    });
    expect(llm.openaiModel).toBe("muse-ember-1.1-free%23max");
    expect(llm.reasoningEffort).toBeUndefined();
  });

  it("unknown #turbo on Go passes through verbatim and sets no effort (pinned)", () => {
    const llm = goResolve("muse-ember-1.1-free#turbo");
    expect(llm.openaiModel).toBe("muse-ember-1.1-free#turbo");
    expect(llm.reasoningEffort).toBeUndefined();
  });

  it("trailing '#' on Go passes through verbatim (pinned)", () => {
    const llm = goResolve("muse-ember-1.1-free#");
    expect(llm.openaiModel).toBe("muse-ember-1.1-free#");
    expect(llm.reasoningEffort).toBeUndefined();
  });

  it("#variant on a NON-Go backend is untouched: no split, no effort (pinned)", () => {
    const openai = resolveJaitLlmConfig({
      config,
      apiKeys: { OPENAI_API_KEY: "k" },
      requestedModel: "gpt-5#max",
      jaitBackend: "openai",
    });
    expect(openai.openaiModel).toBe("gpt-5#max");
    expect(openai.reasoningEffort).toBeUndefined();

    const gemini = resolveJaitLlmConfig({
      config,
      apiKeys: { GEMINI_API_KEY: "k" },
      requestedModel: "gemini-2.5-pro#max",
      jaitBackend: "gemini",
    });
    expect(gemini.openaiModel).toBe("gemini-2.5-pro#max");
    expect(gemini.reasoningEffort).toBeUndefined();
  });

  it("Go instance default model carrying a variant also splits (routedInstance.model path)", () => {
    const llm = resolveJaitLlmConfig({
      config,
      apiKeys: {
        JAIT_BACKEND_INSTANCES: serializeJaitBackendInstances([
          {
            id: "go",
            type: "opencode-go",
            name: "Go",
            baseUrl: "https://opencode.ai/zen/go/v1",
            apiKey: "go-key",
            model: "muse-ember-1.1-free#max",
          },
        ]),
      },
      requestedModel: encodeJaitModelId("opencode-go", "go", "muse-ember-1.1-free#max"),
    });
    expect(llm.openaiModel).toBe("muse-ember-1.1-free");
    expect(llm.reasoningEffort).toBe("max");
  });
});

describe("Claude ACP-only aliases must never reach an HTTP backend", () => {
  it.each(["default", "sonnet", "opus", "haiku", "fable", "opusplan"])(
    "bare alias %j fails fast on Go",
    (alias) => {
      expect(() => goResolve(alias)).toThrow(JaitConfigError);
    },
  );

  it.each(["default", "sonnet", "opus"])(
    "bare alias %j fails fast on OpenAI / Ollama",
    (alias) => {
      expect(() =>
        resolveJaitLlmConfig({ config, apiKeys: { OPENAI_API_KEY: "k" }, requestedModel: alias, jaitBackend: "openai" }),
      ).toThrow(JaitConfigError);
      expect(() =>
        resolveJaitLlmConfig({ config, requestedModel: alias, jaitBackend: "ollama" }),
      ).toThrow(JaitConfigError);
    },
  );

  it.each(["sonnet", "opus", "default", "haiku"])(
    "BUG (expected fail): alias+%j variant suffix must not bypass the alias guard on Go",
    (alias) => {
      // Root cause: the ACP_ONLY_MODEL_ALIASES guard at jait-llm.ts:232 runs
      // on the UNSPLIT model, before splitJaitModelVariant's only Go call site
      // (~jait-llm.ts:324). "sonnet#max" !== "sonnet", so the guard misses,
      // the split then yields wire model "sonnet" + effort "max", and the
      // Claude-CLI alias leaks to the Go HTTP backend — exactly the silent
      // swarm-delegation failure the guard exists to prevent.
      expect(() => goResolve(`${alias}#max`)).toThrow(JaitConfigError);
    },
  );

  it("BUG (expected fail): uppercase alias+variant bypass on Ollama", () => {
    expect(() =>
      resolveJaitLlmConfig({ config, requestedModel: "OPUS#MAX", jaitBackend: "ollama" }),
    ).toThrow(JaitConfigError);
  });

  it("routed jait:// alias also fails fast (decoded model hits the same guard)", () => {
    expect(() =>
      resolveJaitLlmConfig({
        config,
        apiKeys: goInstanceKeys(),
        requestedModel: encodeJaitModelId("opencode-go", "go", "opus"),
      }),
    ).toThrow(JaitConfigError);
  });
});

describe("account effort enum vs #variant vocabulary (P0 #max persistence gap)", () => {
  it("BUG (expected fail): 'max' and 'xhigh' variants must be persistable account efforts", () => {
    // Root cause: users.ts:14-16 caps ReasoningEffort / REASONING_EFFORT_
    // VALUES at minimal|low|medium|high. A turn-level #max/#xhigh selection
    // can therefore never survive settings/thread persistence — updateUserSettings
    // (users.ts:290) and auth.ts:242 coerce unknown values to null, silently
    // downgrading a max-effort profile on next turn.
    expect(REASONING_EFFORT_VALUES.has("max" as ReasoningEffort)).toBe(true);
    expect(REASONING_EFFORT_VALUES.has("xhigh" as ReasoningEffort)).toBe(true);
  });

  it("every shared effort the splitter can produce in the overlap is a valid variant name", () => {
    for (const v of ["minimal", "low", "medium", "high"] as const) {
      expect(splitJaitModelVariant(`m#${v}`).variant).toBe(v);
    }
  });
});

describe("backend URL safety (SSRF / consent regression pins)", () => {
  it("Go instance baseUrl is preserved verbatim (pin: no outbound-URL validation exists today)", () => {
    // Pinned exposure: a configured instance pointing at a link-local/cloud-
    // metadata address is honored with the instance API key attached. Any
    // future fix must add an outbound-URL guard; until then this test makes
    // the behavior explicit so it cannot change silently.
    const llm = resolveJaitLlmConfig({
      config,
      apiKeys: goInstanceKeys("http://169.254.169.254/latest"),
      requestedModel: encodeJaitModelId("opencode-go", "go", "muse-ember-1.1-free#max"),
    });
    expect(llm.openaiBaseUrl).toBe("http://169.254.169.254/latest");
    expect(llm.openaiModel).toBe("muse-ember-1.1-free");
    expect(llm.reasoningEffort).toBe("max");
  });

  it("loopback Ollama URL resolution is unchanged for variant-bearing models (no silent rewrite)", () => {
    const llm = resolveJaitLlmConfig({
      config,
      requestedModel: "qwen3#max",
      jaitBackend: "ollama",
    });
    expect(llm.openaiBaseUrl).toBe("http://127.0.0.1:11434/v1");
    expect(llm.openaiModel).toBe("qwen3#max");
  });
});

// NOTE (reasoning-only / max_tokens burn): the agent loop's recovery for a
// thinking-only response ("You produced reasoning but no answer...") and its
// finish_reason="length" auto-continue (MAX_LENGTH_CONTINUATIONS=3) live in
// agent-loop.ts, which has no unit harness for this slice. The provider-side
// half is covered by jait-llm.test.ts callJaitLlmCompletion error-content
// handling. Loop-level reproduction belongs with the loop owner — see the
// final report's remaining-gaps section rather than a fake unit test here.
