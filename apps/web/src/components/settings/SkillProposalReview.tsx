import { useCallback, useEffect, useMemo, useState } from 'react'
import { buildReviewHunks } from '@/components/project/review-hunks'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import type { ProjectRecord } from '@/hooks/useProjects'
import { getApiUrl } from '@/lib/gateway-url'
import { LoadingState } from '@/components/ui/loading-state'

type ProposalStatus = 'pending' | 'applying' | 'applied' | 'rejected'
interface Proposal {
  id: string
  skillId: string
  sourceSessionId: string
  status: ProposalStatus
}
interface ProposalDetail extends Proposal {
  beforeContent: string
  afterContent: string
}

type Request = <T>(path: string, options?: RequestInit) => Promise<T>

const statusLabels: Record<ProposalStatus, string> = {
  pending: 'Awaiting review',
  applying: 'Applying',
  applied: 'Applied',
  rejected: 'Rejected',
}

function ProposalDiff({ original, modified }: { original: string; modified: string }) {
  const diff = useMemo(() => {
    const before = original.split('\n')
    const after = modified.split('\n')
    if (before.length * after.length > 200_000 || before.length + after.length > 1_000) return null
    return buildReviewHunks(original, modified).flatMap((hunk) => [
      ...before.slice(Math.max(0, hunk.originalStartLineNumber - 1), hunk.originalEndLineNumber).map((text, index) => ({
        kind: 'remove' as const, number: hunk.originalStartLineNumber + index, text,
      })),
      ...after.slice(Math.max(0, hunk.modifiedStartLineNumber - 1), hunk.modifiedEndLineNumber).map((text, index) => ({
        kind: 'add' as const, number: hunk.modifiedStartLineNumber + index, text,
      })),
    ])
  }, [original, modified])

  if (!diff) return (
    <div className="grid gap-3 md:grid-cols-2">
      {[['Current', original], ['Proposed', modified]].map(([label, content]) => (
        <section key={label} className="min-w-0 overflow-hidden rounded-md border">
          <h4 className="border-b bg-muted/40 px-3 py-2 text-sm font-medium">{label}</h4>
          <pre className="max-h-80 overflow-auto p-3 text-xs">{content}</pre>
        </section>
      ))}
    </div>
  )

  return (
    <section aria-label="Skill changes" className="max-h-80 overflow-auto rounded-md border font-mono text-xs leading-6">
      {diff.length === 0 && <p className="p-3 text-muted-foreground">No text changes.</p>}
      {diff.map(({ kind, number, text }) => (
        <div key={`${kind}-${number}`} className={kind === 'add' ? 'flex bg-emerald-500/10' : 'flex bg-red-500/10'}>
          <span className="w-14 shrink-0 px-2 text-right tabular-nums text-muted-foreground">{number}</span>
          <span className="shrink-0 pr-2" aria-label={kind === 'add' ? 'Added' : 'Removed'}>{kind === 'add' ? '+' : '−'}</span>
          <code className="min-w-0 whitespace-pre-wrap break-words pr-3">{text}</code>
        </div>
      ))}
    </section>
  )
}

function ProjectProposals({ projectId, request }: { projectId: string; request: Request }) {
  const base = `/api/projects/${encodeURIComponent(projectId)}/skill-proposals`
  const [proposals, setProposals] = useState<Proposal[] | null>(null)
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [detail, setDetail] = useState<ProposalDetail | null>(null)
  const [listError, setListError] = useState('')
  const [detailError, setDetailError] = useState('')
  const [action, setAction] = useState<'apply' | 'reject' | null>(null)
  const [refresh, setRefresh] = useState(0)

  useEffect(() => {
    const controller = new AbortController()
    void request<{ proposals: Proposal[] }>(base, { signal: controller.signal }).then(({ proposals: next }) => {
      if (controller.signal.aborted) return
      setProposals(next)
      setSelectedId((id) => next.some((proposal) => proposal.id === id) ? id : next[0]?.id ?? null)
    }, (error: Error) => {
      if (!controller.signal.aborted) setListError(error.message)
    })
    return () => controller.abort()
  }, [base, refresh, request])

  useEffect(() => {
    if (!selectedId) return
    const controller = new AbortController()
    void request<ProposalDetail>(`${base}/${encodeURIComponent(selectedId)}`, { signal: controller.signal }).then((next) => {
      if (!controller.signal.aborted) setDetail(next)
    }, (error: Error) => {
      if (!controller.signal.aborted) setDetailError(error.message)
    })
    return () => controller.abort()
  }, [base, refresh, request, selectedId])

  async function resolve(nextAction: 'apply' | 'reject') {
    if (!detail || detail.id !== selectedId || action) return
    setAction(nextAction)
    setDetailError('')
    try {
      const resolved = await request<ProposalDetail>(`${base}/${encodeURIComponent(detail.id)}/${nextAction}`, { method: 'POST' })
      setDetail(resolved)
      setProposals((previous) => previous?.map((proposal) => proposal.id === resolved.id ? resolved : proposal) ?? null)
    } catch (error) {
      setDetailError(error instanceof Error ? error.message : 'Could not update the proposal.')
    } finally {
      setAction(null)
    }
  }

  const selected = detail?.id === selectedId ? detail : null
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-2">
        {proposals && proposals.length > 0 && (
          <Select value={selectedId ?? ''} disabled={action !== null} onValueChange={(id) => {
            setDetail(null)
            setDetailError('')
            setSelectedId(id)
          }}>
            <SelectTrigger aria-label="Skill proposal" className="w-72 max-w-full"><SelectValue /></SelectTrigger>
            <SelectContent>
              {proposals.map((proposal) => (
                <SelectItem key={proposal.id} value={proposal.id}>
                  {proposal.skillId} · {statusLabels[proposal.status]}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        )}
        <Button type="button" variant="outline" size="sm" disabled={action !== null} onClick={() => {
          setDetail(null)
          setListError('')
          setDetailError('')
          setRefresh((value) => value + 1)
        }}>Refresh</Button>
      </div>
      {listError ? <p role="alert" className="text-sm text-destructive">{listError}</p> : !proposals ? (
        <LoadingState label="Loading proposals…" variant="inline" className="text-sm" />
      ) : proposals.length === 0 ? (
        <p className="text-sm text-muted-foreground">No skill proposals for this project.</p>
      ) : null}
      {detailError && <p role="alert" className="text-sm text-destructive">{detailError}</p>}
      {selectedId && !selected && !detailError && <LoadingState label="Loading change…" variant="inline" className="text-sm" />}
      {selected && (
        <div className="space-y-3">
          <div className="flex flex-wrap items-center gap-2">
            <h3 className="break-all font-medium">{selected.skillId}/SKILL.md</h3>
            <Badge variant="secondary">{statusLabels[selected.status]}</Badge>
            <a href={`/chat?sessionId=${encodeURIComponent(selected.sourceSessionId)}`} className="text-sm text-muted-foreground underline underline-offset-4">Source chat</a>
          </div>
          <ProposalDiff original={selected.beforeContent} modified={selected.afterContent} />
          {(selected.status === 'pending' || selected.status === 'applying') && (
            <div className="flex flex-wrap gap-2">
              {selected.status === 'pending' && (
                <Button type="button" variant="outline" disabled={action !== null} onClick={() => void resolve('reject')}>Reject</Button>
              )}
              <Button type="button" disabled={action !== null} onClick={() => void resolve('apply')}>
                {selected.status === 'applying' ? 'Resume applying' : 'Apply change'}
              </Button>
            </div>
          )}
        </div>
      )}
    </div>
  )
}

export function SkillProposalReview({ token }: { token: string | null }) {
  const [projects, setProjects] = useState<ProjectRecord[] | null>(null)
  const [projectId, setProjectId] = useState('')
  const [error, setError] = useState('')
  const request: Request = useCallback(async (path, options) => {
    const response = await fetch(`${getApiUrl()}${path}`, {
      ...options,
      headers: token ? { Authorization: `Bearer ${token}` } : undefined,
    })
    if (!response.ok) {
      if (response.status === 404) throw new Error('Skill proposals are unavailable for this project on the connected gateway.')
      if (response.status === 409) {
        const body = await response.json().catch(() => null) as { error?: string } | null
        throw new Error(body?.error ?? 'The proposal or skill has changed. Refresh the review before applying it.')
      }
      throw new Error(`Skill proposal request failed (HTTP ${response.status}).`)
    }
    return response.json()
  }, [token])

  useEffect(() => {
    const controller = new AbortController()
    void request<{ projects: ProjectRecord[] }>('/api/projects?status=active', { signal: controller.signal }).then(({ projects: all }) => {
      if (controller.signal.aborted) return
      const local = all.filter((project) => project.kind === 'workspace' && project.rootPath && (!project.nodeId || project.nodeId === 'gateway') && project.canManageProject !== false)
      setProjects(local)
      setProjectId(local[0]?.id ?? '')
    }, (error: Error) => {
      if (!controller.signal.aborted) setError(error.message)
    })
    return () => controller.abort()
  }, [request])

  return (
    <Card className="space-y-4 p-5">
      <div>
        <h2 className="text-base font-medium">Skill proposals</h2>
        <p className="text-sm text-muted-foreground">Review suggested changes to a project skill before applying them.</p>
      </div>
      {error ? <p role="alert" className="text-sm text-destructive">{error}</p> : !projects ? (
        <LoadingState label="Loading projects…" variant="inline" className="text-sm" />
      ) : projects.length === 0 ? (
        <p className="text-sm text-muted-foreground">No local projects available for review.</p>
      ) : (
        <Select value={projectId} onValueChange={setProjectId}>
          <SelectTrigger aria-label="Project" className="w-72 max-w-full"><SelectValue /></SelectTrigger>
          <SelectContent>
            {projects.map((project) => <SelectItem key={project.id} value={project.id}>{project.title || project.rootPath}</SelectItem>)}
          </SelectContent>
        </Select>
      )}
      {projectId && <ProjectProposals key={projectId} projectId={projectId} request={request} />}
    </Card>
  )
}
