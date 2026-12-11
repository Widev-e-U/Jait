import type { MeetingAttachment, MeetingAttachmentInput, MeetingChatRequest, MeetingChatResponse, MeetingJob, MeetingNote, MeetingNoteEntry, MeetingSettings, MeetingSetup, MeetingSpeechSegment, MeetingTranscriptReview, MeetingVoiceProfile } from '@jait/shared';

export function createMeetingRecordingApi(fetchRequest: (path: string, init?: RequestInit) => Promise<Response>) {
  async function call(path: string, method = 'GET', body?: unknown, timeoutMs = 30_000): Promise<Response> {
    const response = await fetchRequest('/api/meeting-recordings' + path, {
      method, headers: body === undefined ? undefined : { 'Content-Type': 'application/json' },
      body: body === undefined ? undefined : JSON.stringify(body), signal: AbortSignal.timeout(timeoutMs),
    });
    if (!response.ok) {
      const error = await response.json().catch(() => null) as { message?: string; error?: string } | null;
      throw new Error(error?.message ?? error?.error ?? `Meeting recording request failed (${response.status}).`);
    }
    return response;
  }
  async function request<T>(path: string, method?: string, body?: unknown, timeoutMs?: number): Promise<T> {
    return (await call(path, method, body, timeoutMs)).json() as Promise<T>;
  }
  const jobPath = (id: string) => `/jobs/${encodeURIComponent(id)}`;
  const profilePath = (id: string) => `/speaker-profiles/${encodeURIComponent(id)}`;
  return {
    voiceProfiles: () => request<MeetingVoiceProfile[]>('/speaker-profiles'),
    setMeetingVoiceCollection: (enabled: boolean) => request<MeetingSetup>('/speaker-profiles/collection', 'PUT', { enabled }),
    voiceSample: async (id: string) => (await call(`${profilePath(id)}/sample`)).blob(),
    nameVoice: (id: string, name: string) => request<{ ok: true }>(profilePath(id), 'PATCH', { name }),
    deleteVoice: (id: string) => request<{ ok: true }>(profilePath(id), 'DELETE'),
    settings: () => request<MeetingSetup>('/settings'),
    saveSettings: (settings: MeetingSettings & { obsidianToken?: string }) => request<MeetingSetup>('/settings', 'PUT', settings),
    saveVoiceProfile: (dictationVoiceLabel: string) => request<MeetingSetup>('/settings', 'PATCH', { dictationVoiceLabel }),
    summaryModels: () => request<string[]>('/summary-models'),
    test: () => request<{ service: string; ok: boolean }[]>('/test', 'POST'),
    notes: () => request<MeetingNoteEntry[]>('/notes'),
    note: (id: string) => request<MeetingNote>(`/notes/${encodeURIComponent(id)}`),
    updateNote: (id: string, markdown: string, revision: number) => request<{ revision: number }>(`/notes/${encodeURIComponent(id)}`, 'PUT', { markdown, revision }),
    latest: () => request<MeetingJob | null>('/jobs'),
    create: (input: { id: string; startedAt: string; totalBytes: number; mimeType: string }) => request<MeetingJob>('/jobs', 'POST', input),
    append: (id: string, offset: number, audio: string) => request<MeetingJob>(`${jobPath(id)}/audio`, 'PUT', { offset, audio }),
    preview: (audio: string, mimeType: string, identifySpeaker = false) => request<MeetingSpeechSegment[]>('/preview', 'POST', { audio, mimeType, ...(identifySpeaker && { identifySpeaker }) }),
    submit: (id: string, review?: MeetingTranscriptReview) => request<MeetingJob>(`${jobPath(id)}/submit`, 'POST', review),
    save: (id: string, transcript: string) => request<MeetingJob>(`${jobPath(id)}/save`, 'POST', { transcript }),
    // The local meeting model can think for a while over a long transcript.
    ask: (input: MeetingChatRequest) => request<MeetingChatResponse>('/ask', 'POST', input, 240_000),
    addAttachments: (id: string, attachments: MeetingAttachmentInput[]) =>
      request<MeetingAttachment[]>(`${jobPath(id)}/attachments`, 'POST', { attachments }, 120_000),
    removeAttachment: (id: string, attachmentId: string) =>
      request<{ ok: true }>(`${jobPath(id)}/attachments/${encodeURIComponent(attachmentId)}`, 'DELETE'),
    retry: (id: string) => request<MeetingJob>(`${jobPath(id)}/retry`, 'POST'),
    discard: (id: string) => request<{ ok: true }>(jobPath(id), 'DELETE'),
  };
}
