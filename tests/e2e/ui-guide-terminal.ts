// Bun subprocess for the isolated MCP smoke test.
import { startGuide } from '../../packages/cli/src/lib/ui-guide'
import { SettingsSelectorComponent } from '../../packages/cli/src/lib/settings-selector'
import type { ChatTuiHandle } from '../../packages/cli/src/lib/chat-tui'
import { stripVTControlCharacters } from 'node:util'

let key: () => void
let selector: SettingsSelectorComponent | undefined
const ui = {
  status: console.log,
  isSelectorOpen: () => !!selector,
  tui: { addInputListener(listener: () => void) { key = listener; return () => {} } },
} as unknown as ChatTuiHandle

startGuide(ui, () => {
  selector = new SettingsSelectorComponent({
    current: () => ({ sessionId: 'fixture', mode: 'agent', runtimeMode: 'supervised', modelLabel: 'Sample model' }),
    folder: { path: '/sample', isRemembered: () => false },
    clean: text => text, requestRender: () => {}, availableRows: () => 20,
    apply: async () => { throw Error('Unexpected write') },
    open: () => { throw Error('Unexpected picker') },
    done: () => { selector = undefined },
  })
  return selector
})
process.stdin.once('data', () => {
  console.log(stripVTControlCharacters(selector!.render(72).join('\n')))
  key()
  process.stdin.pause()
})
