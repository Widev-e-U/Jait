import { SelectField } from '@/components/ui/select'
import { useEffect, useId, useRef, useState, type FormEvent } from 'react'
import { Check, ChevronDown, FolderTree, GitBranch } from 'lucide-react'
import { Button } from '@/components/ui/button'
import {
  DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuLabel,
  DropdownMenuRadioGroup, DropdownMenuRadioItem, DropdownMenuSeparator,
  DropdownMenuSub, DropdownMenuSubContent, DropdownMenuSubTrigger, DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { Input } from '@/components/ui/input'
import { gitApi, refreshGitChangeCounts } from '@/lib/git-service'
import { onGitMutation, type GitInventory, type GitStatusResult } from '@/lib/git-transport'
import { LoadingIndicator, LoadingState } from '@/components/ui/loading-state'

const refreshIntervalMs = 5_000
const branchNamePattern = /^[a-zA-Z0-9_][a-zA-Z0-9._/-]*$/

interface Props {
  cwd: string
  nodeId?: string | null
  status: GitStatusResult
  busy: boolean
  refreshing: boolean
  autoFetchMode: string
  onAutoFetchChange: (value: string) => void
  onRefresh: () => void
  onPull: () => void
  onSync: () => void
  onCommitPush: () => void
}

export function SourceControlRepository({
  cwd, nodeId, status, busy, refreshing, autoFetchMode,
  onAutoFetchChange, onRefresh, onPull, onSync, onCommitPush,
}: Props) {
  const [detailsOpen, setDetailsOpen] = useState(false)
  const detailsId = useId()
  const branchTrigger = useRef<HTMLButtonElement>(null)
  const [inventory, setInventory] = useState<GitInventory>()
  const [inventoryError, setInventoryError] = useState(false)
  const [actionError, setActionError] = useState<string>()
  const [action, setAction] = useState<string>()
  const [createMode, setCreateMode] = useState<'branch' | 'worktree'>('branch')
  const [name, setName] = useState('')
  const [activity, setActivity] = useState<string>()
  const [refreshVersion, setRefreshVersion] = useState(0)
  const previous = useRef<{ status?: string; inventory?: string }>({})

  useEffect(() => {
    let stopped = false
    let pending = false
    let timer: ReturnType<typeof setTimeout>
    const refresh = async (includeStatus = false) => {
      if (pending || stopped) return
      pending = true
      try {
        const [result] = await Promise.all([
          gitApi.inventory(cwd, nodeId),
          includeStatus ? refreshGitChangeCounts(nodeId, cwd) : undefined,
        ])
        if (stopped) return
        setInventory(result)
        setInventoryError(false)
      } catch {
        if (!stopped) setInventoryError(true)
      } finally {
        pending = false
      }
    }
    const tick = async () => {
      if (document.visibilityState === 'visible') await refresh(true)
      if (!stopped) timer = setTimeout(tick, refreshIntervalMs)
    }
    const onVisible = () => {
      if (document.visibilityState === 'visible') void refresh(true)
    }
    void refresh()
    timer = setTimeout(tick, refreshIntervalMs)
    document.addEventListener('visibilitychange', onVisible)
    const unsubscribe = onGitMutation((target, targetNode) => {
      if (target === cwd && (targetNode ?? 'gateway') === (nodeId || 'gateway')) void refresh(true)
    })
    return () => {
      stopped = true
      clearTimeout(timer)
      document.removeEventListener('visibilitychange', onVisible)
      unsubscribe()
    }
  }, [cwd, nodeId, refreshVersion])

  const statusVersion = JSON.stringify([status.branch, status.index, status.workingTree, status.aheadCount, status.behindCount])
  const inventoryVersion = inventory && JSON.stringify(inventory)
  useEffect(() => {
    const filesChanged = statusVersion && previous.current.status !== undefined && statusVersion !== previous.current.status
    const repoChanged = inventoryVersion && previous.current.inventory !== undefined && inventoryVersion !== previous.current.inventory
    if (statusVersion) previous.current.status = statusVersion
    if (inventoryVersion) previous.current.inventory = inventoryVersion
    if (filesChanged || repoChanged) {
      setActivity(filesChanged ? 'Changes updated' : 'Branches or worktrees updated')
    }
  }, [statusVersion, inventoryVersion])

  useEffect(() => {
    if (!activity) return
    const timer = setTimeout(() => setActivity(undefined), 4_000)
    return () => clearTimeout(timer)
  }, [activity])

  const localBranches = inventory?.branches.filter((branch) => !branch.remote) ?? []
  const remoteBranches = inventory?.branches.filter((branch) => branch.remote) ?? []
  const currentWorktree = inventory?.worktrees.find((worktree) => worktree.current)
  const currentBranch = currentWorktree ? currentWorktree.branch : status.branch
  const branchesInUse = new Set(inventory?.worktrees.filter((worktree) => !worktree.current).map((worktree) => worktree.branch))
  const disabled = busy || action !== undefined

  const run = async (label: string, operation: () => Promise<unknown>) => {
    if (disabled) return
    setAction(label)
    setActionError(undefined)
    try {
      await operation()
    } catch (error) {
      setActionError(error instanceof Error ? error.message : `${label} failed`)
    } finally {
      setAction(undefined)
      setRefreshVersion((version) => version + 1)
    }
  }

  const create = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    const branch = name.trim()
    if (!branchNamePattern.test(branch)) {
      setActionError('Use letters, numbers, slashes, dots, underscores or hyphens. Start with a letter, number or underscore.')
      return
    }
    void run(createMode === 'branch' ? 'Creating branch' : 'Creating worktree', async () => {
      if (createMode === 'branch') await gitApi.createBranch(cwd, branch, undefined, nodeId)
      else await gitApi.createWorktree(cwd, 'HEAD', branch, undefined, nodeId)
      setName('')
    })
  }

  return (
    <div className="min-w-0 shrink-0 px-1.5 pt-1.5 text-sm">
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button ref={branchTrigger} variant="ghost" size="panel" className="max-w-full" aria-label={`Select branch (${currentBranch ?? 'Detached HEAD'})`}>
            <GitBranch aria-hidden="true" className="size-icon-md shrink-0" />
            <span className="truncate">{currentBranch ?? 'Detached HEAD'}</span>
            <ChevronDown aria-hidden="true" className="size-icon-xs shrink-0" />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="start" className="w-64 max-w-[var(--radix-dropdown-menu-content-available-width)]">
          <DropdownMenuItem disabled={disabled} onSelect={() => void run('Fetching remotes', () => gitApi.fetch(cwd, true, nodeId))}>Fetch all remotes</DropdownMenuItem>
          <DropdownMenuItem disabled={disabled || !currentBranch} onSelect={onPull}>
            Pull{status.behindCount ? ` (${status.behindCount} incoming)` : ''}
          </DropdownMenuItem>
          <DropdownMenuItem disabled={disabled || !currentBranch} onSelect={onSync}>Sync changes</DropdownMenuItem>
          {!!status.aheadCount && (
            <DropdownMenuItem disabled={disabled || !currentBranch} onSelect={onCommitPush}>
              Commit &amp; push ({status.aheadCount} outgoing)
            </DropdownMenuItem>
          )}
          <DropdownMenuItem disabled={refreshing} onSelect={() => {
            onRefresh()
            setRefreshVersion((version) => version + 1)
          }}>Refresh Git status</DropdownMenuItem>
          <DropdownMenuSub>
            <DropdownMenuSubTrigger>Auto-fetch</DropdownMenuSubTrigger>
            <DropdownMenuSubContent>
              <DropdownMenuRadioGroup value={autoFetchMode} onValueChange={onAutoFetchChange}>
                <DropdownMenuRadioItem value="false">Off</DropdownMenuRadioItem>
                <DropdownMenuRadioItem value="true">Origin</DropdownMenuRadioItem>
                <DropdownMenuRadioItem value="all">All remotes</DropdownMenuRadioItem>
              </DropdownMenuRadioGroup>
            </DropdownMenuSubContent>
          </DropdownMenuSub>
          <DropdownMenuSeparator />
          <DropdownMenuItem aria-controls={detailsOpen ? detailsId : undefined} onSelect={() => setDetailsOpen(!detailsOpen)}>
            {detailsOpen ? 'Hide' : 'Show'} branches &amp; worktrees
          </DropdownMenuItem>
          <DropdownMenuSeparator />
          <DropdownMenuLabel>Switch branch</DropdownMenuLabel>
          <div className="max-h-40 overflow-y-auto">
            {localBranches.map(({ name: branch }) => {
              const current = branch === currentBranch
              const inUse = branchesInUse.has(branch)
              return (
                <DropdownMenuItem key={branch} disabled={disabled || current || inUse || !branchNamePattern.test(branch)} onSelect={() => void run('Switching branch', () => gitApi.switchBranch(cwd, branch, nodeId))}>
                  <span className="min-w-0 flex-1 break-all">{branch}</span>
                  {current && <><Check aria-hidden="true" className="size-icon-sm" /><span className="sr-only">Current</span></>}
                  {inUse && <span className="shrink-0 text-xs">In use</span>}
                </DropdownMenuItem>
              )
            })}
            {localBranches.length === 0 && (
              <DropdownMenuItem disabled>
                {inventoryError ? 'Branches unavailable' : inventory ? 'No local branches' : <><LoadingIndicator /> Loading branches…</>}
              </DropdownMenuItem>
            )}
          </div>
        </DropdownMenuContent>
      </DropdownMenu>
      <div role="status" aria-atomic="true" className="sr-only">{activity}</div>
      {action && <p role="status" className="px-2 text-xs text-muted-foreground">{action}…</p>}
      {actionError && <p role="alert" className="break-words px-2 text-xs text-destructive">{actionError}</p>}
      {detailsOpen && (
        <section id={detailsId} aria-label="Branches and worktrees" className="mt-1 rounded-md border border-border/70">
          <button type="button" className="flex min-h-11 w-full items-center gap-2 rounded-md px-2 text-left text-muted-foreground hover:bg-muted/40 focus-visible:outline focus-visible:outline-ring" aria-expanded="true" aria-controls={`${detailsId}-content`} onClick={() => {
            setDetailsOpen(false)
            branchTrigger.current?.focus()
          }}>
            <GitBranch aria-hidden="true" className="size-icon-md shrink-0" />
            <span className="min-w-0 flex-1 text-foreground">Branches{inventory && ` · ${localBranches.length + remoteBranches.length}`}</span>
            <FolderTree aria-hidden="true" className="size-icon-md shrink-0" />
            <span className="text-foreground">Worktrees{inventory && ` · ${inventory.worktrees.length}`}</span>
            <ChevronDown aria-hidden="true" className="size-icon-sm shrink-0 rotate-180" />
          </button>
          <div id={`${detailsId}-content`} className="max-h-[min(35dvh,20rem)] space-y-3 overflow-y-auto overscroll-contain border-t border-border/70 p-2">
            {inventory && (
              <>
                <div>
                  <h3 className="ui-eyebrow px-1">Local branches</h3>
                  {localBranches.length === 0 && <p className="px-1 text-muted-foreground">No local branches</p>}
                  <ul>
                    {localBranches.map(({ name: branch }) => (
                      <li key={branch} className="flex min-w-0 items-center gap-2 px-1 py-1">
                        <span className="flex-1 break-all">{branch}</span>
                        {branch === currentBranch && <span className="text-xs text-muted-foreground">Current</span>}
                        {branchesInUse.has(branch) && <span className="text-xs text-muted-foreground">In use</span>}
                      </li>
                    ))}
                  </ul>
                </div>
                {remoteBranches.length > 0 && (
                  <details>
                    <summary className="min-h-8 cursor-pointer px-1 text-muted-foreground">Remote branches · {remoteBranches.length}</summary>
                    <ul>{remoteBranches.map(({ name: branch }) => <li key={branch} className="break-all px-1 py-1">{branch}</li>)}</ul>
                  </details>
                )}
                <div>
                  <h3 className="ui-eyebrow px-1">Worktrees</h3>
                  <ul className="divide-y divide-border/60">
                    {inventory.worktrees.map((worktree) => (
                      <li key={worktree.path} className="px-1 py-2">
                        <div className="flex flex-wrap items-baseline gap-x-2 gap-y-0.5">
                          <span className="break-all">{worktree.branch ?? (worktree.bare ? 'Bare repository' : `Detached HEAD${worktree.head ? ` · ${worktree.head.slice(0, 7)}` : ''}`)}</span>
                          {worktree.current && <span className="text-xs text-muted-foreground">Current</span>}
                          {worktree.locked && <span className="text-xs text-muted-foreground">Locked</span>}
                          {worktree.prunable && <span className="text-xs text-muted-foreground">Missing</span>}
                        </div>
                        <div className="break-all text-xs text-muted-foreground">{worktree.path}</div>
                      </li>
                    ))}
                  </ul>
                </div>
                <form className="space-y-2" onSubmit={create}>
                  <label className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
                    <span>Create</span>
                    <SelectField aria-label="Create" className="min-h-11 w-auto text-foreground"
                      value={createMode} onValueChange={value => setCreateMode(value === 'branch' ? 'branch' : 'worktree')}
                      disabled={disabled} options={[
                        { value: 'branch', label: 'Branch and switch' },
                        { value: 'worktree', label: 'Worktree with new branch' },
                      ]} />
                  </label>
                  <div className="flex flex-wrap gap-2">
                    <Input className="min-h-11 min-w-24 flex-1" aria-label="New branch name" placeholder="New branch name" value={name} onChange={(event) => setName(event.target.value)} disabled={disabled} />
                    <Button className="min-h-11" type="submit" size="sm" disabled={disabled || !name.trim()}>Create</Button>
                  </div>
                </form>
              </>
            )}
            {inventoryError && <p className="text-xs text-muted-foreground">Repository details couldn’t be refreshed.</p>}
            {!inventory && !inventoryError && <LoadingState label="Loading repository details…" variant="inline" />}
          </div>
        </section>
      )}
    </div>
  )
}
