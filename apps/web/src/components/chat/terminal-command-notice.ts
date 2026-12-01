export const TERMINAL_RECEIPT_PREFIX = 'Background terminal result · '

export function formatTerminalCommandNotice(content: string): string {
  if (content.startsWith(TERMINAL_RECEIPT_PREFIX)) {
    const result = content.slice(TERMINAL_RECEIPT_PREFIX.length).replace(/^Background terminal /, '')
    return `Terminal command result · ${result}`
  }
  return content.replace(/^Background terminal /, 'Terminal command ')
}
