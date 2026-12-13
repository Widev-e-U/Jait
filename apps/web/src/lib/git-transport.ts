/**
 * Git API client — talks to /api/git/* on the Jait gateway.
 *
 * Mirrors the t3code gitReactQuery pattern but uses HTTP instead of IPC.
 */

import { getAuthToken } from './auth-token'
import { getApiUrl } from '@/lib/gateway-url'
import type { ProviderId } from './agents-api'
export { isMissingGitIdentityError } from './git-errors'

const API_URL = getApiUrl()

// ── Types (matching gateway GitService) ──────────────────────────────

export type GitStackedAction = 'commit' | 'commit_push' | 'commit_push_pr'
export type GitRemoteProvider = 'github' | 'azure-devops' | 'gitlab' | 'bitbucket' | 'gitea' | 'unknown' | 'none'

export interface GitStatusFile {
  path: string
  insertions: number
  deletions: number
  /** 'A' = added, 'M' = modified, 'D' = deleted, 'R' = renamed, '?' = untracked */
  status: string
}

export interface GitStatusPr {
  number: number
  title: string
  url: string
  baseBranch: string
  headBranch: string
  state: 'open' | 'closed' | 'merged'
}

export interface GitStatusResult {
  branch: string | null
  hasWorkingTreeChanges: boolean
  index: {
    files: GitStatusFile[]
    insertions: number
    deletions: number
  }
  workingTree: {
    files: GitStatusFile[]
    insertions: number
    deletions: number
  }
  hasUpstream: boolean
  aheadCount: number
  behindCount: number
  pr: GitStatusPr | null
  /** Whether GitHub CLI (`gh`) is installed and authenticated on the server. */
  ghAvailable: boolean
  /** Hosting provider inferred from the preferred remote URL. */
  prProvider: GitRemoteProvider
  /** HTTPS remote URL for the primary remote. */
  remoteUrl: string | null
}

export interface GitBranch {
  name: string
  isRemote: boolean
  current: boolean
  isDefault: boolean
  worktreePath: string | null
}

export interface GitListBranchesResult {
  branches: GitBranch[]
  isRepo: boolean
}

export interface GitInventory {
  branches: { name: string; remote: boolean; head: string }[]
  worktrees: {
    path: string
    branch: string | null
    head: string | null
    current: boolean
    bare: boolean
    locked: boolean
    prunable: boolean
  }[]
}

export interface GitStepResult {
  commit: { status: 'created' | 'skipped_no_changes'; commitSha?: string; subject?: string }
  push: { status: 'pushed' | 'skipped_not_requested' | 'skipped_up_to_date' | 'skipped_no_remote' | 'failed'; branch?: string; upstreamBranch?: string; setUpstream?: boolean; createPrUrl?: string; error?: string }
  branch: { status: 'created' | 'skipped_not_requested'; name?: string }
  pr: { status: 'created' | 'opened_existing' | 'skipped_not_requested' | 'skipped_no_remote'; url?: string; number?: number; baseBranch?: string; headBranch?: string; title?: string }
}

export interface GitDiffResult {
  diff: string
  files: string[]
  hasChanges: boolean
}

export interface GitDiffStatsResult {
  files: number
  insertions: number
  deletions: number
  hasChanges: boolean
}

export interface FileDiffEntry {
  path: string
  /** Original (HEAD) content, empty for new files */
  original: string
  /** Current working-tree content, empty for deleted files */
  modified: string
  /** 'A' = added, 'M' = modified, 'D' = deleted, 'R' = renamed, '?' = untracked */
  status: string
}

export interface GitPullResult {
  status: 'pulled' | 'skipped_up_to_date'
  branch: string
  upstreamBranch: string | null
}

export interface GitSyncResult {
  branch: string
  upstreamBranch: string | null
  pull: { status: 'pulled' | 'skipped_up_to_date' | 'skipped_no_upstream' }
  push: { status: 'pushed' | 'skipped_up_to_date' | 'skipped_no_remote' }
}

export interface GitFetchResult {
  status: 'fetched' | 'skipped_no_remote'
  remote: string | null
  allRemotes: boolean
}

export interface GitWorktreeResult {
  path: string
  branch: string
}

export interface GhStatusResult {
  installed: boolean
  authenticated: boolean
  username: string | null
}

export interface GhAuthResult {
  ok: boolean
  username: string | null
}

export interface ForgeStatusResult {
  provider: GitRemoteProvider
  forgeName: string
  installed: boolean
  authenticated: boolean
  username: string | null
  error?: string
}

export interface ForgeAuthResult {
  ok: boolean
  username: string | null
  error?: string
}

export interface GitIdentity {
  name: string | null
  email: string | null
}

export interface PrCheck {
  name: string
  state: string
  conclusion: string
  startedAt: string
  completedAt: string
  detailsUrl: string
}

// ── Helpers ──────────────────────────────────────────────────────────

function getToken(): string | null {
  return getAuthToken()
}

function authHeaders(json = false): HeadersInit {
  const h: HeadersInit = {}
  if (json) h['Content-Type'] = 'application/json'
  const token = getToken()
  if (token) h['Authorization'] = `Bearer ${token}`
  return h
}

function withNodeId<T extends Record<string, unknown>>(body: T, nodeId?: string | null): T & { nodeId?: string } {
  return nodeId && nodeId !== 'gateway' ? { ...body, nodeId } : body
}

const mutationListeners = new Set<(cwd: string, nodeId?: string) => void>()
export function onGitMutation(listener: (cwd: string, nodeId?: string) => void): () => void {
  mutationListeners.add(listener)
  return () => { mutationListeners.delete(listener) }
}
const mutationPaths = new Set([
  'pull', 'sync', 'fetch', 'run-stacked-action', 'checkout', 'create-branch',
  'discard', 'stage', 'unstage', 'init', 'create-worktree', 'remove-worktree',
])

async function gitPost<T>(path: string, body: unknown): Promise<T> {
  const res = await fetch(`${API_URL}/api/git/${path}`, {
    method: 'POST',
    headers: authHeaders(true),
    body: JSON.stringify(body),
  })
  // Even a failed stacked action can have committed or pulled successfully.
  if (mutationPaths.has(path)) {
    const target = body as { cwd: string; nodeId?: string }
    for (const listener of mutationListeners) listener(target.cwd, target.nodeId)
  }
  if (!res.ok) {
    const err = await res.json().catch(() => ({})) as Record<string, unknown>
    throw new Error((err.error as string) || `Git ${path} failed: ${res.statusText}`)
  }
  return res.json() as Promise<T>
}

// ── Public API ───────────────────────────────────────────────────────

export const gitApi = {
  inventory(cwd: string, nodeId?: string | null): Promise<GitInventory> {
    return gitPost<GitInventory>('inventory', withNodeId({ cwd }, nodeId))
  },

  status(cwd: string, branch?: string, nodeId?: string | null): Promise<GitStatusResult> {
    return gitPost<GitStatusResult>('status', withNodeId({
      cwd,
      ...(branch ? { branch } : {}),
    }, nodeId))
  },

  listBranches(cwd: string, nodeId?: string | null): Promise<GitListBranchesResult> {
    return gitPost<GitListBranchesResult>('branches', withNodeId({ cwd }, nodeId))
  },

  pull(cwd: string, nodeId?: string | null): Promise<GitPullResult> {
    return gitPost<GitPullResult>('pull', withNodeId({ cwd }, nodeId))
  },

  sync(cwd: string, nodeId?: string | null): Promise<GitSyncResult> {
    return gitPost<GitSyncResult>('sync', withNodeId({ cwd }, nodeId))
  },

  fetch(cwd: string, all = false, nodeId?: string | null): Promise<GitFetchResult> {
    return gitPost<GitFetchResult>('fetch', withNodeId({ cwd, all }, nodeId))
  },

  runStackedAction(
    cwd: string,
    action: GitStackedAction,
    opts?: { commitMessage?: string; featureBranch?: boolean; baseBranch?: string; nodeId?: string | null },
  ): Promise<GitStepResult> {
    return gitPost<GitStepResult>('run-stacked-action', withNodeId({
      cwd,
      action,
      ...(opts?.commitMessage ? { commitMessage: opts.commitMessage } : {}),
      ...(opts?.featureBranch ? { featureBranch: true } : {}),
      ...(opts?.baseBranch ? { baseBranch: opts.baseBranch } : {}),
    }, opts?.nodeId))
  },

  checkout(cwd: string, branch: string): Promise<void> {
    return gitPost<void>('checkout', { cwd, branch })
  },

  switchBranch(cwd: string, branch: string, nodeId?: string | null): Promise<void> {
    return gitPost<void>('checkout', withNodeId({ cwd, branch, localBranch: true }, nodeId))
  },

  createBranch(
    cwd: string,
    branch: string,
    baseBranch?: string,
    nodeId?: string | null,
  ): Promise<{ ok: boolean; branch: string }> {
    return gitPost<{ ok: boolean; branch: string }>('create-branch', withNodeId({ cwd, branch, baseBranch }, nodeId))
  },

  /** Discard changes for specific files, or all if paths is omitted/empty. */
  discard(cwd: string, paths?: string[], nodeId?: string | null): Promise<{ ok: boolean; discardedCount: number }> {
    return gitPost<{ ok: boolean; discardedCount: number }>('discard', withNodeId({ cwd, paths }, nodeId))
  },

  /** Stage files (git add). Stages all if paths is omitted/empty. */
  stage(cwd: string, paths?: string[], nodeId?: string | null): Promise<{ ok: boolean }> {
    return gitPost<{ ok: boolean }>('stage', withNodeId({ cwd, paths }, nodeId))
  },

  /** Unstage files (git reset). Unstages all if paths is omitted/empty. */
  unstage(cwd: string, paths?: string[], nodeId?: string | null): Promise<{ ok: boolean }> {
    return gitPost<{ ok: boolean }>('unstage', withNodeId({ cwd, paths }, nodeId))
  },

  init(cwd: string): Promise<void> {
    return gitPost<void>('init', { cwd })
  },

  diff(cwd: string): Promise<GitDiffResult> {
    return gitPost<GitDiffResult>('diff', { cwd })
  },

  diffStats(cwd: string, baseBranch?: string, branch?: string): Promise<GitDiffStatsResult> {
    return gitPost<GitDiffStatsResult>('diff-stats', {
      cwd,
      ...(baseBranch ? { baseBranch } : {}),
      ...(branch ? { branch } : {}),
    })
  },

  fileDiffs(
    cwd: string,
    baseBranch?: string,
    branch?: string,
    nodeId?: string | null,
    paths?: string[],
  ): Promise<FileDiffEntry[]> {
    return gitPost<{ files: FileDiffEntry[] }>('file-diffs', withNodeId({
      cwd,
      ...(baseBranch ? { baseBranch } : {}),
      ...(branch ? { branch } : {}),
      ...(paths?.length ? { paths } : {}),
    }, nodeId)).then(r => r.files)
  },

  createWorktree(
    cwd: string,
    baseBranch: string,
    newBranch: string,
    path?: string,
    nodeId?: string | null,
  ): Promise<GitWorktreeResult> {
    return gitPost<GitWorktreeResult>('create-worktree', withNodeId({ cwd, baseBranch, newBranch, ...(path ? { path } : {}) }, nodeId))
  },

  removeWorktree(cwd: string, path: string, force = false): Promise<void> {
    return gitPost<void>('remove-worktree', { cwd, path, force })
  },

  ghStatus(cwd?: string): Promise<GhStatusResult> {
    return gitPost<GhStatusResult>('gh-status', { ...(cwd ? { cwd } : {}) })
  },

  ghAuth(token: string, cwd?: string): Promise<GhAuthResult> {
    return gitPost<GhAuthResult>('gh-auth', { token, ...(cwd ? { cwd } : {}) })
  },

  forgeStatus(cwd?: string, remoteUrl?: string): Promise<ForgeStatusResult> {
    return gitPost<ForgeStatusResult>('forge-status', { ...(cwd ? { cwd } : {}), ...(remoteUrl ? { remoteUrl } : {}) })
  },

  forgeAuth(token: string, cwd?: string, remoteUrl?: string): Promise<ForgeAuthResult> {
    return gitPost<ForgeAuthResult>('forge-auth', { token, ...(cwd ? { cwd } : {}), ...(remoteUrl ? { remoteUrl } : {}) })
  },

  forgePrChecks(cwd: string, branch: string, remoteUrl?: string): Promise<PrCheck[]> {
    return gitPost<PrCheck[]>('forge-pr-checks', { cwd, branch, ...(remoteUrl ? { remoteUrl } : {}) })
  },

  identity(cwd: string): Promise<GitIdentity> {
    return gitPost<GitIdentity>('identity', { cwd })
  },

  setIdentity(cwd: string, name: string, email: string): Promise<GitIdentity> {
    return gitPost<GitIdentity>('identity', { cwd, name, email })
  },

  prChecks(cwd: string, branch: string): Promise<PrCheck[]> {
    return gitPost<PrCheck[]>('pr-checks', { cwd, branch })
  },

  generateCommitMessage(cwd: string, provider?: ProviderId, model?: string | null, nodeId?: string | null): Promise<{ message: string }> {
    return gitPost<{ message: string }>('generate-commit-message', withNodeId({
      cwd,
      ...(provider ? { provider } : {}),
      ...(model ? { model } : {}),
    }, nodeId))
  },
}

// ── Logic helpers (adapted from t3code GitActionsControl.logic) ──────

export type GitActionIconName = 'commit' | 'push' | 'pr'
export type GitDialogAction = 'commit' | 'push' | 'create_pr'

export interface GitActionMenuItem {
  id: 'commit' | 'push' | 'pr'
  label: string
  disabled: boolean
  icon: GitActionIconName
  kind: 'open_dialog' | 'open_pr'
  dialogAction?: GitDialogAction
}

export interface GitQuickAction {
  label: string
  disabled: boolean
  kind: 'run_action' | 'run_pull' | 'open_pr' | 'show_hint'
  action?: GitStackedAction
  hint?: string
}

export function buildMenuItems(
  gitStatus: GitStatusResult | null,
  isBusy: boolean,
): GitActionMenuItem[] {
  if (!gitStatus) return []

  const hasBranch = gitStatus.branch !== null
  const hasChanges = gitStatus.hasWorkingTreeChanges
  const hasOpenPr = gitStatus.pr?.state === 'open'
  const isBehind = gitStatus.behindCount > 0
  const canCommit = !isBusy && hasChanges
  const canPush = !isBusy && hasBranch && !hasChanges && !isBehind && gitStatus.aheadCount > 0
  const canCreatePr = !isBusy && hasBranch && !hasChanges && !hasOpenPr && gitStatus.aheadCount > 0 && !isBehind
  const canOpenPr = !isBusy && hasOpenPr

  return [
    { id: 'commit', label: 'Commit', disabled: !canCommit, icon: 'commit', kind: 'open_dialog', dialogAction: 'commit' },
    { id: 'push', label: 'Push', disabled: !canPush, icon: 'push', kind: 'open_dialog', dialogAction: 'push' },
    hasOpenPr
      ? { id: 'pr', label: 'Open PR', disabled: !canOpenPr, icon: 'pr', kind: 'open_pr' }
      : { id: 'pr', label: 'Create PR', disabled: !canCreatePr, icon: 'pr', kind: 'open_dialog', dialogAction: 'create_pr' },
  ]
}

export function resolveQuickAction(
  gitStatus: GitStatusResult | null,
  isBusy: boolean,
  isDefaultBranch = false,
): GitQuickAction {
  if (isBusy) return { label: 'Commit', disabled: true, kind: 'show_hint', hint: 'Git action in progress.' }
  if (!gitStatus) return { label: 'Commit', disabled: true, kind: 'show_hint', hint: 'Git status is unavailable.' }

  const hasBranch = gitStatus.branch !== null
  const hasChanges = gitStatus.hasWorkingTreeChanges
  const hasOpenPr = gitStatus.pr?.state === 'open'
  const isAhead = gitStatus.aheadCount > 0
  const isBehind = gitStatus.behindCount > 0

  if (!hasBranch) return { label: 'Commit', disabled: true, kind: 'show_hint', hint: 'Create and checkout a branch before pushing or opening a PR.' }

  if (hasChanges) {
    if (hasOpenPr || isDefaultBranch) return { label: 'Commit & push', disabled: false, kind: 'run_action', action: 'commit_push' }
    return { label: 'Commit, push & create PR', disabled: false, kind: 'run_action', action: 'commit_push_pr' }
  }

  if (!gitStatus.hasUpstream) {
    if (!isAhead) {
      if (hasOpenPr) return { label: 'Open PR', disabled: false, kind: 'open_pr' }
      return { label: 'Push', disabled: true, kind: 'show_hint', hint: 'No local commits to push.' }
    }
    if (hasOpenPr || isDefaultBranch) return { label: 'Push', disabled: false, kind: 'run_action', action: 'commit_push' }
    return { label: 'Push & create PR', disabled: false, kind: 'run_action', action: 'commit_push_pr' }
  }

  if (isAhead && isBehind) return { label: 'Sync branch', disabled: true, kind: 'show_hint', hint: 'Branch has diverged from upstream. Rebase/merge first.' }
  if (isBehind) return { label: 'Pull', disabled: false, kind: 'run_pull' }

  if (isAhead) {
    if (hasOpenPr || isDefaultBranch) return { label: 'Push', disabled: false, kind: 'run_action', action: 'commit_push' }
    return { label: 'Push & create PR', disabled: false, kind: 'run_action', action: 'commit_push_pr' }
  }

  if (hasOpenPr && gitStatus.hasUpstream) return { label: 'Open PR', disabled: false, kind: 'open_pr' }

  return { label: 'Commit', disabled: true, kind: 'show_hint', hint: 'Branch is up to date. No action needed.' }
}

export function buildGitActionProgressStages(input: {
  action: GitStackedAction
  hasCustomCommitMessage: boolean
  hasWorkingTreeChanges: boolean
  forcePushOnly?: boolean
  pushTarget?: string
  featureBranch?: boolean
}): string[] {
  const branchStages = input.featureBranch ? ['Preparing feature branch...'] : []
  const shouldIncludeCommitStages = !input.forcePushOnly && (input.action === 'commit' || input.hasWorkingTreeChanges)
  const commitStages = !shouldIncludeCommitStages ? [] : input.hasCustomCommitMessage ? ['Committing...'] : ['Generating commit message...', 'Committing...']
  const pushStage = input.pushTarget ? `Pushing to ${input.pushTarget}...` : 'Pushing...'
  if (input.action === 'commit') return [...branchStages, ...commitStages]
  if (input.action === 'commit_push') return [...branchStages, ...commitStages, pushStage]
  return [...branchStages, ...commitStages, pushStage, 'Creating PR...']
}

export function summarizeGitResult(result: GitStepResult): { title: string; description?: string } {
  if (result.push.status === 'skipped_no_remote') {
    const sha = result.commit.commitSha?.slice(0, 7)
    return {
      title: sha ? `Committed ${sha}` : 'Committed changes',
      description: 'No remote configured — push skipped. Add a remote with `git remote add <name> <url>` to enable push & PR.',
    }
  }
  if (result.pr.status === 'created' || result.pr.status === 'opened_existing') {
    const prNumber = result.pr.number ? ` #${result.pr.number}` : ''
    const title = `${result.pr.status === 'created' ? 'Created PR' : 'Opened PR'}${prNumber}`
    return result.pr.title ? { title, description: result.pr.title.slice(0, 72) } : { title }
  }
  if (result.push.status === 'pushed') {
    const sha = result.commit.commitSha?.slice(0, 7)
    const branch = result.push.upstreamBranch ?? result.push.branch
    return { title: `Pushed${sha ? ` ${sha}` : ''}${branch ? ` to ${branch}` : ''}`, description: result.commit.subject?.slice(0, 72) }
  }
  if (result.commit.status === 'created') {
    const sha = result.commit.commitSha?.slice(0, 7)
    return { title: sha ? `Committed ${sha}` : 'Committed changes', description: result.commit.subject?.slice(0, 72) }
  }
  return { title: 'Done' }
}
