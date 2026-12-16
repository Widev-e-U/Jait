import { describe, it, expect, vi, afterEach } from "vitest";
import {
  sleep,
  sleepUntilAborted,
  isRecord,
  asRecord,
  asRecordOrNull,
  asRecordOrEmpty,
  errorMessage,
  escapeRegExp,
  parsePositiveInteger,
} from "./small-utils.js";

describe("sleep", () => {
  it("resolves after the requested delay", async () => {
    const start = Date.now();
    await sleep(20);
    expect(Date.now() - start).toBeGreaterThanOrEqual(15);
  });
});

describe("sleepUntilAborted", () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it("resolves immediately when the signal is already aborted", async () => {
    const controller = new AbortController();
    controller.abort();
    const start = Date.now();
    await sleepUntilAborted(10_000, controller.signal);
    expect(Date.now() - start).toBeLessThan(1000);
  });

  it("resolves early when aborted mid-sleep", async () => {
    const controller = new AbortController();
    const pending = sleepUntilAborted(10_000, controller.signal);
    controller.abort();
    const start = Date.now();
    await pending;
    expect(Date.now() - start).toBeLessThan(1000);
  });

  it("resolves after the delay when never aborted (no signal)", async () => {
    const start = Date.now();
    await sleepUntilAborted(20);
    expect(Date.now() - start).toBeGreaterThanOrEqual(15);
  });

  it("removes its abort listener after finishing", async () => {
    const controller = new AbortController();
    const removeSpy = vi.spyOn(controller.signal, "removeEventListener");
    await sleepUntilAborted(1, controller.signal);
    expect(removeSpy).toHaveBeenCalledWith("abort", expect.any(Function));
  });
});

describe("isRecord / asRecord variants", () => {
  it("accepts plain objects", () => {
    const value = { a: 1 };
    expect(isRecord(value)).toBe(true);
    expect(asRecord(value)).toBe(value);
    expect(asRecordOrNull(value)).toBe(value);
    expect(asRecordOrEmpty(value)).toBe(value);
  });

  it("rejects null, arrays, and primitives (previous local copies excluded arrays)", () => {
    for (const value of [null, undefined, [], [1, 2], "text", 42, true]) {
      expect(isRecord(value)).toBe(false);
      expect(asRecord(value)).toBeUndefined();
      expect(asRecordOrNull(value)).toBeNull();
      expect(asRecordOrEmpty(value)).toEqual({});
    }
  });

  it("accepts class instances and Object.create(null) like the previous copies did", () => {
    class Box {
      x = 1;
    }
    expect(isRecord(new Box())).toBe(true);
    expect(isRecord(Object.create(null))).toBe(true);
  });
});

describe("errorMessage", () => {
  it("returns the message for Error instances", () => {
    expect(errorMessage(new Error("boom"))).toBe("boom");
    expect(errorMessage(new TypeError("bad type"))).toBe("bad type");
  });

  it("stringifies non-Error values when no fallback is given", () => {
    expect(errorMessage("oops")).toBe("oops");
    expect(errorMessage(42)).toBe("42");
    expect(errorMessage(null)).toBe("null");
    expect(errorMessage(undefined)).toBe("undefined");
  });

  it("uses the fallback for non-Error values only", () => {
    expect(errorMessage("oops", "Unknown error")).toBe("Unknown error");
    expect(errorMessage(null, "Unknown error")).toBe("Unknown error");
    expect(errorMessage(new Error("boom"), "Unknown error")).toBe("boom");
  });
});

describe("escapeRegExp", () => {
  it("escapes all regex metacharacters", () => {
    expect(escapeRegExp("a.b*c+d?e^f$g{h}i(j)k|l[m]n\\o")).toBe("a\\.b\\*c\\+d\\?e\\^f\\$g\\{h\\}i\\(j\\)k\\|l\\[m\\]n\\\\o");
  });

  it("round-trips: escaped pattern matches only the literal string", () => {
    const literal = "127.0.0.1:8080 (test) [x]";
    expect(new RegExp(`^${escapeRegExp(literal)}$`).test(literal)).toBe(true);
    expect(new RegExp(`^${escapeRegExp(literal)}$`).test("127x0x0x1:8080 (test) [x]")).toBe(false);
  });

  it("leaves plain text and empty string unchanged", () => {
    expect(escapeRegExp("hello world")).toBe("hello world");
    expect(escapeRegExp("")).toBe("");
  });
});

describe("parsePositiveInteger", () => {
  it("parses valid positive integers", () => {
    expect(parsePositiveInteger("42", 7)).toBe(42);
    expect(parsePositiveInteger(" 15 ", 7)).toBe(15);
  });

  it("falls back for missing, zero, negative, and unparseable input", () => {
    expect(parsePositiveInteger(undefined, 7)).toBe(7);
    expect(parsePositiveInteger("", 7)).toBe(7);
    expect(parsePositiveInteger("0", 7)).toBe(7);
    expect(parsePositiveInteger("-5", 7)).toBe(7);
    expect(parsePositiveInteger("abc", 7)).toBe(7);
  });

  it("preserves parseInt prefix semantics like the previous copies", () => {
    expect(parsePositiveInteger("12abc", 7)).toBe(12);
    expect(parsePositiveInteger("3.9", 7)).toBe(3);
  });
});
