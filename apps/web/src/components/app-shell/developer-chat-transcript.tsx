import { useMemo, type ComponentProps } from 'react'
import { Conversation } from '@/components/chat/conversation'
import { OpenUIActionContext, type OpenUIActionContextValue } from '@/components/chat/openui-block'
import { GatewayToolApprovalContext, matchGatewayToolApprovals, type ToolCallInfo } from '@/components/chat/tool-call-card'
import type { ConsentRequestInfo } from '@/components/consent'

export { Message } from '@/components/chat/message'
export { MessageQueue } from '@/components/chat/message-queue'

type ConversationProps = ComponentProps<typeof Conversation>
type TranscriptMessage = Omit<NonNullable<ConversationProps['messageEstimateInputs']>[number], 'toolCalls'> & {
  toolCalls?: ToolCallInfo[]
}

type TranscriptProps = Omit<ConversationProps, 'messageEstimateInputs'> & {
  approvalRequests: readonly ConsentRequestInfo[]
  onReviewRequest: (id: string) => void
  openUIActions: OpenUIActionContextValue
  readOnly?: boolean
  messageEstimateInputs: TranscriptMessage[]
}

export function DeveloperChatTranscript({ approvalRequests, onReviewRequest, openUIActions, readOnly, ...conversation }: TranscriptProps) {
  const { sessionId, messageEstimateInputs } = conversation
  const gatewayApproval = useMemo(() => {
    if (readOnly || !sessionId) return null
    const pending = approvalRequests.filter((request) => request.sessionId === sessionId)
    if (!pending.length) return null
    return {
      requestsByCallId: matchGatewayToolApprovals(messageEstimateInputs.flatMap((message) => message.toolCalls ?? []), pending),
      review: onReviewRequest,
    }
  }, [approvalRequests, messageEstimateInputs, onReviewRequest, readOnly, sessionId])

  return (
    <GatewayToolApprovalContext.Provider value={gatewayApproval}>
      <OpenUIActionContext.Provider value={openUIActions}>
        <Conversation {...conversation} />
      </OpenUIActionContext.Provider>
    </GatewayToolApprovalContext.Provider>
  )
}
