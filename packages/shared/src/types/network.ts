// @jait/shared — Network scanning, SSH, and device deployment types

export interface NetworkHost {
  ip: string
  mac: string | null
  hostname: string | null
  vendor: string | null
  /** True when this host is inferred to be the local network router/default gateway */
  isRouter?: boolean
  /** Response at the time of the observation. Saved addresses have no live status. */
  alive: boolean | null
  /** Open ports discovered (e.g. 22, 80, 443) */
  openPorts: number[]
  /** Port 22 was observed open. This cannot establish that an SSH login succeeded. */
  sshReachable: boolean
  /** Gateway agent status on this host */
  agentStatus: 'not-installed' | 'installed' | 'running' | 'unreachable' | 'unknown'
  /** Detected OS version string (e.g. "Windows 11 Pro 23H2", "Ubuntu 22.04") */
  osVersion: string | null
  /** AI providers available on this host (if running jait-gateway) */
  providers?: string[]
  /** Timestamp of last scan */
  lastSeen: string
}

export interface NetworkScanResult {
  subnet: string
  hosts: NetworkHost[]
  /** Inferred default-gateway IP for the scanned network, if detected */
  routerIp?: string | null
  scannedAt: string
  /** Duration in milliseconds when the source reports it. */
  durationMs: number | null
}

export interface SshTestResult {
  ip: string
  reachable: boolean
  authMethods: string[]
  /** If authenticated, the remote platform info */
  platform?: string
  error?: string
}

export interface DeployStatus {
  ip: string
  stage: 'connecting' | 'uploading' | 'installing' | 'configuring' | 'starting' | 'done' | 'error'
  progress: number
  message: string
  error?: string
}

export interface GatewayNode {
  id: string
  ip: string
  hostname: string | null
  platform: string
  version: string
  status: 'online' | 'offline' | 'degraded'
  lastSeen: string
  capabilities: string[]
}
