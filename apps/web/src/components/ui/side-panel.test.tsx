import { describe, expect, it } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'

import { SidePanel, SidePanelRow } from './side-panel'

describe('SidePanel', () => {
  it('renders the labelled panel, header title, actions, and rows', () => {
    const markup = renderToStaticMarkup(
      <SidePanel label="Repositories" title="Repositories" actions={<button type="button">Add</button>}>
        <SidePanelRow label="Barkeeper PC" meta={<span>main</span>} />
      </SidePanel>,
    )

    expect(markup).toContain('aria-label="Repositories"')
    expect(markup).toContain('>Repositories</span>')
    expect(markup).toContain('>Add</button>')
    expect(markup).toContain('title="Barkeeper PC"')
    expect(markup).toContain('>main</span>')
  })

  it('reveals row actions on hover for unselected rows', () => {
    const markup = renderToStaticMarkup(
      <SidePanel label="Repositories">
        <SidePanelRow label="Barkeeper" actions={<button type="button" aria-label="Actions for Barkeeper">…</button>} />
      </SidePanel>,
    )

    expect(markup).toContain('group-hover:opacity-100')
  })
})
