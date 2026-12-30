import type { ProjectOpenData } from '@jait/shared'

export type ActiveProjectState = (ProjectOpenData & { opening?: boolean; sessionId?: string }) | null

// A paired connection is authorized for one chat, even if another chat
// uses the very same folder and device.
export function canReuseProjectSurface(
  current: ActiveProjectState,
  root: string,
  nodeId: string,
  sessionId: string | null,
): current is NonNullable<ActiveProjectState> {
  return Boolean(current?.surfaceId)
    && current?.projectRoot === root
    && (current.nodeId ?? 'gateway') === nodeId
    && (nodeId === 'gateway' || Boolean(sessionId && current.sessionId === sessionId))
}

export interface ProjectSwitchTarget {
  rootPath: string | null
  nodeId: string | null
}

export function activeProjectDuringSwitch(
  current: ActiveProjectState,
  target: ProjectSwitchTarget,
  willOpen = true,
): ActiveProjectState {
  const projectRoot = target.rootPath?.trim()
  if (!projectRoot) return null
  const nodeId = target.nodeId?.trim() || 'gateway'
  if (!willOpen) {
    return canReuseProjectSurface(current, projectRoot, nodeId, null)
      ? { ...current, opening: false }
      : null
  }
  return {
    surfaceId: '',
    projectRoot,
    nodeId,
    opening: true,
  }
}

export function areActiveProjectsEqual(a: ActiveProjectState, b: ActiveProjectState) {
  return a?.surfaceId === b?.surfaceId
    && a?.projectRoot === b?.projectRoot
    && (a?.nodeId ?? 'gateway') === (b?.nodeId ?? 'gateway')
    && a?.sessionId === b?.sessionId
    && Boolean(a?.opening) === Boolean(b?.opening)
    && Boolean(a?.readOnly) === Boolean(b?.readOnly)
}
