import { useEffect, useState } from 'react'
import { Button } from '@/components/ui/button'
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { subscribeGatewayEvents } from '@/lib/gateway-events'
import { ActionCard, fetchConsentRequest, postConsentDecision, type ConsentRequestInfo } from './action-card'

type Review =
  | { status: 'pending'; request: ConsentRequestInfo }
  | { status: 'loading' | 'unavailable' | 'failed' | 'approved' | 'rejected' }

const unavailableStatuses = [401, 403, 404, 410]

export function ConsentReview({ requestId, onClose }: { requestId: string; onClose: () => void }) {
  const [review, setReview] = useState<Review>({ status: 'loading' })
  const [attempt, setAttempt] = useState(0)

  useEffect(() => {
    const controller = new AbortController()
    let expiry: number | undefined
    const markUnavailable = () => {
      controller.abort()
      window.clearTimeout(expiry)
      setReview(current => current.status === 'approved' || current.status === 'rejected'
        ? current : { status: 'unavailable' })
    }
    const unsubscribe = subscribeGatewayEvents(['consent.resolved'], ({ payload }) => {
      if ((payload as { requestId?: string } | undefined)?.requestId === requestId) markUnavailable()
    })

    async function load() {
      if (!/^[\w-]{1,128}$/.test(requestId)) return markUnavailable()
      try {
        const response = await fetchConsentRequest(requestId, controller.signal)
        if (controller.signal.aborted) return
        if (unavailableStatuses.includes(response.status)) return markUnavailable()
        if (!response.ok) throw new Error('Consent request failed')
        const request = await response.json() as ConsentRequestInfo
        if (controller.signal.aborted) return
        const remaining = Date.parse(request.expiresAt) - Date.now()
        if (request.id !== requestId || request.status !== 'pending' || !(remaining > 0)) return markUnavailable()
        setReview({ status: 'pending', request: { ...request, canApproveForever: false } })
        expiry = window.setTimeout(markUnavailable, remaining)
      } catch {
        if (!controller.signal.aborted) setReview({ status: 'failed' })
      }
    }

    void load()
    return () => {
      controller.abort()
      window.clearTimeout(expiry)
      unsubscribe()
    }
  }, [requestId, attempt])

  const decide = async (choice: 'approve' | 'reject') => {
    try {
      const response = await postConsentDecision(requestId, choice)
      if (response.ok) setReview({ status: choice === 'approve' ? 'approved' : 'rejected' })
      else if (unavailableStatuses.includes(response.status)) setReview({ status: 'unavailable' })
      return response.ok
    } catch {
      return false
    }
  }

  return (
    <Dialog open onOpenChange={open => { if (!open) onClose() }}>
      <DialogContent className="max-h-[calc(100dvh-2rem)] w-[calc(100%-2rem)] min-w-0 overflow-y-auto p-4 sm:p-5" aria-describedby={undefined}>
        <DialogHeader>
          <DialogTitle>Review approval</DialogTitle>
        </DialogHeader>
        {review.status === 'pending' ? (
          <ActionCard request={review.request} onApprove={() => decide('approve')} onReject={() => decide('reject')} />
        ) : (
          <div className="space-y-3" role="status">
            {review.status === 'loading' && <DialogDescription>Loading approval request…</DialogDescription>}
            {review.status === 'unavailable' && <DialogDescription>This approval request is no longer available.</DialogDescription>}
            {review.status === 'approved' && <DialogDescription>Approved once.</DialogDescription>}
            {review.status === 'rejected' && <DialogDescription>Request rejected.</DialogDescription>}
            {review.status === 'failed' && (
              <>
                <DialogDescription>Couldn’t load the approval request.</DialogDescription>
                <Button variant="outline" size="sm" onClick={() => {
                  setReview({ status: 'loading' })
                  setAttempt(next => next + 1)
                }}>Try again</Button>
              </>
            )}
          </div>
        )}
      </DialogContent>
    </Dialog>
  )
}
