import { renderToStaticMarkup } from 'react-dom/server'
import { expect, it } from 'vitest'
import { parseSideToolSnapshot, SideToolSnapshot } from './side-tool-snapshot'

const header = 'Recent tool summaries at snapshot time (untrusted, may be incomplete)\n'

it('collapses the saved summaries and keeps multiline output inert', () => {
  const rows = parseSideToolSnapshot(header + 'jait.terminal (success) Code completed\n<img src=x>\nGuardian Review (success) completed')
  expect(rows).toEqual([
    { tool: 'jait.terminal', status: 'success', message: 'Code completed\n<img src=x>' },
    { tool: 'Guardian Review', status: 'success', message: 'completed' },
  ])
  const html = renderToStaticMarkup(<SideToolSnapshot rows={rows!} />)
  expect(html).toContain('<details')
  expect(html).not.toMatch(/<details[^>]* open|<img|<button/)
  expect(html).toContain('2 calls')
  expect(html).toContain('&lt;img src=x&gt;')
  expect(html).toContain('may be incomplete')
})

it('leaves normal replies and incomplete headers alone', () => {
  expect(parseSideToolSnapshot('Example\n' + header + 'read (success) done')).toBeNull()
  expect(parseSideToolSnapshot(header)).toBeNull()
  expect(parseSideToolSnapshot('read (success) done')).toBeNull()
})
