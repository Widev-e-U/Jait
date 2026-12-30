import type { ProjectOpenData } from '@jait/shared'

interface OpenRequest {
  path: string
  sessionId: string
  nodeId: string
  openPanel?: boolean
  strictNode?: boolean
}

export function projectOpenMessage(code: string | undefined, remote: boolean) {
  switch (code) {
    case 'NODE_OFFLINE':
    case 'REMOTE_NODE_UNAVAILABLE':
      return 'Reconnect the paired device to open project files.'
    case 'FOLDER_ACCESS_REQUIRED':
      return 'Open this folder in Jait on the paired device to renew access.'
    case 'FILESYSTEM_ACCESS_DENIED':
      return 'Allow file access for this device to browse the project.'
    case 'PROJECT_BINDING_CHANGED':
      return 'The project folder or device changed. Reopen the project.'
    case 'NOT_IMPLEMENTED':
      if (remote) return 'This gateway cannot open files on the paired device. Update the gateway and try again.'
      break
    case 'NODE_BUSY':
      return 'The paired device is busy. Try again in a moment.'
    case 'REMOTE_FILE_ERROR':
      return 'Could not read the file or folder on the paired device.'
    case 'NODE_TIMEOUT':
      return 'Opening project files timed out. Try again.'
  }
  return remote ? 'Could not open files on the paired device. Check its connection and folder access.' : 'Failed to open project files.'
}

// Session selection and saved panel restoration can overlap. A second open
// replaces the first surface, so share identical requests only while pending.
export function createProjectOpener(apiUrl: string) {
  const pending = new Map<string, Promise<ProjectOpenData>>()
  return (request: OpenRequest) => {
    const { path, sessionId, nodeId, openPanel, strictNode } = request
    const body = JSON.stringify({ path, sessionId, nodeId, openPanel, strictNode })
    const existing = pending.get(body)
    if (existing) return existing
    const remote = nodeId !== 'gateway'
    const open = async () => {
      const response = await fetch(`${apiUrl}/api/project/open`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        signal: AbortSignal.timeout(20_000),
        body,
      }).catch((error: unknown) => {
        if (error instanceof Error && error.name === 'TimeoutError') {
          throw new Error(projectOpenMessage('NODE_TIMEOUT', remote))
        }
        throw new Error(projectOpenMessage(undefined, remote))
      })
      const data = await response.json().catch(() => null)
      if (!response.ok) {
        const message = !remote && typeof data?.message === 'string' ? data.message : projectOpenMessage(data?.error, remote)
        throw new Error(message)
      }
      if (!data?.surfaceId || !data?.projectRoot || (remote && (data.nodeId !== nodeId || data.projectRoot !== path))) {
        throw new Error(projectOpenMessage('PROJECT_BINDING_CHANGED', remote))
      }
      const project = data as ProjectOpenData
      return remote ? { ...project, sessionId } : project
    }
    const result = open().finally(() => pending.delete(body))
    pending.set(body, result)
    return result
  }
}
