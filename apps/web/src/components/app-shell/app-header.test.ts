import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { describe, expect, it } from 'vitest'

describe('AppHeader manager model control', () => {
  it('does not show the provider/model selector in the header', () => {
    const source = readFileSync(
      fileURLToPath(new URL('./app-header.tsx', import.meta.url)),
      'utf8',
    )

    expect(source).not.toContain('<ProviderModelSelector')
    expect(source).not.toContain('ProviderModelSelector')
  })

  it('uses custom drag regions only on frameless non-Linux Tauri windows', () => {
    const headerSource = readFileSync(
      fileURLToPath(new URL('./app-header.tsx', import.meta.url)),
      'utf8',
    )

    expect(headerSource).toContain("desktopPlatform !== 'linux'")
    expect(headerSource).toContain('data-tauri-drag-region={hasCustomTitleBar || undefined}')
  })

  it('only handles desktop dragging in the frameless app shell', () => {
    const appSource = readFileSync(
      fileURLToPath(new URL('../../App.tsx', import.meta.url)),
      'utf8',
    )

    expect(appSource).toContain("desktopRuntime === 'tauri' && desktopPlatform !== null")
    expect(appSource).toContain("hasCustomCaption = showDesktopHeader && desktopPlatform !== 'linux'")
    expect(appSource).toContain('data-desktop-titlebar')
    expect(appSource).toContain('onMouseDown={hasCustomCaption ? handleDesktopDrag : undefined}')
    expect(appSource).toContain('window.jaitDesktop?.windowStartDrag()')
  })

  it('shows an avatar skeleton while authentication is loading', () => {
    const source = readFileSync(
      fileURLToPath(new URL('./app-header.tsx', import.meta.url)),
      'utf8',
    )

    expect(source).toContain('isAuthLoading ? (')
    expect(source).toContain('aria-label="Loading account"')
    expect(source).toContain('animate-pulse rounded-full bg-muted')
  })
})
