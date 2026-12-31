export interface TerminalOutputPayload {
  type?: string
  terminalId?: string
  data?: string
  streamId?: string
  seq?: number
  outputOffset?: number
  replay?: boolean
  resynced?: boolean
}

export function shouldAcceptTerminalOutput(
  lastSeqByStream: Map<string, number>,
  terminalId: string,
  payload: TerminalOutputPayload | undefined,
  outputEndOffset?: number | null,
): payload is TerminalOutputPayload & { data?: string } {
  if (!payload || payload.type !== 'terminal.output' || payload.terminalId !== terminalId) {
    return false
  }

  if (!payload.streamId || typeof payload.seq !== 'number') {
    return true
  }

  if (
    typeof outputEndOffset === 'number'
    && typeof payload.outputOffset === 'number'
    && payload.outputOffset > outputEndOffset
  ) {
    return false
  }

  const lastSeq = lastSeqByStream.get(payload.streamId) ?? -1
  if (payload.resynced) {
    if (payload.seq < lastSeq) {
      return false
    }
    lastSeqByStream.set(payload.streamId, payload.seq)
    return true
  }
  if (payload.seq <= lastSeq) {
    return false
  }

  lastSeqByStream.set(payload.streamId, payload.seq)
  return true
}
