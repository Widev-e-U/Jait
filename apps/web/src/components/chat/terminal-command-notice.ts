export const TERMINAL_RECEIPT_PREFIX = 'Background terminal result · '

// Persisted receipts end with `· terminal <id>, execution <id>.` — the loop
// parser reads those IDs back (loopTerminalContext in the gateway), so they
// stay in storage but are hidden here. The `#<terminal id>` reference is
// dropped for the same reason: the tool card above already identifies the
// terminal, and its UUID is unreadable at notice size.
const TERMINAL_RECEIPT_REFERENCE = / · terminal [^,]+, execution [^.]+\.?$/
const TERMINAL_ID_REFERENCE = /^(Terminal command )#\S+ /

export function formatTerminalCommandNotice(content: string): string {
  const withoutReference = content.replace(TERMINAL_RECEIPT_REFERENCE, '')
  if (withoutReference.startsWith(TERMINAL_RECEIPT_PREFIX)) {
    const result = withoutReference
      .slice(TERMINAL_RECEIPT_PREFIX.length)
      .replace(/^Background terminal /, '')
      .replace(/^#\S+ /, '')
    return `Terminal command ${result}`
  }
  return withoutReference
    .replace(/^Background terminal /, 'Terminal command ')
    .replace(TERMINAL_ID_REFERENCE, '$1')
}
