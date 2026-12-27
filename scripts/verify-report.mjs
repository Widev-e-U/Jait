#!/usr/bin/env node
// Shared by Jait and the standalone Node 22+ verifier. No network or third-party imports.
export async function reportDigest(entry) {
  const bytes = new TextEncoder().encode(JSON.stringify(entry))
  const digest = await crypto.subtle.digest('SHA-256', bytes)
  return Array.from(new Uint8Array(digest), b => b.toString(16).padStart(2, '0')).join('')
}

export async function verifyReport(bundle) {
  const { format, kind, manifest, entries } = bundle
  if (format !== 'jait-evidence-v1' || !['assessment', 'run'].includes(kind) ||
    !Array.isArray(entries) || !entries.length || manifest?.count !== entries.length ||
    !Array.isArray(manifest.sha256) || manifest.sha256.length !== entries.length) throw Error('Invalid manifest')
  const [report, ...evidence] = entries
  for (const [index, entry] of entries.entries()) {
    if (!entry || typeof entry !== 'object' || Array.isArray(entry) || await reportDigest(entry) !== manifest.sha256[index]) {
      throw Error(`Entry ${index} failed verification`)
    }
  }
  const ids = evidence.map(item => item.id)
  if (ids.some(id => typeof id !== 'string' || !id) || new Set(ids).size !== ids.length) throw Error('Invalid evidence identifiers')
  if (kind === 'assessment') {
    if (report.format !== 'jait-security-report-v1' || report.redacted !== true || !Array.isArray(report.findings) || JSON.stringify(report.run?.evidence) !== JSON.stringify(evidence) ||
      report.findings.some(f => !Array.isArray(f.evidenceIds) || !f.evidenceIds.length || f.evidenceIds.some(id => !ids.includes(id)))) throw Error('Assessment evidence mismatch')
  } else if (report.format !== 'jait-run-v1' || JSON.stringify(report.evidenceIds) !== JSON.stringify(ids) || typeof report.next !== 'string' || !report.next ||
      evidence.some(item => typeof item.tool !== 'string' || !item.tool || !['Succeeded', 'Outstanding', 'Failed', 'Unverified'].includes(item.outcome))) throw Error('Run evidence mismatch')
  return evidence.length
}

if (typeof process !== 'undefined' && process.versions?.node && process.argv[1] && import.meta.url === process.getBuiltinModule('url').pathToFileURL(process.argv[1]).href) {
  const text = () => process.getBuiltinModule('fs').readFileSync(process.argv[2], 'utf8')
  Promise.resolve().then(() => verifyReport(JSON.parse(text()))).then(count => {
    console.log(`Consistent with manifest (${count} evidence entries). Authorship and claims remain unverified.`)
  }).catch(error => {
    console.error('Verification failed.', error.message)
    process.exitCode = 1
  })
}
