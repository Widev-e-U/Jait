import { randomBytes } from 'node:crypto'
import { join } from 'node:path'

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

// Leave Vite in charge of the frontend so the browser specs can use its local fixtures.
export function rustFixture(root, state, port, frontendUrl) {
  const executable = process.platform === 'win32' ? 'jait-gateway.exe' : 'jait-gateway'
  return {
    binary: join(root, '.jait/artifacts/gateway-rust-target/debug', executable),
    env: {
      PATH: process.env.PATH,
      HOME: join(state, 'home'),
      NODE_ENV: 'test',
      CORS_ORIGIN: frontendUrl,
      JWT_SECRET: randomBytes(32).toString('hex'),
      JAIT_RUST_APPLICATION: '1',
      JAIT_RUST_HOST: '127.0.0.1',
      JAIT_RUST_PORT: port,
      JAIT_RUST_DB: join(state, 'gateway.sqlite'),
      JAIT_RUST_PROJECT_ROOT: join(state, 'project'),
      JAIT_STATE_DIR: state,
      JAIT_DISK_JANITOR_ENABLED: '0',
      JAIT_WINDOWS_SANDBOX_STORAGE: join(state, 'sandbox'),
      JAIT_WEB_DIR: join(root, 'apps/web/public'),
    },
  }
}
