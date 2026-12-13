/**
 * Git operation REST routes.
 *
 * Exposes server-side git operations so the web frontend can query status,
 * commit, push, and create PRs — mirroring the t3code git flow but via HTTP.
 *
 *   POST   /api/git/status                — get status for a repo path
 *   POST   /api/git/branches              — list branches
 *   POST   /api/git/fetch                 — fetch remote refs
 *   POST   /api/git/pull                  — pull (rebase)
 *   POST   /api/git/run-stacked-action    — commit / push / create PR
 *   POST   /api/git/checkout              — checkout a branch
 *   POST   /api/git/init                  — git init
 *   POST   /api/git/identity              — get/set local git author identity
 */

import type { FastifyInstance } from "fastify";
import { randomUUID } from "node:crypto";
import type { AppConfig } from "../config.js";
import { requireAuth } from "../security/http-auth.js";
import { GitService, detectGitRemoteProvider, gitExecArgs, parseGitRemote, type GitSyncResult } from "../services/git.js";
import { parseGitInventory } from "../services/git-inventory.js";
import { getForge, getForgeForRemote } from "../services/git-forge.js";
import type { WsControlPlane } from "../ws.js";
import { existsSync } from "node:fs";
import type { UserService, JaitBackend } from "../services/users.js";
import type { UserSecretService } from "../services/user-secrets.js";
import {
  GITHUB_TOKEN_SECRET_KEY,
  GITHUB_TOKEN_SECRET_TYPE,
} from "../services/github-pull-requests.js";
import type { ProviderRegistry } from "../providers/registry.js";
import { resolveJaitLlmConfig, callJaitLlmCompletion } from "../services/jait-llm.js";
import type { ProviderId, CliProviderAdapter, ProviderEvent } from "../providers/contracts.js";
import { RemoteCliProvider } from "../providers/remote-cli-provider.js";
import { resolveRemoteGitNodeId } from "./git-node-routing.js";

/**
 * Find a connected remote FsNode that matches a working directory path.
 * Returns the node ID if the cwd doesn't exist locally and a remote node
 * with a matching platform is connected, otherwise null.
 */
function findRemoteNodeForCwd(
  ws: WsControlPlane | undefined,
  cwd: string,
  requestedNodeId?: string | null,
): string | null {
  if (!ws) return null;
  if (requestedNodeId) {
    return resolveRemoteGitNodeId(ws.getFsNodes(), cwd, requestedNodeId, existsSync(cwd));
  }
  // If the path exists locally, use local git
  if (existsSync(cwd)) return null;
  // Detect path platform from format
  const isWindowsPath = /^[A-Za-z]:[\\\/]/.test(cwd);
  const expectedPlatform = isWindowsPath ? "windows" : null;
  for (const node of ws.getFsNodes()) {
    if (node.isGateway) continue;
    if (expectedPlatform && node.platform !== expectedPlatform) continue;
    return node.id;
  }
  return null;
}

function getRequestedGitNodeId(request: { body?: unknown }): string | null {
  const nodeId = (request.body as { nodeId?: unknown } | null)?.nodeId;
  return typeof nodeId === "string" && nodeId.trim() ? nodeId.trim() : null;
}

/** Find any connected remote fs node (for gh CLI ops that don't need a cwd). */
function findAnyRemoteNode(ws: WsControlPlane | undefined): string | null {
  if (!ws) return null;
  for (const node of ws.getFsNodes()) {
    if (node.isGateway) continue;
    return node.id;
  }
  return null;
}

interface GitRouteDeps {
  ws?: WsControlPlane;
  userService?: UserService;
  providerRegistry?: ProviderRegistry;
  userSecretService?: UserSecretService;
}

function normalizeGitRouteDeps(deps?: WsControlPlane | GitRouteDeps): GitRouteDeps {
  if (!deps) return {};
  if (typeof (deps as WsControlPlane).getFsNodes === "function") return { ws: deps as WsControlPlane };
  return deps as GitRouteDeps;
}

function normalizeStatusChar(char: string): string {
  if (char === "?") return "?";
  if (char === "A") return "A";
  if (char === "D") return "D";
  if (char === "R" || char === "C") return "R";
  return "M";
}

function trimCommandOutput(stdout: string): string {
  return stdout.replace(/\r?\n$/, "");
}

async function generateCommitMessageWithCliProvider(
  provider: CliProviderAdapter,
  cwd: string,
  prompt: string,
  model?: string,
): Promise<string> {
  const session = await provider.startSession({
    threadId: `git-commit-${randomUUID()}`,
    workingDirectory: cwd,
    mode: "full-access",
    ...(model ? { model } : {}),
  });

  let tokenContent = "";
  let messageContent = "";
  let sessionError: string | null = null;
  let turnCompleted = false;

  let resolveTurn: (() => void) | null = null;
  let rejectTurn: ((error: Error) => void) | null = null;

  const waitForTurn = new Promise<void>((resolve, reject) => {
    resolveTurn = resolve;
    rejectTurn = reject;
  });

  const unsubscribe = provider.onEvent((event: ProviderEvent) => {
    if (event.sessionId !== session.id) return;
    if (event.type === "token") tokenContent += event.content;
    if (event.type === "message" && event.role === "assistant") {
      messageContent += event.content;
    }
    if (event.type === "session.error") {
      sessionError = event.error;
      rejectTurn?.(new Error(event.error));
      return;
    }
    if (event.type === "turn.completed" || event.type === "session.completed") {
      turnCompleted = true;
      resolveTurn?.();
    }
  });

  try {
    await provider.sendTurn(session.id, prompt);
    await Promise.race([
      waitForTurn,
      new Promise<void>((_, reject) => {
        setTimeout(() => reject(new Error("Timed out waiting for CLI provider response")), 60_000);
      }),
    ]);
    if (sessionError) throw new Error(sessionError);
    if (!turnCompleted && !sessionError) {
      throw new Error("CLI provider turn did not complete");
    }
    return (tokenContent || messageContent).trim();
  } finally {
    unsubscribe();
    try { await provider.stopSession(session.id); } catch { /* best effort */ }
  }
}

export function registerGitRoutes(app: FastifyInstance, config: AppConfig, deps?: WsControlPlane | GitRouteDeps): void {
  const git = new GitService();
  const { ws, userService, providerRegistry, userSecretService } = normalizeGitRouteDeps(deps);

  /** Git status for a given cwd */
  app.post("/api/git/status", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { cwd, branch, githubToken } = request.body as { cwd: string; branch?: string; githubToken?: string };
    if (!cwd) return reply.status(400).send({ error: "Missing cwd" });
    try {
      const remoteNodeId = findRemoteNodeForCwd(ws, cwd, getRequestedGitNodeId(request));
      if (remoteNodeId && ws) {
        // Remote: run basic git commands via proxy and build a simplified status
        const gitProxy = async (args: string) => {
          const r = await ws.proxyFsOp<{ stdout: string }>(remoteNodeId, "git", { cwd, args }, 30_000);
          return trimCommandOutput(r.stdout);
        };
        let currentBranch: string | null = null;
        try { currentBranch = await gitProxy("rev-parse --abbrev-ref HEAD"); if (currentBranch === "HEAD") currentBranch = null; } catch { /* */ }
        const porcelain = await gitProxy("status --porcelain").catch(() => "");
        const hasChanges = porcelain.length > 0;
        // Build per-file staged/unstaged maps from porcelain
        const indexStatusMap = new Map<string, string>();
        const workingTreeStatusMap = new Map<string, string>();
        for (const pLine of porcelain.split("\n").filter(Boolean)) {
          const xy = pLine.slice(0, 2);
          const staged = xy[0] ?? " ";
          const unstaged = xy[1] ?? " ";
          // Robustly strip the two status chars plus following whitespace without truncating the path.
          let fp = pLine.replace(/^[ MADRCU?!]{2}\s+/, "");
          if (fp.includes(" -> ")) fp = fp.split(" -> ").pop()!.trim();
          if (!fp) continue;
          if (xy === "??") {
            workingTreeStatusMap.set(fp, "?");
            continue;
          }
          if (staged !== " ") indexStatusMap.set(fp, normalizeStatusChar(staged));
          if (unstaged !== " ") workingTreeStatusMap.set(fp, normalizeStatusChar(unstaged));
        }
        const stagedFiles: { path: string; insertions: number; deletions: number; status: string }[] = [];
        const workingTreeFiles: { path: string; insertions: number; deletions: number; status: string }[] = [];
        if (hasChanges) {
          try {
            const stagedDiffStat = await gitProxy("diff --cached --numstat").catch(() => "");
            for (const line of stagedDiffStat.split("\n").filter(Boolean)) {
              const [ins, del, filePath] = line.split("\t");
              const insertions = ins === "-" ? 0 : parseInt(ins ?? "0", 10);
              const deletions = del === "-" ? 0 : parseInt(del ?? "0", 10);
              if (filePath) stagedFiles.push({ path: filePath, insertions, deletions, status: indexStatusMap.get(filePath) ?? "M" });
            }
            const workingTreeDiffStat = await gitProxy("diff --numstat").catch(() => "");
            for (const line of workingTreeDiffStat.split("\n").filter(Boolean)) {
              const [ins, del, filePath] = line.split("\t");
              const insertions = ins === "-" ? 0 : parseInt(ins ?? "0", 10);
              const deletions = del === "-" ? 0 : parseInt(del ?? "0", 10);
              if (filePath) workingTreeFiles.push({ path: filePath, insertions, deletions, status: workingTreeStatusMap.get(filePath) ?? "M" });
            }
            for (const [fp, st] of workingTreeStatusMap) {
              if (!workingTreeFiles.some((f) => f.path === fp)) {
                workingTreeFiles.push({ path: fp, insertions: 0, deletions: 0, status: st });
              }
            }
          } catch { /* */ }
        }
        // Check gh availability on the remote node
        let ghAvailable = false;
        try {
          const ghCheck = await ws.proxyFsOp<{ installed: boolean; authenticated: boolean }>(remoteNodeId, "gh-check", {}, 10_000);
          ghAvailable = ghCheck.installed && ghCheck.authenticated;
        } catch { /* fallback to false */ }
        let remoteUrl: string | null = null;
        try {
          const preferredRemote = await gitProxy("remote").then((out) => out.split("\n").map((line) => line.trim()).find(Boolean) ?? "origin");
          remoteUrl = await gitProxy(`remote get-url ${preferredRemote}`).catch(() => null as string | null);
        } catch { /* ignore */ }
        // Check PR status via remote node's gh cli
        let pr: { number: number; title: string; url: string; baseBranch: string; headBranch: string; state: "open" | "closed" | "merged" } | null = null;
        const prBranch = branch ?? currentBranch;
        if (ghAvailable && prBranch) {
          try {
            const prResult = await ws.proxyFsOp<{ number: number; title: string; url: string; baseBranch: string; headBranch: string; state: "open" | "closed" | "merged" } | null>(
              remoteNodeId, "gh-pr-view", { branch: prBranch, cwd }, 15_000,
            );
            if (prResult) pr = prResult;
          } catch { /* no PR or gh error */ }
        }
        return {
          branch: currentBranch,
          hasWorkingTreeChanges: hasChanges,
          index: {
            files: stagedFiles,
            insertions: stagedFiles.reduce((s, f) => s + f.insertions, 0),
            deletions: stagedFiles.reduce((s, f) => s + f.deletions, 0),
          },
          workingTree: {
            files: workingTreeFiles,
            insertions: workingTreeFiles.reduce((s, f) => s + f.insertions, 0),
            deletions: workingTreeFiles.reduce((s, f) => s + f.deletions, 0),
          },
          hasUpstream: false,
          aheadCount: 0,
          behindCount: 0,
          pr,
          ghAvailable,
          prProvider: detectGitRemoteProvider(remoteUrl),
          remoteUrl,
        };
      }
      const status = await git.status(cwd, branch, githubToken);
      return status;
    } catch (err) {
      return reply.status(500).send({ error: err instanceof Error ? err.message : "Git status failed" });
    }
  });

  /** List branches */
  app.post("/api/git/branches", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { cwd } = request.body as { cwd: string };
    if (!cwd) return reply.status(400).send({ error: "Missing cwd" });
    try {
      const remoteNodeId = findRemoteNodeForCwd(ws, cwd, getRequestedGitNodeId(request));
      if (remoteNodeId && ws) {
        const gitProxy = async (args: string) => {
          const r = await ws.proxyFsOp<{ stdout: string }>(remoteNodeId, "git", { cwd, args }, 15_000);
          return trimCommandOutput(r.stdout);
        };
        try { await gitProxy("rev-parse --is-inside-work-tree"); } catch { return { branches: [], isRepo: false }; }
        const raw = await gitProxy("branch -a --format='%(HEAD) %(refname:short)'").catch(() => "");
        const branches: { name: string; isRemote: boolean; current: boolean; isDefault: boolean; worktreePath: string | null }[] = [];
        for (const line of raw.split("\n").filter(Boolean)) {
          const clean = line.replace(/^'|'$/g, "").trim();
          const current = clean.startsWith("*");
          const name = clean.replace(/^\*?\s*/, "").split(/\s+/)[0] ?? "";
          if (!name || name.endsWith("/HEAD")) continue;
          const isRemote = name.includes("/");
          const branchName = isRemote ? name.split("/").slice(1).join("/") : name;
          branches.push({ name: branchName, isRemote, current, isDefault: branchName === "main" || branchName === "master", worktreePath: null });
        }
        return { branches, isRepo: true };
      }
      const result = await git.listBranches(cwd);
      return result;
    } catch (err) {
      return reply.status(500).send({ error: err instanceof Error ? err.message : "Failed to list branches" });
    }
  });

  app.post("/api/git/inventory", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const cwd = (request.body as { cwd?: unknown } | null)?.cwd;
    if (typeof cwd !== "string" || !cwd) return reply.status(400).send({ error: "Missing cwd" });
    try {
      const nodeId = findRemoteNodeForCwd(ws, cwd, getRequestedGitNodeId(request));
      const readGit = async (args: string[]) => {
        if (nodeId && ws) {
          const result = await ws.proxyFsOp<{ stdout: string; stderr?: string; exitCode?: number }>(nodeId, "git", { cwd, args: args.join(" ") }, 15_000);
          if (result.exitCode) throw new Error(result.stderr?.trim() || "Unable to read repository details");
          return trimCommandOutput(result.stdout);
        }
        return gitExecArgs(cwd, args);
      };
      const [local, remote, worktrees, root] = await Promise.all([
        readGit(["branch", "--list", "--no-color", "--no-abbrev", "-v"]),
        readGit(["branch", "--remotes", "--no-color", "--no-abbrev", "-v"]),
        readGit(["worktree", "list", "--porcelain", "-z"]),
        readGit(["rev-parse", "--show-toplevel"]),
      ]);
      return parseGitInventory(local, remote, worktrees, root);
    } catch (err) {
      return reply.status(500).send({ error: err instanceof Error ? err.message : "Unable to read repository inventory" });
    }
  });

  /** Fetch remote refs */
  app.post("/api/git/fetch", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { cwd, all } = request.body as { cwd: string; all?: boolean };
    if (!cwd) return reply.status(400).send({ error: "Missing cwd" });
    try {
      const remoteNodeId = findRemoteNodeForCwd(ws, cwd, getRequestedGitNodeId(request));
      if (remoteNodeId && ws) {
        const remotes = await ws.proxyFsOp<{ stdout: string }>(remoteNodeId, "git", { cwd, args: "remote" }, 15_000)
          .then((r) => r.stdout.split("\n").map((line) => line.trim()).filter(Boolean))
          .catch(() => []);
        if (!all && remotes.length === 0) {
          return { status: "skipped_no_remote", remote: null, allRemotes: false };
        }
        const preferredRemote = remotes[0] ?? null;
        const args = all ? "fetch --all" : `fetch "${preferredRemote}"`;
        await ws.proxyFsOp<{ stdout: string }>(remoteNodeId, "git", { cwd, args }, 60_000);
        return {
          status: "fetched",
          remote: preferredRemote,
          allRemotes: all === true,
        };
      }
      const result = await git.fetch(cwd, all === true);
      return result;
    } catch (err) {
      return reply.status(500).send({ error: err instanceof Error ? err.message : "Fetch failed" });
    }
  });

  /** Pull with rebase */
  app.post("/api/git/pull", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { cwd } = request.body as { cwd: string };
    if (!cwd) return reply.status(400).send({ error: "Missing cwd" });
    try {
      const remoteNodeId = findRemoteNodeForCwd(ws, cwd, getRequestedGitNodeId(request));
      if (remoteNodeId && ws) {
        const r = await ws.proxyFsOp<{ stdout: string }>(remoteNodeId, "git", { cwd, args: "pull --rebase" }, 60_000);
        return { ok: true, output: trimCommandOutput(r.stdout) };
      }
      const result = await git.pull(cwd);
      return result;
    } catch (err) {
      return reply.status(500).send({ error: err instanceof Error ? err.message : "Pull failed" });
    }
  });

  /** Synchronize changes with the upstream branch using pull --rebase then push */
  app.post("/api/git/sync", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { cwd } = request.body as { cwd: string };
    if (!cwd) return reply.status(400).send({ error: "Missing cwd" });
    try {
      const remoteNodeId = findRemoteNodeForCwd(ws, cwd, getRequestedGitNodeId(request));
      if (remoteNodeId && ws) {
        const gitProxy = async (args: string, timeout = 60_000) => {
          const r = await ws.proxyFsOp<{ stdout: string }>(remoteNodeId, "git", { cwd, args }, timeout);
          return trimCommandOutput(r.stdout);
        };
        const branch = await gitProxy("rev-parse --abbrev-ref HEAD");
        let upstream: string | null = null;
        try {
          upstream = await gitProxy(`rev-parse --abbrev-ref ${branch}@{upstream}`);
        } catch {
          upstream = null;
        }

        const result: GitSyncResult = {
          branch,
          upstreamBranch: upstream,
          pull: { status: upstream ? "skipped_up_to_date" : "skipped_no_upstream" },
          push: { status: "skipped_up_to_date" },
        };

        if (upstream) {
          const before = await gitProxy("rev-parse HEAD");
          await gitProxy("pull --rebase", 120_000);
          const after = await gitProxy("rev-parse HEAD");
          result.pull = { status: before === after ? "skipped_up_to_date" : "pulled" };

          const aheadCount = Number.parseInt(await gitProxy("rev-list --count @{upstream}..HEAD").catch(() => "0"), 10);
          if (Number.isFinite(aheadCount) && aheadCount > 0) {
            await gitProxy("push --no-verify", 120_000);
            result.push = { status: "pushed" };
          }

          return result;
        }

        const remoteName = await gitProxy("remote").then((out) => out.split("\n").map((line) => line.trim()).find(Boolean) ?? null);
        if (!remoteName) {
          result.push = { status: "skipped_no_remote" };
          return result;
        }

        await gitProxy(`push --no-verify --set-upstream "${remoteName}" "${branch}"`, 120_000);
        result.upstreamBranch = `${remoteName}/${branch}`;
        result.push = { status: "pushed" };
        return result;
      }

      const result = await git.sync(cwd);
      return result;
    } catch (err) {
      return reply.status(500).send({ error: err instanceof Error ? err.message : "Sync failed" });
    }
  });

  /** Run a stacked action: commit, commit_push, or commit_push_pr */
  app.post("/api/git/run-stacked-action", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const body = request.body as Record<string, unknown>;
    const cwd = typeof body["cwd"] === "string" ? body["cwd"] : "";
    const action = typeof body["action"] === "string" ? body["action"] : "";
    const commitMessage = typeof body["commitMessage"] === "string" ? body["commitMessage"] : undefined;
    const featureBranch = body["featureBranch"] === true;
    const baseBranch = typeof body["baseBranch"] === "string" ? body["baseBranch"] : undefined;
    const githubToken = typeof body["githubToken"] === "string" ? body["githubToken"] : undefined;

    if (!cwd) return reply.status(400).send({ error: "Missing cwd" });
    if (!["commit", "commit_push", "commit_push_pr"].includes(action)) {
      return reply.status(400).send({ error: `Invalid action: ${action}` });
    }

    try {
      const remoteNodeId = findRemoteNodeForCwd(ws, cwd, getRequestedGitNodeId(request));
      if (remoteNodeId && ws) {
        // Proxy to remote node via compound git-stacked-action operation
        const result = await ws.proxyFsOp(remoteNodeId, "git-stacked-action", {
          cwd,
          action,
          commitMessage,
          featureBranch,
          baseBranch,
          githubToken,
        }, 120_000);
        return result;
      }
      const result = await git.runStackedAction(
        cwd,
        action as "commit" | "commit_push" | "commit_push_pr",
        commitMessage,
        featureBranch,
        baseBranch,
        githubToken,
      );
      return result;
    } catch (err) {
      return reply.status(500).send({ error: err instanceof Error ? err.message : "Action failed" });
    }
  });

  /** Bump project version(s), commit everything, and push with pull/retry handling. */
  app.post("/api/git/run-commit-flow", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const body = request.body as Record<string, unknown>;
    const cwd = typeof body["cwd"] === "string" ? body["cwd"] : "";
    const githubToken = typeof body["githubToken"] === "string" ? body["githubToken"] : undefined;

    if (!cwd) return reply.status(400).send({ error: "Missing cwd" });

    try {
      const remoteNodeId = findRemoteNodeForCwd(ws, cwd, getRequestedGitNodeId(request));
      if (remoteNodeId && ws) {
        const result = await ws.proxyFsOp(remoteNodeId, "git-run-commit-flow", {
          cwd,
          githubToken,
        }, 120_000);
        return result;
      }
      return await git.runVersionBumpCommitPushFlow(cwd, githubToken);
    } catch (err) {
      return reply.status(500).send({ error: err instanceof Error ? err.message : "Commit flow failed" });
    }
  });

  /** Get or set repo-local git author identity */
  app.post("/api/git/identity", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const body = request.body as Record<string, unknown>;
    const cwd = typeof body["cwd"] === "string" ? body["cwd"] : "";
    const name = typeof body["name"] === "string" ? body["name"].trim() : undefined;
    const email = typeof body["email"] === "string" ? body["email"].trim() : undefined;

    if (!cwd) return reply.status(400).send({ error: "Missing cwd" });

    try {
      const remoteNodeId = findRemoteNodeForCwd(ws, cwd, getRequestedGitNodeId(request));
      if (remoteNodeId && ws) {
        const readConfig = async (key: string) => {
          try {
            const r = await ws.proxyFsOp<{ stdout: string }>(remoteNodeId, "git", { cwd, args: `config --get ${key}` }, 15_000);
            return trimCommandOutput(r.stdout) || null;
          } catch {
            return null;
          }
        };

        if (name || email) {
          if (!name || !email) {
            return reply.status(400).send({ error: "Both name and email are required" });
          }
          await ws.proxyFsOp(remoteNodeId, "git", { cwd, args: `config user.name "${name.replace(/"/g, '\\"')}"` }, 15_000);
          await ws.proxyFsOp(remoteNodeId, "git", { cwd, args: `config user.email "${email.replace(/"/g, '\\"')}"` }, 15_000);
        }

        return {
          name: await readConfig("user.name"),
          email: await readConfig("user.email"),
        };
      }

      if (name || email) {
        if (!name || !email) {
          return reply.status(400).send({ error: "Both name and email are required" });
        }
        return await git.setIdentity(cwd, name, email);
      }

      return await git.getIdentity(cwd);
    } catch (err) {
      return reply.status(500).send({ error: err instanceof Error ? err.message : "Git identity request failed" });
    }
  });

  /** Checkout a branch */
  app.post("/api/git/checkout", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const body = request.body as { cwd?: string; branch?: string; localBranch?: boolean };
    if (!body.cwd || !body.branch) {
      return reply.status(400).send({ error: "Missing cwd or branch" });
    }
    try {
      const remoteNodeId = findRemoteNodeForCwd(ws, body.cwd, getRequestedGitNodeId(request));
      if (body.localBranch === true) {
        if (typeof body.branch !== "string" || !/^[a-zA-Z0-9_][a-zA-Z0-9._/-]*$/.test(body.branch)) {
          return reply.status(400).send({ error: "Invalid local branch name" });
        }
        const args = ["switch", "--no-guess", "--", body.branch];
        if (remoteNodeId && ws) {
          const result = await ws.proxyFsOp<{ stderr?: string; exitCode?: number }>(remoteNodeId, "git", { cwd: body.cwd, args: args.join(" ") }, 15_000);
          if (result.exitCode) throw new Error(result.stderr?.trim() || "Branch switch failed");
        } else {
          await gitExecArgs(body.cwd, args);
        }
        return { ok: true };
      }
      if (remoteNodeId && ws) {
        await ws.proxyFsOp(remoteNodeId, "git", { cwd: body.cwd, args: `checkout "${body.branch}"` }, 15_000);
        return { ok: true };
      }
      await git.checkout(body.cwd, body.branch);
      return { ok: true };
    } catch (err) {
      return reply.status(500).send({ error: err instanceof Error ? err.message : "Checkout failed" });
    }
  });

  /** Create a new branch */
  app.post("/api/git/create-branch", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const body = request.body as { cwd?: string; branch?: string; baseBranch?: string };
    if (!body.cwd || !body.branch) {
      return reply.status(400).send({ error: "Missing cwd or branch" });
    }
    try {
      const remoteNodeId = findRemoteNodeForCwd(ws, body.cwd, getRequestedGitNodeId(request));
      if (remoteNodeId && ws) {
        const gitProxy = async (args: string) => {
          const r = await ws.proxyFsOp<{ stdout: string }>(remoteNodeId, "git", { cwd: body.cwd, args }, 15_000);
          return trimCommandOutput(r.stdout);
        };
        if (body.baseBranch) {
          await gitProxy(`checkout "${body.baseBranch}"`);
        }
        const branchArg = /^[a-zA-Z0-9_][a-zA-Z0-9._/-]*$/.test(body.branch) ? body.branch : `"${body.branch}"`;
        await gitProxy(`checkout -b ${branchArg}`);
        return { ok: true, branch: body.branch };
      }
      // If baseBranch specified, checkout that first
      if (body.baseBranch) {
        await git.checkout(body.cwd, body.baseBranch);
      }
      await git.createBranch(body.cwd, body.branch);
      return { ok: true, branch: body.branch };
    } catch (err) {
      return reply.status(500).send({ error: err instanceof Error ? err.message : "Branch creation failed" });
    }
  });

  /** Diff of uncommitted changes */
  app.post("/api/git/diff", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { cwd } = request.body as { cwd: string };
    if (!cwd) return reply.status(400).send({ error: "Missing cwd" });
    try {
      const remoteNodeId = findRemoteNodeForCwd(ws, cwd, getRequestedGitNodeId(request));
      if (remoteNodeId && ws) {
        const gitProxy = async (args: string) => {
          const r = await ws.proxyFsOp<{ stdout: string }>(remoteNodeId, "git", { cwd, args }, 30_000);
          return trimCommandOutput(r.stdout);
        };
        const staged = await gitProxy("diff --cached").catch(() => "");
        const unstaged = await gitProxy("diff").catch(() => "");
        const diffText = [staged, unstaged].filter(Boolean).join("\n");
        const porcelain = await gitProxy("status --porcelain").catch(() => "");
        const files = porcelain.split("\n").filter(Boolean).map(l => l.slice(3).trim()).filter(Boolean);
        return { diff: diffText, files, hasChanges: files.length > 0 };
      }
      const result = await git.diff(cwd);
      return result;
    } catch (err) {
      return reply.status(500).send({ error: err instanceof Error ? err.message : "Diff failed" });
    }
  });

  /** Summary stats for current changes or branch-scoped thread changes */
  app.post("/api/git/diff-stats", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const body = request.body as { cwd?: string; baseBranch?: string; branch?: string };
    if (!body.cwd) return reply.status(400).send({ error: "Missing cwd" });
    try {
      const remoteNodeId = findRemoteNodeForCwd(ws, body.cwd, getRequestedGitNodeId(request));
      if (remoteNodeId && ws) {
        // ── Remote execution node ───────────────────────────────────
        // If we have a branch (thread PR diff), try forge-based PR diff stats first.
        // The forge uses the provider's native PR diff (merge-base aware).
        if (body.baseBranch && body.branch) {
          // Try the compound git-diff-stats op on the remote node
          // (it uses merge-base, matching the local git.diffStats() behaviour)
          try {
            const stats = await ws.proxyFsOp<{ files: number; insertions: number; deletions: number; hasChanges: boolean }>(
              remoteNodeId, "git-diff-stats",
              { cwd: body.cwd, baseBranch: body.baseBranch, branch: body.branch },
              30_000,
            );
            return stats;
          } catch { /* compound op not supported on this node — fall through */ }
        }

        // Fallback: raw git proxy (for non-branch diffs or old nodes without git-diff-stats)
        const gitProxy = async (args: string) => {
          const r = await ws.proxyFsOp<{ stdout: string }>(remoteNodeId, "git", { cwd: body.cwd, args }, 30_000);
          return trimCommandOutput(r.stdout);
        };

        const filePaths = new Set<string>();
        let insertions = 0;
        let deletions = 0;
        const collectNumstat = async (args: string) => {
          const numstat = await gitProxy(args).catch(() => "");
          for (const line of numstat.split("\n").filter(Boolean)) {
            const [ins, del, filePath] = line.split("\t");
            if (!filePath) continue;
            filePaths.add(filePath);
            insertions += ins === "-" ? 0 : parseInt(ins ?? "0", 10);
            deletions += del === "-" ? 0 : parseInt(del ?? "0", 10);
          }
        };

        if (body.baseBranch && body.branch) {
          // Compute merge-base on the remote node to avoid the growing-diff bug
          const mergeBase = await gitProxy(
            `merge-base ${JSON.stringify(body.baseBranch)} ${JSON.stringify(body.branch)}`,
          ).catch(() => body.baseBranch);
          await collectNumstat(`diff --numstat ${JSON.stringify(mergeBase)} ${JSON.stringify(body.branch)}`);
        } else if (body.baseBranch) {
          await collectNumstat(`diff --numstat ${JSON.stringify(body.baseBranch)}`);
        } else {
          await collectNumstat("diff --cached --numstat");
          await collectNumstat("diff --numstat");
        }

        if (!body.branch) {
          const porcelain = await gitProxy("status --porcelain").catch(() => "");
          for (const line of porcelain.split("\n").filter(Boolean)) {
            if (!line.startsWith("??")) continue;
            const filePath = line.slice(3).trim();
            if (filePath) filePaths.add(filePath);
          }
        }

        return {
          files: filePaths.size,
          insertions,
          deletions,
          hasChanges: filePaths.size > 0,
        };
      }

      // ── Local execution ─────────────────────────────────────────
      // Try forge PR diff stats first (uses provider's native PR diff)
      if (body.baseBranch && body.branch) {
        try {
          const remotes = await git.listRemotes(body.cwd);
          const remoteName = remotes.includes("origin") ? "origin" : remotes[0];
          const remoteUrl = remoteName ? await git.getRemoteUrl(body.cwd, remoteName) : null;
          const forge = getForgeForRemote(remoteUrl);
          if (forge && remoteUrl) {
            const parsed = parseGitRemote(remoteUrl);
            if (parsed) {
              const stats = await forge.prDiffStats(body.cwd, parsed, body.branch);
              if (stats) return stats;
            }
          }
        } catch { /* forge unavailable — fall through to git */ }
      }

      return await git.diffStats(body.cwd, body.baseBranch || undefined, body.branch || undefined);
    } catch (err) {
      return reply.status(500).send({ error: err instanceof Error ? err.message : "Diff stats failed" });
    }
  });

  /** Per-file original/modified content for Monaco diff editor */
  app.post("/api/git/file-diffs", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const body = request.body as { cwd?: string; baseBranch?: string; branch?: string; paths?: string[] };
    if (!body.cwd) return reply.status(400).send({ error: "Missing cwd" });
    const paths = Array.isArray(body.paths) && body.paths.length ? body.paths : undefined;
    try {
      const remoteNodeId = findRemoteNodeForCwd(ws, body.cwd, getRequestedGitNodeId(request));
      if (remoteNodeId && ws) {
        // Proxy to remote node via compound git-file-diffs operation
        const files = await ws.proxyFsOp(remoteNodeId, "git-file-diffs", {
          cwd: body.cwd,
          baseBranch: body.baseBranch || undefined,
          branch: body.branch || undefined,
          ...(paths ? { paths } : {}),
        }, 60_000);
        return { files };
      }
      const files = await git.fileDiffs(body.cwd, body.baseBranch || undefined, body.branch || undefined, paths);
      return { files };
    } catch (err) {
      return reply.status(500).send({ error: err instanceof Error ? err.message : "File diffs failed" });
    }
  });

  /** Discard changes for specific files or all changes */
  app.post("/api/git/discard", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const body = request.body as { cwd?: string; paths?: string[] };
    if (!body.cwd) return reply.status(400).send({ error: "Missing cwd" });
    try {
      const remoteNodeId = findRemoteNodeForCwd(ws, body.cwd, getRequestedGitNodeId(request));
      if (remoteNodeId && ws) {
        const gitProxy = async (args: string) => {
          const r = await ws.proxyFsOp<{ stdout: string }>(remoteNodeId, "git", { cwd: body.cwd, args }, 30_000);
          return trimCommandOutput(r.stdout);
        };
        if (!body.paths?.length) {
          await gitProxy("reset --hard HEAD").catch(() => "");
          await gitProxy("clean -fd").catch(() => "");
          return { ok: true, discardedCount: -1 };
        }
        let count = 0;
        for (const p of body.paths) {
          if (/[;&|`$]/.test(p)) continue;
          try {
            await gitProxy(`reset HEAD -- "${p}"`);
            await gitProxy(`checkout -- "${p}"`);
            count++;
          } catch {
            try {
              await gitProxy(`clean -fd -- "${p}"`);
              count++;
            } catch { /* skip */ }
          }
        }
        return { ok: true, discardedCount: count };
      }
      const result = await git.discardChanges(body.cwd, body.paths);
      return { ok: true, ...result };
    } catch (err) {
      return reply.status(500).send({ error: err instanceof Error ? err.message : "Discard failed" });
    }
  });

  /** Stage files (git add) */
  app.post("/api/git/stage", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const body = request.body as { cwd?: string; paths?: string[] };
    if (!body.cwd) return reply.status(400).send({ error: "Missing cwd" });
    try {
      const remoteNodeId = findRemoteNodeForCwd(ws, body.cwd, getRequestedGitNodeId(request));
      if (remoteNodeId && ws) {
        const gitProxy = async (args: string) => {
          const r = await ws.proxyFsOp<{ stdout: string }>(remoteNodeId, "git", { cwd: body.cwd, args }, 15_000);
          return trimCommandOutput(r.stdout);
        };
        if (!body.paths?.length) {
          await gitProxy("add -A");
        } else {
          for (const p of body.paths) {
            if (/[;&|`$]/.test(p)) continue;
            await gitProxy(`add "${p}"`);
          }
        }
        return { ok: true };
      }
      await git.stage(body.cwd, body.paths);
      return { ok: true };
    } catch (err) {
      return reply.status(500).send({ error: err instanceof Error ? err.message : "Stage failed" });
    }
  });

  /** Unstage files (git reset) */
  app.post("/api/git/unstage", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const body = request.body as { cwd?: string; paths?: string[] };
    if (!body.cwd) return reply.status(400).send({ error: "Missing cwd" });
    try {
      const remoteNodeId = findRemoteNodeForCwd(ws, body.cwd, getRequestedGitNodeId(request));
      if (remoteNodeId && ws) {
        const gitProxy = async (args: string) => {
          const r = await ws.proxyFsOp<{ stdout: string }>(remoteNodeId, "git", { cwd: body.cwd, args }, 15_000);
          return trimCommandOutput(r.stdout);
        };
        if (!body.paths?.length) {
          await gitProxy("reset HEAD");
        } else {
          for (const p of body.paths) {
            if (/[;&|`$]/.test(p)) continue;
            await gitProxy(`reset HEAD -- "${p}"`);
          }
        }
        return { ok: true };
      }
      await git.unstage(body.cwd, body.paths);
      return { ok: true };
    } catch (err) {
      return reply.status(500).send({ error: err instanceof Error ? err.message : "Unstage failed" });
    }
  });

  /** Git init */
  app.post("/api/git/init", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { cwd } = request.body as { cwd: string };
    if (!cwd) return reply.status(400).send({ error: "Missing cwd" });
    try {
      await git.init(cwd);
      return { ok: true };
    } catch (err) {
      return reply.status(500).send({ error: err instanceof Error ? err.message : "Git init failed" });
    }
  });

  /** Create a worktree for branch isolation */
  app.post("/api/git/create-worktree", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const body = request.body as { cwd?: string; baseBranch?: string; newBranch?: string; path?: string };
    if (!body.cwd || !body.baseBranch || !body.newBranch) {
      return reply.status(400).send({ error: "Missing cwd, baseBranch, or newBranch" });
    }
    try {
      const remoteNodeId = findRemoteNodeForCwd(ws, body.cwd, getRequestedGitNodeId(request));
      if (remoteNodeId && ws) {
        // Proxy worktree creation to the remote node
        const result = await ws.proxyFsOp<{ path: string; branch: string }>(remoteNodeId, "git-create-worktree", {
          cwd: body.cwd,
          baseBranch: body.baseBranch,
          newBranch: body.newBranch,
        }, 60_000);
        return result;
      }
      const result = await git.createWorktree(body.cwd, body.baseBranch, body.newBranch, body.path || undefined);
      return result;
    } catch (err) {
      return reply.status(500).send({ error: err instanceof Error ? err.message : "Worktree creation failed" });
    }
  });

  /** Remove a worktree */
  app.post("/api/git/remove-worktree", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const body = request.body as { cwd?: string; path?: string; force?: boolean };
    if (!body.cwd || !body.path) {
      return reply.status(400).send({ error: "Missing cwd or path" });
    }
    try {
      const remoteNodeId = findRemoteNodeForCwd(ws, body.path, getRequestedGitNodeId(request));
      if (remoteNodeId && ws) {
        await ws.proxyFsOp(remoteNodeId, "git-remove-worktree", { path: body.path }, 30_000);
        return { ok: true };
      }
      await git.removeWorktree(body.cwd, body.path, body.force ?? false);
      return { ok: true };
    } catch (err) {
      return reply.status(500).send({ error: err instanceof Error ? err.message : "Worktree removal failed" });
    }
  });

  /** Check if GitHub CLI is installed and authenticated */
  app.post("/api/git/gh-status", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const body = request.body as { cwd?: string };
    const cwd = body.cwd ?? "";

    try {
      const forge = getForge("github");
      if (!forge) {
        return { installed: false, authenticated: false, username: null };
      }
      const installed = await forge.checkCliAvailable(cwd || process.cwd());
      const token = userSecretService?.getValue(
        authUser.id,
        GITHUB_TOKEN_SECRET_TYPE,
        GITHUB_TOKEN_SECRET_KEY,
      ) ?? null;
      if (!installed || !token) {
        return { installed, authenticated: false, username: null };
      }
      const result = await forge.loginWithToken(token, cwd || process.cwd());
      return {
        installed,
        authenticated: result.authenticated,
        username: result.username ?? null,
      };
    } catch (err) {
      return reply.status(500).send({ error: err instanceof Error ? err.message : "gh status check failed" });
    }
  });

  /** Fetch CI check statuses for a PR branch */
  app.post("/api/git/pr-checks", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const body = request.body as { cwd?: string; branch?: string };
    const cwd = body.cwd ?? "";
    const branch = body.branch;
    if (!branch || typeof branch !== "string") {
      return reply.status(400).send({ error: "Missing branch parameter" });
    }

    try {
      const remoteNodeId = cwd ? findRemoteNodeForCwd(ws, cwd, getRequestedGitNodeId(request)) : findAnyRemoteNode(ws);
      if (remoteNodeId && ws) {
        const result = await ws.proxyFsOp<unknown[]>(
          remoteNodeId, "gh-pr-checks", { cwd, branch }, 15_000,
        );
        return result;
      }
      // Local check
      return await git.prChecks(cwd, branch);
    } catch (err) {
      return reply.status(500).send({ error: err instanceof Error ? err.message : "pr checks failed" });
    }
  });

  /** Authenticate GitHub CLI with a token */
  app.post("/api/git/gh-auth", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const body = request.body as { cwd?: string; token?: string };
    const cwd = body.cwd ?? "";
    const token = body.token;
    if (!token || typeof token !== "string") {
      return reply.status(400).send({ error: "Missing token" });
    }

    try {
      if (!userSecretService) {
        return reply.status(503).send({ error: "User secret store is unavailable" });
      }
      const forge = getForge("github");
      if (!forge) {
        return reply.status(503).send({ error: "GitHub integration is unavailable" });
      }
      const result = await forge.loginWithToken(token, cwd || process.cwd());
      if (!result.authenticated) {
        return reply.status(401).send({ error: result.error ?? "GitHub authentication failed" });
      }
      userSecretService.save({
        userId: authUser.id,
        type: GITHUB_TOKEN_SECRET_TYPE,
        key: GITHUB_TOKEN_SECRET_KEY,
        label: "GitHub personal access token",
        value: token,
      });
      return { ok: true, username: result.username ?? null };
    } catch (err) {
      return reply.status(500).send({ error: err instanceof Error ? err.message : "gh auth failed" });
    }
  });

  // ── Generic forge endpoints (provider-agnostic) ───────────────────

  /** Check forge auth status — auto-detects provider from remote URL */
  app.post("/api/git/forge-status", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const body = request.body as { cwd?: string; remoteUrl?: string };
    const cwd = body.cwd ?? "";

    try {
      const remoteUrl = body.remoteUrl ?? (cwd ? await git.getRemoteUrl(cwd, "origin").catch(() => null) : null);
      const parsed = parseGitRemote(remoteUrl ?? null);
      const provider = parsed?.provider ?? "unknown";
      const forge = getForge(provider);

      if (!forge) {
        return {
          provider,
          forgeName: provider === "unknown" ? "Unknown" : provider,
          installed: false,
          authenticated: false,
          username: null,
        };
      }

      const installed = await forge.checkCliAvailable(cwd || process.cwd());
      const githubToken = provider === "github"
        ? userSecretService?.getValue(
          authUser.id,
          GITHUB_TOKEN_SECRET_TYPE,
          GITHUB_TOKEN_SECRET_KEY,
        ) ?? null
        : null;
      const authResult = provider === "github"
        ? (githubToken
          ? await forge.loginWithToken(githubToken, cwd || process.cwd())
          : { authenticated: false, error: "GitHub is not connected for this account." })
        : await forge.checkAuth(cwd || process.cwd());

      return {
        provider,
        forgeName: forge.displayName,
        installed,
        authenticated: authResult.authenticated,
        username: authResult.username ?? null,
        error: authResult.error,
      };
    } catch (err) {
      return reply.status(500).send({ error: err instanceof Error ? err.message : "forge status check failed" });
    }
  });

  /** Authenticate with a forge — auto-detects provider */
  app.post("/api/git/forge-auth", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const body = request.body as { cwd?: string; token?: string; remoteUrl?: string };
    const cwd = body.cwd ?? "";
    const token = body.token;
    if (!token || typeof token !== "string") {
      return reply.status(400).send({ error: "Missing token" });
    }

    try {
      const remoteUrl = body.remoteUrl ?? (cwd ? await git.getRemoteUrl(cwd, "origin").catch(() => null) : null);
      const parsed = parseGitRemote(remoteUrl ?? null);
      const forge = parsed ? getForge(parsed.provider) : null;

      if (!forge) {
        return reply.status(400).send({ error: "Cannot determine forge provider from remote URL" });
      }
      if (parsed?.provider === "github" && !userSecretService) {
        return reply.status(503).send({ error: "User secret store is unavailable" });
      }

      const result = await forge.loginWithToken(token, cwd || process.cwd());
      if (result.authenticated && parsed?.provider === "github") {
        userSecretService!.save({
          userId: authUser.id,
          type: GITHUB_TOKEN_SECRET_TYPE,
          key: GITHUB_TOKEN_SECRET_KEY,
          label: "GitHub personal access token",
          value: token,
        });
      }
      return { ok: result.authenticated, username: result.username ?? null, error: result.error };
    } catch (err) {
      return reply.status(500).send({ error: err instanceof Error ? err.message : "forge auth failed" });
    }
  });

  /** Fetch PR checks — auto-detects provider */
  app.post("/api/git/forge-pr-checks", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const body = request.body as { cwd?: string; branch?: string; remoteUrl?: string };
    const cwd = body.cwd ?? "";
    const branch = body.branch;
    if (!branch) {
      return reply.status(400).send({ error: "Missing branch parameter" });
    }

    try {
      const remoteUrl = body.remoteUrl ?? (cwd ? await git.getRemoteUrl(cwd, "origin").catch(() => null) : null);
      const parsed = parseGitRemote(remoteUrl ?? null);
      const forge = parsed ? getForge(parsed.provider) : null;
      if (!forge) return [];

      return await forge.getPrChecks(cwd || process.cwd(), branch);
    } catch (err) {
      return reply.status(500).send({ error: err instanceof Error ? err.message : "forge pr checks failed" });
    }
  });

  /** Generate a commit message from current changes using AI */
  app.post("/api/git/generate-commit-message", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { cwd, provider, model } = request.body as { cwd?: string; provider?: ProviderId; model?: string };
    if (!cwd) return reply.status(400).send({ error: "Missing cwd" });

    try {
      // Get the current diff text
      let diffText = "";
      const remoteNodeId = findRemoteNodeForCwd(ws, cwd, getRequestedGitNodeId(request));
      if (remoteNodeId && ws) {
        const gitProxy = async (args: string) => {
          const r = await ws.proxyFsOp<{ stdout: string }>(remoteNodeId, "git", { cwd, args }, 30_000);
          return trimCommandOutput(r.stdout);
        };
        const staged = await gitProxy("diff --cached").catch(() => "");
        const unstaged = await gitProxy("diff HEAD").catch(() => "");
        diffText = [staged, unstaged].filter(Boolean).join("\n");
      } else {
        const result = await git.diff(cwd);
        diffText = result.diff;
      }

      if (!diffText) {
        return reply.status(400).send({ error: "No changes to generate a commit message for" });
      }

      // Truncate diff to stay within token limits (~8 KB is plenty for a commit message)
      const MAX_DIFF_CHARS = 8000;
      if (diffText.length > MAX_DIFF_CHARS) {
        diffText = diffText.slice(0, MAX_DIFF_CHARS) + "\n... (truncated)";
      }

      const requestProvider = provider ?? "jait";
      let message = "";

      if (requestProvider === "jait") {
        // Resolve the user's configured Jait backend (OpenAI / OpenRouter / Ollama)
        // through the same shared config resolver the chat route uses, so model
        // aliases (e.g. "gpt-4o" -> "openai/gpt-4o"), the OpenRouter base URL, and
        // Ollama endpoints are all handled consistently. The previous hand-rolled
        // logic only spoke plain OpenAI and rejected non-OpenAI model ids such as
        // "glm-5.2:cloud" with "model does not exist".
        const userSettings = userService?.getSettings(authUser.id);
        const userApiKeys = userSettings?.apiKeys ?? {};
        const userBackend = userSettings?.jaitBackend;
        const jaitBackend: JaitBackend = (userBackend && userBackend !== "openai")
          ? userBackend
          : (config.llmProvider ?? userBackend ?? "openai");

        const llm = resolveJaitLlmConfig({
          config,
          apiKeys: userApiKeys,
          requestedModel: model?.trim() || undefined,
          jaitBackend,
        });
        if (!llm.openaiApiKey && jaitBackend !== "ollama") {
          return reply.status(400).send({ error: `${llm.backend.toUpperCase()} API key is not configured` });
        }

        try {
          message = await callJaitLlmCompletion(
            llm,
            [
              {
                role: "system",
                content:
                  "You are an expert developer. Generate a concise git commit message in the imperative mood " +
                  "(e.g. 'Add feature' not 'Added feature'). " +
                  "Subject line must be 72 characters or less. " +
                  "Optionally follow with a blank line and brief bullet points for significant details. " +
                  "Output ONLY the commit message — no explanation, no backtick fences, no surrounding quotes.",
              },
              { role: "user", content: `Generate a git commit message for these changes:\n\n\`\`\`diff\n${diffText}\n\`\`\`` },
            ],
            // Headroom for reasoning models (GLM thinking etc.): they spend
            // part of max_tokens thinking before emitting the commit message;
            // 256 used to cut them off mid-thought -> empty response.
            { maxTokens: 1024, temperature: 0.3 },
          );
        } catch (err) {
          return reply.status(502).send({ error: err instanceof Error ? err.message : "LLM request failed" });
        }

        if (!message) {
          return reply.status(502).send({ error: "LLM returned an empty response" });
        }

        return { message };
      }

      // Non-Jait CLI providers use the provider adapter turn API.
      const prompt =
        "Generate a concise git commit message in the imperative mood. " +
        "Subject line must be 72 characters or less. " +
        "Optionally follow with a blank line and brief bullet points for significant details. " +
        "Output only the commit message.\n\n" +
        `Changes:\n\n\`\`\`diff\n${diffText}\n\`\`\``;

      if (!providerRegistry) {
        return reply.status(501).send({ error: "CLI provider-backed commit generation is not configured" });
      }

      const pathExistsLocally = existsSync(cwd);
      let cliProvider: CliProviderAdapter | null = null;

      const registeredProvider = providerRegistry.getForUser(requestProvider, authUser.id);
      const remoteProviderType = registeredProvider?.providerType ?? requestProvider;
      const accountNodeId = registeredProvider?.executionNodeId;
      if (!pathExistsLocally && ws) {
        const isWindowsPath = /^[A-Za-z]:[\\\/]/.test(cwd);
        const expectedPlatform = isWindowsPath ? "windows" : null;
        for (const node of ws.getFsNodes()) {
          if (node.isGateway) continue;
          if (expectedPlatform && node.platform !== expectedPlatform) continue;
          if (accountNodeId && accountNodeId !== node.id) continue;
          if (!node.providers?.includes(remoteProviderType)) continue;
          cliProvider = new RemoteCliProvider(ws, node.id, requestProvider, remoteProviderType);
          break;
        }
      }

      if (!cliProvider) {
        cliProvider = providerRegistry.getForUser(requestProvider, authUser.id) ?? null;
      }
      if (!cliProvider) {
        return reply.status(400).send({ error: `Unknown provider: ${requestProvider}` });
      }
      const available = await cliProvider.checkAvailability();
      if (!available) {
        return reply.status(400).send({ error: cliProvider.info.unavailableReason ?? `Provider ${requestProvider} is not available` });
      }

      try {
        message = await generateCommitMessageWithCliProvider(cliProvider, cwd, prompt, model?.trim() || undefined);
      } catch (err) {
        return reply.status(502).send({ error: err instanceof Error ? err.message : "LLM request failed" });
      }

      if (!message) return reply.status(502).send({ error: "LLM returned an empty response" });

      return { message };
    } catch (err) {
      return reply.status(500).send({ error: err instanceof Error ? err.message : "Failed to generate commit message" });
    }
  });

  app.log.info("Git routes registered at /api/git/*");
}
