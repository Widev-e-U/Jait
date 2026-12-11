import { randomUUID } from "node:crypto";
import type { ProviderLoginTerminalUpdate } from "@jait/shared";
import { spawnPty } from "../surfaces/terminal.js";

const LOGIN_TIMEOUT_MS = 10 * 60_000;
const OUTPUT_LIMIT = 64 * 1024;

/** A private PTY for provider authentication. Its contents never enter the terminal surface registry. */
export class ProviderLoginTerminal {
  readonly id = randomUUID();
  private readonly pty: ReturnType<typeof spawnPty>;
  private readonly timeout: ReturnType<typeof setTimeout>;
  private output = "";
  private cursor = 0;
  private status: ProviderLoginTerminalUpdate["status"] = "running";
  private message?: string;

  constructor(command: string, args: string[], cwd: string, env: NodeJS.ProcessEnv, onComplete: () => void) {
    this.pty = spawnPty(command, args, { name: "xterm-256color", cols: 80, rows: 20, cwd, env });
    this.timeout = setTimeout(() => {
      this.stop("OpenCode login timed out. Start a new login to try again.");
      this.output = "";
    }, LOGIN_TIMEOUT_MS);
    this.timeout.unref();
    this.pty.onData((data) => {
      if (this.status !== "running") return;
      this.cursor += data.length;
      this.output = (this.output + data).slice(-OUTPUT_LIMIT);
    });
    this.pty.onExit(({ exitCode, signal }) => {
      if (this.status !== "running") return;
      if (exitCode === 0 && !signal) {
        this.status = "completed";
        onComplete();
      } else {
        this.status = "error";
        this.message = `OpenCode login ended ${signal ? `with signal ${signal}` : `with exit code ${exitCode}`}.`;
      }
    });
  }

  read(cursor: number): ProviderLoginTerminalUpdate {
    return {
      output: this.output.slice(Math.max(0, cursor - (this.cursor - this.output.length))),
      cursor: this.cursor,
      status: this.status,
      message: this.message,
    };
  }

  write(data: string): void {
    if (this.status === "running") this.pty.write(data);
  }

  resize(cols: number, rows: number): void {
    if (this.status === "running") this.pty.resize(cols, rows);
  }

  close(): void {
    clearTimeout(this.timeout);
    this.stop("OpenCode login was closed.");
    this.output = "";
  }

  private stop(message: string): void {
    if (this.status !== "running") return;
    this.status = "error";
    this.message = message;
    try {
      this.pty.kill();
    } catch {
      // The process may already have exited before the native exit event arrived.
    }
  }
}
