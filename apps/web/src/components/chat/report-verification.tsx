import { useRef, useState } from 'react'
import { Button } from '@/components/ui/button'
import { verifyReport } from '../../../../../scripts/verify-report.mjs'

export function ReportVerification() {
  const input = useRef<HTMLInputElement>(null)
  const [message, setMessage] = useState('')
  const [busy, setBusy] = useState(false)
  async function check(file: File) {
    if (file.size > 50 * 1024 * 1024) return setMessage('Use the standalone verifier for reports over 50 MiB.')
    setBusy(true)
    try {
      const count = await verifyReport(JSON.parse(await file.text()))
      setMessage(`Consistent with manifest (${count} evidence entries). Authorship and claims remain unverified.`)
    } catch {
      setMessage('Verification failed. Check the report format, evidence and manifest.')
    } finally { setBusy(false) }
  }
  return <div className="flex flex-wrap items-center gap-2">
    <input ref={input} hidden type="file" accept=".json,application/json" aria-label="Choose report to verify" onChange={event => {
      const file = event.target.files?.[0]
      event.target.value = ''
      if (file) void check(file)
    }} />
    <Button size="sm" variant="outline" disabled={busy} onClick={() => input.current?.click()}>{busy ? 'Checking…' : 'Verify report'}</Button>
    <span role="status" className="flex-1 basis-44 text-xs text-muted-foreground">{message || 'Files stay on this device.'}</span>
  </div>
}
