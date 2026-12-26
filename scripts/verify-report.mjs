#!/usr/bin/env node
// Standalone. Uses only Node built-ins. Never execute embedded report content.
import { createHash } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { pathToFileURL } from 'node:url'

export function verifyReport(bundle) {
  const { format, kind, manifest, entries } = bundle
  if (format !== 'jait-evidence-v1' || !['assessment', 'run'].includes(kind) ||
    !Array.isArray(entries) || !entries.length || manifest?.count !== entries.length ||
    !Array.isArray(manifest.sha256) || manifest.sha256.length !== entries.length) throw Error('Invalid manifest')
  const [report, ...evidence] = entries.map((entry, index) => {
    if (typeof entry !== 'string' || createHash('sha256').update(entry).digest('hex') !== manifest.sha256[index]) throw Error(`Entry ${index} failed verification`)
    const value = JSON.parse(entry)
    if (!value || typeof value !== 'object' || Array.isArray(value)) throw Error(`Invalid entry ${index}`)
    return value
  })
  const ids = evidence.map(item => item.id)
  if (ids.some(id => typeof id !== 'string' || !id) || new Set(ids).size !== ids.length) throw Error('Invalid evidence identifiers')
  if (kind === 'assessment') {
    if (report.format !== 'jait-security-report-v1' || !Array.isArray(report.findings) || JSON.stringify(report.run?.evidence) !== JSON.stringify(evidence) ||
      report.findings.some(f => !Array.isArray(f.evidenceIds) || f.evidenceIds.some(id => !ids.includes(id)))) throw Error('Assessment evidence mismatch')
  } else if (report.format !== 'jait-run-v1' || JSON.stringify(report.evidenceIds) !== JSON.stringify(ids) || !report.next ||
      evidence.some(item => !item.tool || !['Succeeded', 'Outstanding', 'Failed', 'Unverified'].includes(item.outcome))) throw Error('Run evidence mismatch')
  return evidence.length
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    const count = verifyReport(JSON.parse(readFileSync(process.argv[2], 'utf8')))
    console.log(`Consistent with manifest (${count} evidence entries). Authorship and claims remain unverified.`)
  } catch (error) {
    console.error('Verification failed.', error.message)
    process.exitCode = 1
  }
}
