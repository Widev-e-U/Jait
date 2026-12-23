#!/usr/bin/env node
// Exercise the package npm users receive, rather than workspace-linked sources.
import assert from "node:assert/strict";
import { mkdir, mkdtemp, readFile, rm } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { run, validatePackage } from "../packages/gateway/bin/safe-update.mjs";

const repository = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const artifacts = join(repository, ".jait/artifacts/release-package");
await mkdir(artifacts, { recursive: true });
const stage = await mkdtemp(join(artifacts, "check-"));
const npm = process.platform === "win32" ? "npm.cmd" : "npm";
try {
  const { stdout } = await run(npm, ["pack", process.argv[2] ?? join(repository, "packages/gateway"),
    "--pack-destination", stage, "--json"], { cwd: stage });
  const [{ filename }] = JSON.parse(stdout);
  await run(npm, ["install", "--global", "--prefix", stage, join(stage, filename), "--no-audit", "--no-fund"], { cwd: stage });
  const candidate = join(stage, process.platform === "win32" ? "node_modules" : "lib/node_modules", "@jait/gateway");
  const version = await validatePackage(candidate);
  const jait = process.platform === "win32" ? join(candidate, "bin", "jait.mjs") : join(stage, "bin", "jait");
  const { stdout: nodeHelp } = await run(process.execPath, [jait, "node", "--help"], { cwd: stage, timeout: 30_000 });
  assert.match(nodeHelp, /\bUsage:\s+jait node\b/);
  await assert.rejects(run(process.execPath, [jait, "node"], {
    cwd: stage, timeout: 30_000,
    env: { ...process.env, JAIT_STATE_DIR: join(stage, "node-state"), JAIT_PRIMARY_GATEWAY: "", JAIT_PRIMARY_TOKEN: "" },
  }), {
    code: 1,
    stderr: /Pass a gateway URL/,
  });
  const { stdout: help } = await run(process.execPath, [jait, "--help"], { cwd: stage, timeout: 30_000 });
  assert.doesNotMatch(help, /^\s+chat\s/m);
  const { stdout: chatHelp } = await run(process.execPath, [jait, "--gateway-url", "http://127.0.0.1:8000", "--help"], {
    cwd: stage, timeout: 30_000,
  });
  assert.match(chatHelp, /\bUsage:\s+jait \[options\]/);
  const chatNotices = await readFile(join(candidate, "bin", "terminal-chat-NOTICES.txt"), "utf8");
  assert.match(chatNotices, /Pi TUI/);
  console.log(`Packed gateway ${version} links successfully with registry dependencies and exposes terminal chat and jait node.`);
  await rm(stage, { recursive: true, force: true });
} catch (error) {
  console.error(`Gateway package validation failed. Installation retained at ${stage}`);
  throw error;
}
