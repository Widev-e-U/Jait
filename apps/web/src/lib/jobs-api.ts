/**
 * API client for scheduled jobs
 */

import { getAuthToken } from './auth-token'
import { getApiUrl } from '@/lib/gateway-url'

const API_URL = getApiUrl()

export interface ScheduledJob {
  id: string
  user_id: string | null
  name: string
  description: string | null
  cron_expression: string
  job_type: string
  tool_name?: string
  payload?: Record<string, unknown> | null
  prompt: string | null
  provider: string | null
  model: string | null
  enabled: boolean
  temporal_schedule_id: string | null
  execution_review?: { revision: string; tool: string; project: string; input: unknown }
  created_at: string
  updated_at: string
}

export interface JobRun {
  id: string
  job_id: string
  status: string
  triggered_by?: string
  started_at: string
  completed_at: string | null
  result: string | null
  error: string | null
}

export type JobType = 'agent_task' | 'system_job'

export interface CreateJobRequest {
  name: string
  description?: string
  cron_expression: string
  job_type?: JobType
  prompt?: string
  payload?: Record<string, unknown>
  provider?: string
  model?: string | null
  enabled?: boolean
}

export interface UpdateJobRequest {
  name?: string
  description?: string
  cron_expression?: string
  job_type?: JobType
  prompt?: string
  payload?: Record<string, unknown>
  provider?: string
  model?: string | null
  enabled?: boolean
}

export interface ProviderInfo {
  name: string
  models: string[]
}

export interface PaginatedResult<T> {
  items: T[]
  total: number
  page: number
  size: number
}

export class JobsApi {
  private getToken(): string | null {
    return getAuthToken()
  }

  private getHeaders(withJsonBody = false): HeadersInit {
    const headers: HeadersInit = {}
    if (withJsonBody) {
      headers['Content-Type'] = 'application/json'
    }
    const token = this.getToken()
    if (token) {
      headers['Authorization'] = `Bearer ${token}`
    }
    return headers
  }

  async listJobsPage(page = 1, size = 20, includeDisabled = true, signal?: AbortSignal): Promise<PaginatedResult<ScheduledJob>> {
    const params = new URLSearchParams({
      page: page.toString(),
      size: size.toString(),
      include_disabled: includeDisabled.toString(),
    })

    const response = await fetch(`${API_URL}/api/jobs?${params}`, {
      headers: this.getHeaders(),
      signal,
    })

    if (!response.ok) {
      throw new Error(`Failed to list jobs: ${response.statusText}`)
    }

    const data = await response.json() as unknown

    if (Array.isArray(data)) {
      return {
        items: data as ScheduledJob[],
        total: data.length,
        page: 1,
        size: data.length,
      }
    }

    const record = data && typeof data === 'object' ? data as Record<string, unknown> : {}
    const rawItems = Array.isArray(record.items) ? record.items as ScheduledJob[] : []
    const total = typeof record.total === 'number' ? record.total : rawItems.length
    const currentPage = typeof record.page === 'number' ? record.page : page
    const currentSize = typeof record.size === 'number' ? record.size : size

    return {
      items: rawItems,
      total,
      page: currentPage,
      size: currentSize,
    }
  }

  async listJobs(page = 1, size = 100, includeDisabled = true): Promise<ScheduledJob[]> {
    const result = await this.listJobsPage(page, size, includeDisabled)
    return result.items
  }

  async getJob(jobId: string, signal?: AbortSignal): Promise<ScheduledJob> {
    const response = await fetch(`${API_URL}/api/jobs/${encodeURIComponent(jobId)}`, {
      headers: this.getHeaders(),
      signal,
    })

    if (!response.ok) {
      throw new Error(`Failed to get job: ${response.statusText}`)
    }

    return response.json()
  }

  async createJob(data: CreateJobRequest): Promise<ScheduledJob> {
    const response = await fetch(`${API_URL}/api/jobs`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify(data),
    })

    if (!response.ok) {
      const error = await response.json().catch(() => ({ detail: response.statusText }))
      throw new Error(error.detail || 'Failed to create job')
    }

    return response.json()
  }

  async updateJob(jobId: string, data: UpdateJobRequest): Promise<ScheduledJob> {
    const response = await fetch(`${API_URL}/api/jobs/${encodeURIComponent(jobId)}`, {
      method: 'PATCH',
      headers: this.getHeaders(true),
      body: JSON.stringify(data),
    })

    if (!response.ok) {
      const error = await response.json().catch(() => ({ detail: response.statusText }))
      throw new Error(error.detail || 'Failed to update job')
    }

    return response.json()
  }

  async approveJob(jobId: string, revision: string): Promise<ScheduledJob> {
    const response = await fetch(`${API_URL}/api/jobs/${encodeURIComponent(jobId)}/review`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify({ revision }),
    })
    if (!response.ok) {
      const error = await response.json().catch(() => ({ detail: response.statusText }))
      throw new Error(error.detail || 'Failed to approve job')
    }
    return response.json()
  }

  async deleteJob(jobId: string): Promise<void> {
    const response = await fetch(`${API_URL}/api/jobs/${encodeURIComponent(jobId)}`, {
      method: 'DELETE',
      headers: this.getHeaders(),
    })

    if (!response.ok) {
      throw new Error(`Failed to delete job: ${response.statusText}`)
    }
  }

  async triggerJob(jobId: string): Promise<JobRun> {
    const response = await fetch(`${API_URL}/api/jobs/${encodeURIComponent(jobId)}/trigger`, {
      method: 'POST',
      headers: this.getHeaders(true),
      body: JSON.stringify({}),
    })

    if (!response.ok) {
      const error = await response.json().catch(() => ({ detail: response.statusText }))
      throw new Error(error.detail || `Failed to trigger job: ${response.statusText}`)
    }

    return response.json()
  }

  async getJobRun(jobId: string, runId: string): Promise<JobRun> {
    const response = await fetch(`${API_URL}/api/jobs/${encodeURIComponent(jobId)}/runs/${encodeURIComponent(runId)}`, {
      headers: this.getHeaders(),
    })
    if (!response.ok) throw new Error(response.status === 404 ? 'This job run is unavailable.' : 'Failed to load job run')
    return response.json()
  }

  async getJobRuns(jobId: string, size = 20, page = 1, signal?: AbortSignal): Promise<JobRun[]> {
    const params = new URLSearchParams({
      page: page.toString(),
      size: size.toString(),
    })

    const response = await fetch(`${API_URL}/api/jobs/${encodeURIComponent(jobId)}/runs?${params}`, {
      headers: this.getHeaders(),
      signal,
    })

    if (!response.ok) {
      throw new Error(`Failed to get job runs: ${response.statusText}`)
    }

    const data = await response.json()
    return Array.isArray(data) ? data : data.items ?? []
  }

  async getAvailableProviders(): Promise<Record<string, ProviderInfo>> {
    const response = await fetch(`${API_URL}/api/jobs/providers/available`, {
      headers: this.getHeaders(),
    })

    if (!response.ok) {
      throw new Error(`Failed to get providers: ${response.statusText}`)
    }

    const data = await response.json()
    if (data.providers && !Array.isArray(data.providers)) {
      return data.providers
    }
    return data
  }
}

export const jobsApi = new JobsApi()
