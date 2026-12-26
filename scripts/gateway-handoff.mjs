import { sealRustHistory } from './gateway-handoff-seal.mjs';
import { promisify } from 'node:util';
import { spawn, execFile } from 'node:child_process';
import { once } from 'node:events';
import { join } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import { DatabaseSync, backup } from 'node:sqlite';
import { randomUUID } from 'node:crypto';

// Own both foreground processes. A stop timeout leaves the old process in
// charge. Never restore an older backup over work written after a switch.
export class GatewayHandoff {
  #child;
  #busy = false;
  #kind;
  constructor({ state, database, rust, nodeEntry, port, env }) {
    this.state = state;
    this.database = database;
    this.rust = rust;
    this.nodeEntry = nodeEntry;
    this.port = port;
    this.env = { ...env, JAIT_STATE_DIR: state, JAIT_DB_PATH: database, JAIT_RUST_DB: database,
      JAIT_RUST_APPLICATION: '1', HOST: '127.0.0.1', JAIT_RUST_HOST: '127.0.0.1',
      PORT: String(port), JAIT_RUST_PORT: String(port) };
  }
  get active() { return this.#kind; }
  async #stop() {
    const child = this.#child;
    if (!child) return;
    const rust = this.#kind === "rust";
    const exited = once(child, 'exit', { signal: AbortSignal.timeout(30000) });
    child.kill('SIGTERM');
    await exited;
    if (rust) sealRustHistory(this.database);
  }
  async #start(kind) {
    const child = spawn(...(kind === 'rust' ? [this.rust, []] : [process.execPath, [this.nodeEntry]]),
      { cwd: this.state, env: this.env, stdio: 'ignore' });
    this.#child = child;
    const clear = () => {
      if (this.#child === child) { this.#child = undefined; this.#kind = undefined; }
    };
    child.once('exit', clear);
    child.once('error', () => { if (!child.pid) clear(); });
    await once(child, 'spawn');
    const deadline = Date.now() + 45000;
    while (this.#child === child && Date.now() < deadline) {
      await sleep(200);
      const response = await fetch(`http://127.0.0.1:${this.port}/health`, {
        signal: AbortSignal.timeout(1200), redirect: 'error',
      }).catch(() => null);
      await response?.body?.cancel();
      if (response?.ok && this.#child === child) { this.#kind = kind; return; }
    }
    throw new Error(`${kind} failed startup`);
  }
  async #prepare() {
    const db = new DatabaseSync(this.database, { readOnly: true });
    const copy = join(this.state, `before-rust-${randomUUID()}.sqlite`);
    try { await backup(db, copy); } finally { db.close(); }
    const saved = new DatabaseSync(copy, { readOnly: true });
    try {
      if (saved.prepare('PRAGMA quick_check').get().quick_check !== 'ok') throw new Error('Backup failed validation');
    } finally { saved.close(); }
    const { stdout } = await promisify(execFile)(this.rust, ['--import-node-history'], {
      env: this.env, cwd: this.state, encoding: 'utf8', timeout: 600000,
    });
    const report = JSON.parse(stdout);
    if (!report.applied || report.conflicts || report.unowned) throw new Error('Incomplete Rust import');
  }
  async switchTo(target) {
    if (!['rust', 'ts', 'off'].includes(target)) throw new Error('Unknown gateway');
    if (this.#busy) throw new Error('Switch in progress');
    if (target === this.#kind) return;
    this.#busy = true;
    try {
      await this.#stop();
      if (target === 'off') return;
      try {
        if (target === 'rust') await this.#prepare();
        await this.#start(target);
      } catch (error) {
        await this.#stop();
        if (target === 'rust') await this.#start('ts');
        throw error;
      }
    } finally { this.#busy = false; }
  }
}
