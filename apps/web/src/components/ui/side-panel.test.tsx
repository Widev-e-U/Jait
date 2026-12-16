import { describe, expect, it } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'

import { SidePanel, SidePanelRow, sidePanelRowClassName } from './side-panel'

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

  it('uses the panel toolbar and workspace heading styles', () => {
    const markup = renderToStaticMarkup(
      <SidePanel label="Repositories" title="Repositories" />,
    )

    expect(markup).toContain('ui-panel-toolbar')
    expect(markup).toContain('ui-workspace-heading')
  })

  it('renders a muted preview line under the label when description is given', () => {
    const markup = renderToStaticMarkup(
      <SidePanel label="Conversations">
        <SidePanelRow label="Ada" description="See you at five" />
      </SidePanel>,
    )

    expect(markup).toContain('>See you at five</span>')
    expect(markup).toContain('text-2xs text-muted-foreground')
  })

  it('shares the chat-row chrome through sidePanelRowClassName', () => {
    expect(sidePanelRowClassName(true)).toContain('bg-primary/15')
    expect(sidePanelRowClassName(true)).toContain('rounded-md px-1.5 py-1.5')
    expect(sidePanelRowClassName(false)).toContain('hover:bg-muted/40')
    expect(sidePanelRowClassName(false, 'gap-1')).toContain('gap-1')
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
