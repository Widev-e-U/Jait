/**
 * File gates: artifact (a regular file exists), content (text checks on a file)
 * and json (the file parses and satisfies a schema subset). Deterministic and
 * read-only. Paths must resolve inside the task workspace, or the repository root
 * when the task has none.
 */
import { open, realpath, stat } from "node:fs/promises";
import { isAbsolute, relative, resolve, sep } from "node:path";
import type { VerificationCheck } from "@jait/shared/types";
import type { RepositoryService } from "../repositories.js";
import { checkJsonAgainstSchema } from "./json-schema-lite.js";
import type { VerificationRunInput, VerificationRunner } from "./orchestrator.js";
import { isNamedResourceKey, normalizeResourceKey, PROJECT_ROOT_KEY } from "./resources.js";

/** Content and json gates read at most this much of a file. */
const MAX_READ_BYTES = 4 * 1024 * 1024;

type Verdict = { passed: boolean; detail: string };
type FileCheck = Extract<VerificationCheck, { kind: "artifact" | "content" | "json" }>;

function isFileCheck(check: VerificationCheck): check is FileCheck {
  return check.kind === "artifact" || check.kind === "content" || check.kind === "json";
}

/** The real path of a regular file inside the gate's root, or a failing verdict. */
async function resolveGateFile(
  repositories: Pick<RepositoryService, "getById">,
  input: VerificationRunInput,
  rawPath: string,
): Promise<{ ok: true; file: string; size: number } | { ok: false; verdict: Verdict }> {
  const path = normalizeResourceKey(rawPath);
  if (!path || path === PROJECT_ROOT_KEY || isNamedResourceKey(path)) {
    return { ok: false, verdict: { passed: false, detail: "gate path must be a repository-relative file" } };
  }
  const repository = input.repoId ? repositories.getById(input.repoId) : undefined;
  if (!repository || repository.userId !== input.userId || repository.deviceId || !isAbsolute(repository.localPath)) {
    return { ok: false, verdict: { passed: false, detail: "an owned gateway-local repository is required" } };
  }
  try {
    // A task workspace is checked when present; it is a gateway-managed worktree of the same repository.
    const root = await realpath(input.workspacePath ?? repository.localPath);
    const file = await realpath(resolve(root, path));
    const fromRoot = relative(root, file);
    if (!fromRoot || fromRoot === ".." || fromRoot.startsWith(`..${sep}`) || isAbsolute(fromRoot)) {
      return { ok: false, verdict: { passed: false, detail: "file resolves outside the repository" } };
    }
    const metadata = await stat(file);
    if (!metadata.isFile()) return { ok: false, verdict: { passed: false, detail: `${path} must be a regular file` } };
    return { ok: true, file, size: metadata.size };
  } catch {
    input.signal.throwIfAborted();
    return { ok: false, verdict: { passed: false, detail: `${path} could not be found` } };
  }
}

async function readBounded(file: string): Promise<{ text: string; truncated: boolean }> {
  const handle = await open(file, "r");
  try {
    const buffer = Buffer.alloc(MAX_READ_BYTES + 1);
    const { bytesRead } = await handle.read(buffer, 0, buffer.length, 0);
    return {
      text: buffer.subarray(0, Math.min(bytesRead, MAX_READ_BYTES)).toString("utf8"),
      truncated: bytesRead > MAX_READ_BYTES,
    };
  } finally {
    await handle.close();
  }
}

function quote(value: string): string {
  return JSON.stringify(value.length > 80 ? `${value.slice(0, 80)}…` : value);
}

function checkContent(check: Extract<VerificationCheck, { kind: "content" }>, text: string, size: number): Verdict {
  const problems: string[] = [];
  if (check.minBytes !== undefined && size < check.minBytes) problems.push(`file has ${size} bytes, fewer than ${check.minBytes}`);
  for (const needle of check.contains ?? []) {
    if (!text.includes(needle)) problems.push(`missing ${quote(needle)}`);
  }
  for (const needle of check.notContains ?? []) {
    if (text.includes(needle)) problems.push(`must not contain ${quote(needle)}`);
  }
  if (check.matches !== undefined) {
    let pattern: RegExp;
    try {
      pattern = new RegExp(check.matches, "m");
    } catch {
      return { passed: false, detail: "matches is not a valid regular expression" };
    }
    if (!pattern.test(text)) problems.push(`does not match /${check.matches.slice(0, 80)}/`);
  }
  return problems.length === 0
    ? { passed: true, detail: `${check.path} satisfies the content checks` }
    : { passed: false, detail: `${check.path}: ${problems.slice(0, 10).join("; ")}` };
}

function checkJson(check: Extract<VerificationCheck, { kind: "json" }>, text: string): Verdict {
  let value: unknown;
  try {
    value = JSON.parse(text);
  } catch (error) {
    return { passed: false, detail: `${check.path} is not valid JSON: ${error instanceof Error ? error.message.slice(0, 200) : "parse error"}` };
  }
  if (!check.schema) return { passed: true, detail: `${check.path} is valid JSON` };
  const errors = checkJsonAgainstSchema(value, check.schema);
  return errors.length === 0
    ? { passed: true, detail: `${check.path} is valid JSON and satisfies the schema` }
    : { passed: false, detail: `${check.path} does not satisfy the schema: ${errors.join("; ")}` };
}

export function createArtifactVerifier(repositories: Pick<RepositoryService, "getById">): VerificationRunner {
  return {
    async run(input) {
      const { check, signal } = input;
      signal.throwIfAborted();
      if (!isFileCheck(check)) {
        return { passed: false, detail: "not a file gate" };
      }
      const resolved = await resolveGateFile(repositories, input, check.path);
      signal.throwIfAborted();
      if (!resolved.ok) return check.kind === "artifact" && resolved.verdict.detail.endsWith("could not be found")
        ? { passed: false, detail: "artifact could not be verified" }
        : resolved.verdict;
      if (check.kind === "artifact") return { passed: true, detail: "artifact file exists in the repository" };
      const { text, truncated } = await readBounded(resolved.file);
      signal.throwIfAborted();
      if (truncated && check.kind === "json") {
        return { passed: false, detail: `${check.path} is larger than ${MAX_READ_BYTES} bytes, so json gates cannot check it` };
      }
      const verdict = check.kind === "content" ? checkContent(check, text, resolved.size) : checkJson(check, text);
      return truncated && verdict.passed
        ? { passed: true, detail: `${verdict.detail} (only the first ${MAX_READ_BYTES} bytes were checked)` }
        : verdict;
    },
  };
}
