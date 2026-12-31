import { createHash } from "node:crypto";
import { describe, expect, test, vi } from "vitest";
import {
  emitOsc7577Clear,
  emitOsc7577Session,
  formatOsc7577Clear,
  formatOsc7577Resume,
} from "./osc7577.js";

describe("OSC 7577 Program Resume protocol", () => {
  const token = "dummy-token-replace-me";
  const timeSec = 1795543200;

  test("produces byte-exact signed resume and clear sequences matching the published vectors", () => {
    const clear = formatOsc7577Clear({ pid: 74877, timeSec, token });
    expect(clear).toBe(
      "\x1b]7577;pid=74877:time=1795543200:clear=1:mac=c30603369f98fef581a4098be889175b0c74f0641e49f8b25f4326cb38f97c93\x1b\\",
    );
    const lazygit = formatOsc7577Resume(["lazygit"], {
      pid: 74877,
      timeSec,
      token,
      cwd: "/home/user/src/project",
    });
    expect(lazygit).toBe(
      "\x1b]7577;pid=74877:time=1795543200:argv=bGF6eWdpdA==:cwd=L2hvbWUvdXNlci9zcmMvcHJvamVjdA==:mac=35cb909805c380336efd3689a125acc774a9dec8422a1d21492ebec06ca758e1\x1b\\",
    );
  });

  test("omits output when OSC7577_TOKEN is absent and signs jait session commands when present", () => {
    vi.stubEnv("OSC7577_TOKEN", "");
    try {
      const written: string[] = [];
      expect(emitOsc7577Session("sess_123", (s) => written.push(s))).toBe(false);
      expect(emitOsc7577Clear((s) => written.push(s))).toBe(false);
      expect(written).toEqual([]);
    } finally {
      vi.unstubAllEnvs();
    }

    const written: string[] = [];
    expect(
      emitOsc7577Session("sess_123", (s) => written.push(s), {
        pid: 4242,
        timeSec,
        token,
        cwd: "/work/repo",
      }),
    ).toBe(true);
    expect(written).toHaveLength(1);
    const body =
      `pid=4242:time=${timeSec}:argv=` +
      [Buffer.from("jait").toString("base64"), Buffer.from("--session").toString("base64"), Buffer.from("sess_123").toString("base64")].join(",") +
      `:cwd=${Buffer.from("/work/repo").toString("base64")}`;
    const mac = createHash("sha256").update(`${body}:${token}`).digest("hex");
    expect(written[0]).toBe(`\x1b]7577;${body}:mac=${mac}\x1b\\`);
    expect(written[0]).not.toContain(token);
  });

  test("rejects unsafe session ids and control characters", () => {
    const written: string[] = [];
    expect(emitOsc7577Session("../evil", (s) => written.push(s), { token })).toBe(false);
    expect(formatOsc7577Resume(["jait", "bad\narg"], { token })).toBeUndefined();
    expect(written).toEqual([]);
  });
});
