import type { ChatLoop } from '@jait/shared'

// The gateway reviews revision N and saves its verdict on N + 1. Never attach a
// previous review to a newer checkpoint, or treat a count as a passing check.
export function loopProgress(loop: ChatLoop, approval = false) {
  const steps = loop.milestones ?? loop.criteria
  const done = loop.status === 'completed' ? steps.length : loop.completedMilestones ?? 0
  const finished = done === steps.length
  const running = loop.status === 'running'
  const waitReason = loop.waitForExecution ? 'Waiting for terminal command'
    : (loop.continuation?.waitUntil ?? 0) > Date.now() ? 'Waiting for next round' : undefined
  const status = !running ? loop.status : approval ? 'Needs approval' : waitReason ? 'Waiting'
    : finished ? 'Goal met' : 'Running'
  const statusText = status === 'Waiting' ? waitReason ?? status : status === 'waiting' ? 'Waiting for your answer' : status
  const active = status === 'Running'
  const flaggedChecks = loop.stalledChecks ?? 0
  const unconfirmedChecks = running && flaggedChecks >= 2 ? flaggedChecks : 0
  const observed = loop.measurement
  const measured = observed?.milestone === undefined || observed.milestone === done ? observed : undefined
  const ratio = measured ? measured.completed / measured.total : undefined
  const percent = ratio === undefined ? undefined : ratio === 1 ? 100 : Math.min(99, Math.round(100 * ratio))
  const tracking = loop.progressSnapshot?.status
  const suffix = tracking === 'current' ? ' · Auto' : tracking === 'stale' ? ' · Stale' : ''
  const reading = measured ? `${measured.completed}/${measured.total} ${measured.unit} · ${percent}%${suffix}`
    : tracking === 'error' ? 'Progress unavailable' : undefined
  const review = loop.monitor?.reviewedRevision === loop.revision - 1 ? loop.monitor : undefined
  const gate = loop.checkResults?.revision === loop.revision - 1 ? loop.checkResults : undefined
  const conditions = loop.criteria.map((title, index) => {
    const results = gate?.results.filter(item => item.criterion === index) ?? []
    const hidden = results.some(item => item.hidden) || loop.checks?.some(item => item.hidden && item.criterion === index)
    const execution = loop.executionEvidence?.find(item => item.criterion === index)
    const checked = results.length ? results.every(item => item.passed) && gate?.guard.passed : undefined
    const verdict = checked ?? review?.criteriaPassed[index] ?? (finished ? true : undefined)
    const evidence = hidden ? undefined : results.map(item => item.detail).filter(Boolean).join('\n')
      || (loop.evidence.length === loop.criteria.length ? loop.evidence[index] : undefined)
    return { title, verdict, evidence, execution: hidden ? undefined : execution }
  })
  const verified = conditions.filter(item => item.verdict).length
  return { steps, done, status, statusText, active, finished, unconfirmedChecks, measured, reading, ratio, percent, conditions, verified, gate, review }
}
