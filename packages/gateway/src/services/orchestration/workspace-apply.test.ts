import { execFileSync } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { RepositoryService } from "../repositories.js";
import { integrationBranchName, taskBranchName, WorkflowWorkspaces, WorkspaceConflictError, WorkspaceError } from "./workspace.js";

async function artifactsRoot(): Promise<string> {
  const root = resolve(import.meta.dirname, "../../../../../.jait/artifacts");
  await mkdir(root, { recursive: true });
  return root;
}

const GIT_ENV = {
  ...process.env,
  GIT_AUTHOR_NAME: "Workflow Test",
  GIT_AUTHOR_EMAIL: "workflow-test@example.invalid",
  GIT_COMMITTER_NAME: "Workflow Test",
  GIT_COMMITTER_EMAIL: "workflow-test@example.invalid",
};

function git(cwd: string, ...args: string[]): string {
  return execFileSync("git", args, { cwd, encoding: "utf8", env: GIT_ENV }).trim();
}

async function writeIn(root: string, relative: string, content: string): Promise<void> {
  await mkdir(dirname(join(root, relative)), { recursive: true });
  await writeFile(join(root, relative), content);
}

const USER = "owner-1";
const REPO_ID = "repo-1";
const RUN = "run-apply";

describe("applying and cleaning up a run's review branch (real git)", () => {
  let base: string;
  let repo: string;
  let workspaces: WorkflowWorkspaces;
  const runRef = { userId: USER, repoId: REPO_ID, runId: RUN };
  const ref = (taskId: string) => ({ ...runRef, taskId });

  beforeEach(async () => {
    base = await mkdtemp(join(await artifactsRoot(), "jait-wf-apply-"));
    repo = join(base, "repo");
    await mkdir(repo);
    git(repo, "init", "-q", "-b", "main");
    git(repo, "config", "user.email", "workflow-test@example.invalid");
    git(repo, "config", "user.name", "Workflow Test");
    await writeIn(repo, "README.md", "base\n");
    git(repo, "add", "README.md");
    git(repo, "commit", "-q", "-m", "base");
    const owned = { id: REPO_ID, userId: USER, localPath: repo, deviceId: null };
    const repositories = { getById: (id: string) => (id === REPO_ID ? owned : undefined) } as unknown as Pick<RepositoryService, "getById">;
    workspaces = new WorkflowWorkspaces({ root: join(base, "worktrees"), repositories });
  });

  afterEach(async () => {
    await rm(base, { recursive: true, force: true });
  });

  async function landTask(taskId: string, file: string, content: string): Promise<void> {
    const location = await workspaces.prepareWrite(ref(taskId), ["docs"]);
    await writeIn(location.path, file, content);
    await workspaces.integrate(ref(taskId), ["docs"], `workflow ${RUN}: ${taskId}`);
  }

  it("reports the review branch, applies it into the current branch, and then reports it applied", async () => {
    const before = await workspaces.integrationStatus(runRef);
    expect(before).toMatchObject({ exists: false, targetBranch: "main", applied: false });

    await landTask("A", "docs/a.md", "a\n");
    const status = await workspaces.integrationStatus(runRef);
    expect(status).toMatchObject({ exists: true, branch: integrationBranchName(RUN), targetBranch: "main", applied: false, commitsAhead: 2 });
    expect(status.changedFiles).toEqual(["docs/a.md"]);
    expect(status.worktrees).toBe(2);

    const applied = await workspaces.apply(runRef);
    expect(applied).toMatchObject({ targetBranch: "main", merged: true });
    expect(await readFile(join(repo, "docs/a.md"), "utf8")).toBe("a\n");
    expect(git(repo, "branch", "--show-current")).toBe("main");
    await expect(workspaces.integrationStatus(runRef)).resolves.toMatchObject({ applied: true, commitsAhead: 0 });
    // Applying again changes nothing.
    await expect(workspaces.apply(runRef)).resolves.toMatchObject({ merged: false });
  });

  it("refuses a dirty checkout or a detached HEAD, and aborts a conflicting merge without changing the checkout", async () => {
    await landTask("A", "docs/a.md", "from the run\n");
    await writeIn(repo, "README.md", "local edit\n");
    await expect(workspaces.apply(runRef)).rejects.toThrow(WorkspaceError);
    git(repo, "checkout", "-q", "README.md");

    git(repo, "checkout", "-q", "--detach");
    await expect(workspaces.apply(runRef)).rejects.toThrow(/not on a branch/);
    git(repo, "checkout", "-q", "main");

    await writeIn(repo, "docs/a.md", "from the owner\n");
    git(repo, "add", "docs/a.md");
    git(repo, "commit", "-q", "-m", "owner change");
    const head = git(repo, "rev-parse", "HEAD");
    await expect(workspaces.apply(runRef)).rejects.toThrow(WorkspaceConflictError);
    expect(git(repo, "rev-parse", "HEAD")).toBe(head);
    expect(git(repo, "status", "--porcelain")).toBe("");
    expect(await readFile(join(repo, "docs/a.md"), "utf8")).toBe("from the owner\n");
  });

  it("removes clean worktrees, keeps dirty ones, and deletes only branches whose work is merged", async () => {
    await landTask("A", "docs/a.md", "a\n");
    const dirty = await workspaces.prepareWrite(ref("B"), ["docs"]);
    await writeIn(dirty.path, "docs/b.md", "unfinished\n");

    const first = await workspaces.cleanup(runRef, { deleteMergedBranches: true });
    expect(first.kept).toEqual([dirty.path]);
    expect(first.removed).toHaveLength(2);
    expect(existsSync(workspaces.taskPath(RUN, "A"))).toBe(false);
    expect(existsSync(dirty.path)).toBe(true);
    // A's work is in the review branch, so its branch goes. B is checked out and unmerged, and
    // the review branch is not applied yet, so both stay.
    expect(first.deletedBranches).toEqual([taskBranchName(RUN, "A")]);
    expect(git(repo, "branch", "--list", integrationBranchName(RUN))).not.toBe("");
    expect(git(repo, "branch", "--list", taskBranchName(RUN, "B"))).not.toBe("");

    await workspaces.apply(runRef);
    const second = await workspaces.cleanup(runRef, { deleteMergedBranches: true });
    expect(second.deletedBranches).toEqual([integrationBranchName(RUN)]);
    expect(second.kept).toEqual([dirty.path]);
  });
});
