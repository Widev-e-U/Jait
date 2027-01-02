/** Owner API contracts. Submitted credentials are never part of a machine record. */
export interface MachineSshAccount {
  host: string
  port: number
  username: string
}

export type MachineEndpoint =
  | { kind: 'gateway' }
  | { kind: 'node'; nodeId: string }
  | (MachineSshAccount & {
      kind: 'ssh'
      hostKey: string
      passwordLogin: boolean
      windows: boolean
    })

export interface MachineTask {
  name: string
  command: string
  requires: string[]
  desktop: boolean
}

export interface MachinePolicy {
  enabled: boolean
  slots: number
  reserveCpu: number
  reserveMemoryMib: number
  reserveDiskMib: number
  cpu: number
  memoryMib: number
  diskMib: number
  timeoutSeconds: number
  isolated: boolean
  strictLimits: boolean
  allowCommands: boolean
  tasks: MachineTask[]
  service: string | null
  autoRecover: boolean
}

export interface MachineConfig {
  name: string
  projectId: string
  directory: string
  target: MachineEndpoint
  policy: MachinePolicy
}

export interface MachineVersion {
  id: string
  version: string
}

export interface MachineEnrollment extends Partial<MachineVersion> {
  config: MachineConfig
  connectionId?: string
  loginPassword?: string
  adminPassword?: string
  useSavedLogin?: boolean
  clearAdmin?: boolean
}

export interface MachineHealth {
  platform: 'linux' | 'macos' | 'windows'
  cpu: number
  loadMilli: number
  memoryMib: number
  diskMib: number
  diskTotalMib?: number
  freePercent: number
  tools: string[]
  revision: string | null
  serviceState: string | null
  strictLimits: boolean
  reclaimed: number
}

export interface ManagedMachine extends MachineVersion {
  name: string
  kind: MachineEndpoint['kind']
  enabled: boolean
  config: MachineConfig
  slots: number
  reserved: { jobs: number; cpu: number; memoryMib: number; diskMib: number }
  reason: string | null
  tasks: string[]
  taskIssues: Record<string, string>
  allowCommands: boolean
  hasLoginPassword: boolean
  hasAdminPassword: boolean
  usesAdminPassword: boolean
  doctor: {
    checkedAt: number
    health: MachineHealth | null
    issue: string | null
    failures: number
    restartAttempts: number
    lastRestart: number
    recovery: string | null
  }
}

export interface MachineJob {
  id: string
  machineId: string
  task: string
  state: 'running' | 'interrupted' | 'succeeded' | 'failed' | 'blocked' | 'timedOut' | 'cancelled' | 'diskLimit'
  started: number
  finished: number | null
  exitCode: number | null
  desktop: boolean
  revision: string | null
  cancelRequested: boolean
  deadline: number
  hasArtifacts?: boolean
}

export interface MachineOverview {
  gatewayOwner: boolean
  gatewayPlatform: string
  sshSupported: boolean
  projects: Array<{ id: string; title: string | null; root: string }>
  nodes: Array<{
    nodeId: string
    name: string | null
    platform: string | null
    connectionId: string | null
    terminalGranted: boolean
    online: boolean
    privateAdmin: boolean
  }>
  sshAccounts: MachineSshAccount[]
  tools: string[]
  machines: ManagedMachine[]
  jobs: MachineJob[]
}

export type MachineProfile = 'basics' | 'rust' | 'desktop'
export type MachineMaintenance =
  | { operation: 'restart'; unit: string }
  | { operation: 'prepare'; profile: MachineProfile }
