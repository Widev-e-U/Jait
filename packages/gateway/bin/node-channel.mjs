// Local control only. No listener on a TCP port and no pairing tokens in messages.
import { createHash } from "node:crypto";
import { createConnection, createServer } from "node:net";
import { join } from "node:path";
import { mkdir, rm } from "node:fs/promises";
import { setTimeout as delay } from "node:timers/promises";
import { readPrivateTerminalState } from "./terminal-state.mjs";
import { serviceName } from "./node-startup.mjs";

export const modePath = (dir) => join(dir, "node-mode.json");

export async function readMode(dir) {
  const saved = await readPrivateTerminalState(modePath(dir));
  if (typeof saved?.gateway !== "string" || typeof saved.nodeId !== "string" ||
      (saved.nodeName !== undefined && typeof saved.nodeName !== "string")) return;
  if (saved.mode === "session") return saved;
  if (saved.mode === "background" && typeof saved.key === "string" && /^[a-f0-9]{64}$/u.test(saved.key) &&
      ["systemd", "windows", "launchd", "desktop", "detached"].includes(saved.manager)) return saved;
}

function address(dir, channel) {
  const name = serviceName(dir) + "-" + channel;
  if (process.platform === "win32") return `\\\\.\\pipe\\${name}`;
  if (process.platform === "linux") return `\0${name}`;
  const path = join(dir, `${channel}.sock`);
  if (Buffer.byteLength(path) >= 104) throw new Error("The node state directory is too long for a local control socket.");
  return path;
}

// The socket lives only as long as its owner. No PID from a file is ever signalled.
export async function listen(dir, channel, accept) {
  const path = address(dir, channel);
  if (process.platform !== "linux" && process.platform !== "win32") await mkdir(dir, { recursive: true, mode: 0o700 });
  const server = createServer(accept);
  const bind = () => new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(path, () => {
      server.off("error", reject);
      resolve(server);
    });
  });
  try {
    return await bind();
  } catch (error) {
    if (error.code !== "EADDRINUSE" || process.platform === "linux" || process.platform === "win32") throw error;
    // A hard crash can leave a filesystem socket behind on macOS.
    const stale = await new Promise((resolve) => {
      const probe = createConnection(path);
      probe.once("connect", () => { probe.destroy(); resolve(false); });
      probe.once("error", (e) => resolve(e.code === "ECONNREFUSED"));
    });
    if (!stale) throw error;
    await rm(path, { force: true });
    return bind();
  }
}

export async function reserveForeground(dir) {
  try {
    return await listen(dir, "node-session", (socket) => socket.destroy());
  } catch (error) {
    if (error.code !== "EADDRINUSE") throw error;
    throw new Error("A foreground node is already running. Use /settings in that chat or close it first.");
  }
}

export async function withModeLock(dir, change, channel = "node-settings") {
  const deadline = Date.now() + 30_000;
  let lock;
  while (!lock) {
    try {
      lock = await listen(dir, channel, (socket) => socket.destroy());
    } catch (error) {
      if (error.code !== "EADDRINUSE" || Date.now() >= deadline) throw error;
      await delay(100);
    }
  }
  try {
    return await change();
  } finally {
    lock.close();
  }
}

// Only the key's digest is part of the address. Check the private key on each
// attachment before accepting a root. Client and worker ignore all other data.
export function workerChannel(key) {
  return "node-" + createHash("sha256").update(key).digest("hex").slice(0, 20);
}

export function readLines(socket, receive) {
  let buffer = "";
  socket.setEncoding("utf8");
  socket.on("data", (chunk) => {
    buffer += chunk;
    if (buffer.length > 32_768) return socket.destroy();
    for (let index; (index = buffer.indexOf("\n")) >= 0;) {
      const line = buffer.slice(0, index);
      buffer = buffer.slice(index + 1);
      try {
        receive(JSON.parse(line));
      } catch {
        socket.destroy();
        return;
      }
    }
  });
}

export function contact(dir, config, action, { root, onStatus, signal } = {}) {
  return new Promise((resolve, reject) => {
    signal?.throwIfAborted();
    const socket = createConnection(address(dir, workerChannel(config.key)));
    let ready = false;
    let closing = false;
    const abort = () => socket.destroy(signal.reason);
    signal?.addEventListener("abort", abort, { once: true });
    // Reconnect events must not extend the initial wait indefinitely.
    const timer = setTimeout(() => socket.destroy(new Error("The background node did not respond.")),
      action === "attach" ? 20_000 : 3_000);
    socket.once("connect", () => {
      socket.write(JSON.stringify({ key: config.key, action, root }) + "\n");
    });
    socket.on("error", (error) => {
      if (!ready) reject(error);
    });
    socket.once("close", () => {
      clearTimeout(timer);
      signal?.removeEventListener("abort", abort);
      if (!ready) reject(new Error("The background node closed before it was ready."));
      else if (!closing && action === "attach") onStatus?.({ state: "disconnected", message: "Background node stopped." });
    });
    readLines(socket, ({ state }) => {
      if (!["connected", "connecting", "disconnected", "error", "stopped"].includes(state)) return socket.destroy();
      if (closing) return;
      onStatus?.({ state, message: `Background node ${state}.` });
      if (ready || (action === "attach" && state !== "connected")) return;
      ready = true;
      clearTimeout(timer);
      if (action !== "attach") socket.end();
      resolve({
        state,
        refresh: () => socket.write('{"action":"refresh"}\n'),
        close: () => { closing = true; socket.destroy(); },
      });
    });
  });
}

export async function probe(dir, config, action = "status") {
  if (config?.mode !== "background") return;
  try {
    return await contact(dir, config, action);
  } catch (error) {
    if (!["ENOENT", "ECONNREFUSED"].includes(error.code)) throw error;
  }
}
