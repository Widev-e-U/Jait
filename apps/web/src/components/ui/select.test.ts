import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { expect, it } from 'vitest'

it('uses shadcn fields or editable comboboxes throughout Jait', () => {
  const root = fileURLToPath(new URL('../../../../../', import.meta.url))
  const nativeMenu = /<(?:select|datalist)(?=[\s/>])|createElement\s*\(\s*['"`](?:select|datalist)['"`]/
  const sources = ['apps/web/src', 'apps/mobile/src', 'apps/desktop/src-tauri/assets', 'packages/ui-shared/src']
  // Also cover the app entry points without walking build output, vendor code or node_modules.
  const violations = [...sources, 'apps/web', 'apps/mobile']
    .flatMap(directory => readdirSync(join(root, directory), { recursive: sources.includes(directory), encoding: 'utf8' })
      .filter(path => /\.(?:[cm]?[tj]sx?|html)$/.test(path) && !/\.(?:test|spec)\.[cm]?[tj]sx?$/.test(path))
      .map(path => join(directory, path)))
    .filter(path => {
      const code = readFileSync(join(root, path), 'utf8')
      return nativeMenu.test(path.endsWith('.html') ? code.toLowerCase() : code)
    })
  expect(violations).toEqual([])
})
