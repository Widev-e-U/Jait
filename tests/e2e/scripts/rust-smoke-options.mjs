// Never forward the operator's environment or credentials to a smoke gateway.
export function smokeOptions(args, env) {
  const manual = args.includes('--manual')
  const operator = args.includes('--operator-acp')
  if (operator && !manual) throw new Error('--operator-acp requires --manual')
  if (manual && (args.length !== (operator ? 2 : 1))) {
    throw new Error('--manual cannot be combined with Playwright arguments')
  }
  if (!operator) return { manual, adapter: {} }
  const { JAIT_ACP_COMMAND: command, JAIT_ACP_ARGS: raw, JAIT_ACP_TYPE: type } = env
  if (!command?.trim()) throw new Error('--operator-acp requires JAIT_ACP_COMMAND')
  let argv
  try { argv = JSON.parse(raw ?? '[]') } catch { /* Do not echo adapter arguments. */ }
  if (!Array.isArray(argv) || argv.some(arg => typeof arg !== 'string' || arg.includes('\0'))) {
    throw new Error('JAIT_ACP_ARGS must be a JSON array of strings without NUL characters')
  }
  return { manual, adapter: {
    ...(env.JAIT_ACP_TERMINAL === '1' ? { JAIT_ACP_TERMINAL: '1' } : {}),
    JAIT_ACP_COMMAND: command,
    JAIT_ACP_ARGS: JSON.stringify(argv),
    ...(type ? { JAIT_ACP_TYPE: type } : {}),
  } }
}
