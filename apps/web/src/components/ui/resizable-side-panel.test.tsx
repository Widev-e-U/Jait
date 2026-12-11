import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'

import { ResizableSidePanel } from './resizable-side-panel'

describe('ResizableSidePanel', () => {
  it('renders a labelled panel with the shared drag handle', () => {
    const markup = renderToStaticMarkup(
      <ResizableSidePanel label="Repositories" defaultWidth={256} minWidth={200} maxWidth={420}>
        <p>repos</p>
      </ResizableSidePanel>,
    )

    expect(markup).toContain('data-desktop-side-panel="true"')
    expect(markup).toContain('aria-label="Repositories"')
    expect(markup).toContain('--panel-w:256px')
    expect(markup).toContain('width:256px')
    expect(markup).toContain('role="separator"')
    expect(markup).toContain('aria-label="Resize repositories panel"')
    expect(markup).toContain('aria-valuemin="200"')
    expect(markup).toContain('aria-valuemax="420"')
    expect(markup).toContain('aria-valuenow="256"')
    expect(markup).toContain('tabindex="0"')
    expect(markup).toContain('>repos</p>')
  })

  it('clamps the default width to the configured bounds', () => {
    const markup = renderToStaticMarkup(
      <ResizableSidePanel label="Folders" defaultWidth={900} minWidth={176} maxWidth={360} />,
    )

    expect(markup).toContain('width:360px')
  })

  it('leaves width to the caller classes when a responsive width is given', () => {
    const markup = renderToStaticMarkup(
      <ResizableSidePanel
        label="Conversations"
        defaultWidth={320}
        minWidth={240}
        maxWidth={520}
        widthClassName="w-full md:w-[var(--panel-w)]"
      />,
    )

    expect(markup).toContain('--panel-w:320px')
    expect(markup).not.toContain('width:320px')
    expect(markup).toContain('md:w-[var(--panel-w)]')
  })

  it('puts the handle on the left edge for right-hand panels', () => {
    const markup = renderToStaticMarkup(
      <ResizableSidePanel label="Details" defaultWidth={300} side="end" />,
    )

    expect(markup).toContain('border-l')
    expect(markup).toContain('left-0')
  })
})
