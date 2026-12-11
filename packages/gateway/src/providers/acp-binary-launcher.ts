import { getStateDirectory } from "../state-directory.js";
import { createHash } from "node:crypto";
import { execFile, spawn } from "node:child_process";
import { createReadStream, createWriteStream, rmSync } from "node:fs";
import { chmod, mkdir, mkdtemp, open, readFile, realpath, rename, rm, stat, writeFile } from "node:fs/promises";
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { pipeline } from "node:stream/promises";
import { promisify } from "node:util";

const execFileAsync = promisify(execFile);

interface BinarySpec {
  id: string;
  version: string;
  target: string;
  archive: string;
  cmd: string;
  args: string[];
  env: Record<string, string>;
  sha256?: string;
}

interface InstallCleanupState {
  abortController: AbortController;
  lockDir?: string;
  temporaryRoot?: string;
}

function cleanupInstallStateSync(state: InstallCleanupState): void {
  state.abortController.abort();
  if (state.temporaryRoot) {
    try { rmSync(state.temporaryRoot, { recursive: true, force: true }); } catch {}
    state.temporaryRoot = undefined;
  }
  if (state.lockDir) {
    try { rmSync(state.lockDir, { recursive: true, force: true }); } catch {}
    state.lockDir = undefined;
  }
}

async function main(): Promise<void> {
  const spec = parseSpec(process.argv[2]);
  const forwardedArgs = process.argv.slice(3);
  const installState: InstallCleanupState = { abortController: new AbortController() };
  // Install signal handlers before ensureInstalled so an interrupted download
  // or extraction cleans up its lock and temporary directory instead of
  // stranding them on disk.
  let child: ReturnType<typeof spawn> | undefined;
  let installing = true;
  let pendingSignal: NodeJS.Signals | undefined;
  const signals = ["SIGINT", "SIGTERM"] as const;
  const handlers: Array<() => void> = [];
  const removeSignalHandlers = () => signals.forEach((name, index) => {
    const handler = handlers[index];
    if (handler) process.off(name, handler);
  });
  for (const signal of signals) {
    const handler = () => {
      if (child) {
        child.kill(signal);
        return;
      }
      if (installing) {
        cleanupInstallStateSync(installState);
        removeSignalHandlers();
        process.kill(process.pid, signal);
        return;
      }
      pendingSignal = signal;
    };
    handlers.push(handler);
    process.on(signal, handler);
  }
  const command = await ensureInstalled(spec, installState);
  installing = false;
  child = spawn(command, [...spec.args, ...forwardedArgs], {
    stdio: "inherit",
    env: { ...process.env, ...spec.env },
    windowsHide: true,
  });
  if (pendingSignal) child.kill(pendingSignal);
  child.once("error", (error) => {
    removeSignalHandlers();
    console.error(error instanceof Error ? error.message : String(error));
    process.exitCode = 1;
  });
  child.once("exit", (code, signal) => {
    removeSignalHandlers();
    if (signal) process.kill(process.pid, signal);
    else process.exitCode = code ?? 1;
  });
}

async function ensureInstalled(spec: BinarySpec, installState: InstallCleanupState): Promise<string> {
  const root = process.env.JAIT_ACP_BINARY_ROOT?.trim() || join(getStateDirectory(), "acp-agents");
  const installDir = join(root, spec.id, spec.version, spec.target);
  const command = resolveArchiveCommand(installDir, spec.cmd);
  const marker = join(installDir, ".jait-acp-install.json");
  if (await isCurrentInstall(marker, command, spec)) return command;

  await mkdir(dirname(installDir), { recursive: true, mode: 0o700 });
  const lockDir = `${installDir}.lock`;
  const ownsLock = await acquireLock(lockDir, installState.abortController.signal);
  if (!ownsLock) {
    if (await isCurrentInstall(marker, command, spec)) return command;
    throw new Error(`Timed out installing ACP agent ${spec.id}`);
  }
  installState.lockDir = lockDir;

  try {
    if (await isCurrentInstall(marker, command, spec)) return command;
    const temporaryRoot = await mkdtemp(join(dirname(installDir), ".install-"));
    installState.temporaryRoot = temporaryRoot;
    try {
      const archivePath = join(temporaryRoot, archiveFileName(spec.archive));
      const extractDir = join(temporaryRoot, "files");
      await mkdir(extractDir, { recursive: true, mode: 0o700 });
      const response = await fetch(spec.archive, {
        signal: AbortSignal.any([AbortSignal.timeout(120_000), installState.abortController.signal]),
      });
      if (!response.ok) throw new Error(`Download failed with HTTP ${response.status}`);
      if (!response.body) throw new Error("ACP agent download returned no body");
      await pipeline(response.body, createWriteStream(archivePath, { mode: 0o600 }));
      if (spec.sha256) {
        const digest = createHash("sha256");
        for await (const chunk of createReadStream(archivePath)) digest.update(chunk);
        if (digest.digest("hex") !== spec.sha256) throw new Error(`Checksum mismatch for ACP agent ${spec.id}`);
      }
      const extractedCommand = resolveArchiveCommand(extractDir, spec.cmd);
      if (await isStandaloneExecutable(archivePath, spec.target)) {
        if (!spec.sha256) throw new Error(`Missing checksum for standalone ACP agent ${spec.id}`);
        await mkdir(dirname(extractedCommand), { recursive: true, mode: 0o700 });
        await rename(archivePath, extractedCommand);
      } else {
        await validateArchiveEntries(archivePath);
        await extractArchive(archivePath, extractDir);
      }
      const realCommand = await realpath(extractedCommand);
      assertInside(extractDir, realCommand);
      if (process.platform !== "win32") await chmod(realCommand, 0o755);
      await rm(installDir, { recursive: true, force: true });
      await rename(extractDir, installDir);
      await writeFile(marker, JSON.stringify({
        archive: spec.archive,
        sha256: spec.sha256 ?? null,
        cmd: spec.cmd,
      }), { encoding: "utf8", mode: 0o600 });
    } finally {
      await rm(temporaryRoot, { recursive: true, force: true });
      installState.temporaryRoot = undefined;
    }
  } finally {
    await rm(lockDir, { recursive: true, force: true });
    installState.lockDir = undefined;
  }

  return command;
}

async function acquireLock(lockDir: string, signal?: AbortSignal): Promise<boolean> {
  const startedAt = Date.now();
  while (Date.now() - startedAt < 60_000) {
    if (signal?.aborted) return false;
    try {
      await mkdir(lockDir);
      return true;
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== "EEXIST") throw error;
      const lockStat = await stat(lockDir).catch(() => null);
      if (lockStat && Date.now() - lockStat.mtimeMs > 5 * 60_000) {
        await rm(lockDir, { recursive: true, force: true });
        continue;
      }
      await new Promise((resolveWait) => setTimeout(resolveWait, 150));
    }
  }
  return false;
}

async function isCurrentInstall(marker: string, command: string, spec: BinarySpec): Promise<boolean> {
  try {
    const stored = JSON.parse(await readFile(marker, "utf8")) as Record<string, unknown>;
    await stat(command);
    return stored.archive === spec.archive && stored.sha256 === (spec.sha256 ?? null) && stored.cmd === spec.cmd;
  } catch {
    return false;
  }
}

// Some registry entries (including Muse Code) point at the executable itself.
async function isStandaloneExecutable(path: string, target: string): Promise<boolean> {
  const file = await open(path, "r");
  try {
    const { bytesRead, buffer } = await file.read(Buffer.alloc(64));
    const header = buffer.subarray(0, bytesRead);
    if (header.length >= 64 && target.startsWith("windows-") && header.readUInt16BE(0) === 0x4d5a) {
      const pe = Buffer.alloc(4);
      const { bytesRead: signatureBytes } = await file.read(pe, 0, pe.length, header.readUInt32LE(60));
      return signatureBytes === pe.length && pe.readUInt32BE(0) === 0x50450000;
    }
    return isUnixExecutable(header, target);
  } finally {
    await file.close();
  }
}

function isUnixExecutable(payload: Buffer, target: string): boolean {
  if (payload.length < 4) return false;
  const magic = payload.readUInt32BE(0);
  if (target.startsWith("linux-")) return magic === 0x7f454c46; // ELF
  if (target.startsWith("darwin-")) {
    return [0xfeedface, 0xcefaedfe, 0xfeedfacf, 0xcffaedfe, 0xcafebabe, 0xbebafeca,
      0xcafebabf, 0xbfbafeca].includes(magic); // Mach-O, including universal binaries
  }
  return false;
}

async function validateArchiveEntries(archivePath: string): Promise<void> {
  const zip = archivePath.toLowerCase().endsWith(".zip");
  const { stdout } = zip && process.platform !== "win32"
    ? await execFileAsync("unzip", ["-Z1", archivePath], { maxBuffer: 8 * 1024 * 1024 })
    : await execFileAsync("tar", ["-tf", archivePath], { maxBuffer: 8 * 1024 * 1024 });
  for (const entry of stdout.split(/\r?\n/)) {
    if (!entry) continue;
    const normalized = entry.replaceAll("\\", "/");
    if (normalized.startsWith("/") || /^[A-Za-z]:\//.test(normalized)
      || normalized.split("/").includes("..")) {
      throw new Error(`Unsafe path in ACP agent archive: ${entry}`);
    }
  }
}

async function extractArchive(archivePath: string, destination: string): Promise<void> {
  if (archivePath.toLowerCase().endsWith(".zip") && process.platform !== "win32") {
    await execFileAsync("unzip", ["-q", archivePath, "-d", destination]);
    return;
  }
  await execFileAsync("tar", ["-xf", archivePath, "-C", destination]);
}

function resolveArchiveCommand(root: string, command: string): string {
  const normalized = command.replaceAll("\\", "/").replace(/^\.\//, "");
  if (!normalized || isAbsolute(normalized) || normalized.split("/").includes("..")) {
    throw new Error("ACP registry supplied an unsafe binary command path");
  }
  const resolved = resolve(root, ...normalized.split("/"));
  assertInside(root, resolved);
  return resolved;
}

function assertInside(root: string, candidate: string): void {
  const pathFromRoot = relative(resolve(root), resolve(candidate));
  if (pathFromRoot === ".." || pathFromRoot.startsWith(`..${sep}`) || isAbsolute(pathFromRoot)) {
    throw new Error("ACP agent archive escaped its install directory");
  }
}

function archiveFileName(url: string): string {
  try {
    const name = basename(new URL(url).pathname);
    if (name) return name;
  } catch {}
  return "agent-archive";
}

function parseSpec(encoded: string | undefined): BinarySpec {
  if (!encoded) throw new Error("Missing ACP binary launch specification");
  const value = JSON.parse(Buffer.from(encoded, "base64url").toString("utf8")) as Record<string, unknown>;
  const id = typeof value.id === "string" ? value.id : "";
  const version = typeof value.version === "string" ? value.version : "";
  const target = typeof value.target === "string" ? value.target : "";
  const archive = typeof value.archive === "string" ? value.archive : "";
  const cmd = typeof value.cmd === "string" ? value.cmd : "";
  if (!/^[a-z][a-z0-9-]*$/.test(id) || !version || !target || !cmd) {
    throw new Error("Invalid ACP binary launch specification");
  }
  const archiveUrl = new URL(archive);
  if (archiveUrl.protocol !== "https:") throw new Error("ACP binary downloads must use HTTPS");
  const sha256 = typeof value.sha256 === "string" && /^[a-f0-9]{64}$/i.test(value.sha256)
    ? value.sha256.toLowerCase()
    : undefined;
  return {
    id,
    version,
    target,
    archive: archiveUrl.toString(),
    cmd,
    args: Array.isArray(value.args) ? value.args.filter((item): item is string => typeof item === "string") : [],
    env: value.env && typeof value.env === "object" && !Array.isArray(value.env)
      ? Object.fromEntries(Object.entries(value.env).filter((entry): entry is [string, string] => typeof entry[1] === "string"))
      : {},
    ...(sha256 ? { sha256 } : {}),
  };
}

void main().catch((error) => {
  console.error(error instanceof Error ? error.message : String(error));
  process.exitCode = 1;
});
