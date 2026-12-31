import { createHash } from "node:crypto";
import { isAbsolute } from "node:path";

export interface Osc7577Options {
  pid?: number;
  timeSec?: number;
  token?: string;
  cwd?: string;
}

function hasControlChar(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code <= 0x1f || code === 0x7f) return true;
  }
  return false;
}

function validToken(token: string | undefined): token is string {
  return typeof token === "string" && token.length > 0 && !hasControlChar(token);
}

function encodeBase64(value: string): string {
  return Buffer.from(value, "utf8").toString("base64");
}

function signBody(body: string, token: string): string {
  return createHash("sha256").update(`${body}:${token}`, "utf8").digest("hex");
}

/**
 * Build a signed OSC 7577 Program Resume escape sequence.
 * Returns undefined when OSC7577_TOKEN is unset or invalid, or when argv is empty.
 */
export function formatOsc7577Resume(
  argv: readonly string[],
  options: Osc7577Options = {},
): string | undefined {
  const token = options.token ?? process.env.OSC7577_TOKEN;
  if (!validToken(token) || argv.length === 0 || argv.length > 64) return undefined;
  const pid = options.pid ?? process.pid;
  if (!Number.isInteger(pid) || pid <= 0) return undefined;
  const timeSec = options.timeSec ?? Math.floor(Date.now() / 1000);
  if (!Number.isInteger(timeSec) || timeSec <= 0) return undefined;
  for (const arg of argv) {
    if (hasControlChar(arg)) return undefined;
  }
  const encodedArgv = argv.map(encodeBase64).join(",");
  const parts = [`pid=${pid}`, `time=${timeSec}`, `argv=${encodedArgv}`];
  const cwd = options.cwd;
  if (cwd && isAbsolute(cwd) && !hasControlChar(cwd)) {
    parts.push(`cwd=${encodeBase64(cwd)}`);
  }
  const body = parts.join(":");
  const mac = signBody(body, token);
  const sequence = `\x1b]7577;${body}:mac=${mac}\x1b\\`;
  return Buffer.byteLength(sequence, "utf8") <= 8192 ? sequence : undefined;
}

/** Build a signed OSC 7577 clear sequence for clean program exit. */
export function formatOsc7577Clear(options: Osc7577Options = {}): string | undefined {
  const token = options.token ?? process.env.OSC7577_TOKEN;
  if (!validToken(token)) return undefined;
  const pid = options.pid ?? process.pid;
  if (!Number.isInteger(pid) || pid <= 0) return undefined;
  const timeSec = options.timeSec ?? Math.floor(Date.now() / 1000);
  if (!Number.isInteger(timeSec) || timeSec <= 0) return undefined;
  const body = `pid=${pid}:time=${timeSec}:clear=1`;
  const mac = signBody(body, token);
  return `\x1b]7577;${body}:mac=${mac}\x1b\\`;
}

/** Emit a signed OSC 7577 resume sequence for a Jait chat session. */
export function emitOsc7577Session(
  sessionId: string,
  write: (sequence: string) => void,
  options: Osc7577Options = {},
): boolean {
  if (!/^[A-Za-z0-9_-]{1,256}$/.test(sessionId)) return false;
  const sequence = formatOsc7577Resume(["jait", "--session", sessionId], {
    cwd: process.cwd(),
    ...options,
  });
  if (!sequence) return false;
  write(sequence);
  return true;
}

/** Emit a signed OSC 7577 clear sequence when leaving cleanly. */
export function emitOsc7577Clear(
  write: (sequence: string) => void,
  options: Osc7577Options = {},
): boolean {
  const sequence = formatOsc7577Clear(options);
  if (!sequence) return false;
  write(sequence);
  return true;
}
