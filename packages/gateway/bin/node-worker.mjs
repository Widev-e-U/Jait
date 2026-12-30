// Entry point for the private user service, independent of stdin and chat.
import { homedir } from "node:os";
import { isAbsolute, join, resolve } from "node:path";
import { watchFile, unwatchFile } from "node:fs";
import { setTimeout as delay } from "node:timers/promises";
import { listen, modePath, readLines, readMode, workerChannel } from "./node-channel.mjs";
import { gatewayUrl, gatewayHttpUrl } from "./node-connect.mjs";
import { trustedNodeFolders } from "./terminal-setup.mjs";
import { isBrowserCredential } from "./node-browser-approval.mjs";

async function serve(dir) {
  if (!dir || !isAbsolute(dir)) throw new Error("Missing node state directory.");
  process.env.JAIT_STATE_DIR = dir;
  const config = await readMode(dir);
  if (config?.mode !== "background") return;
  const gateway = gatewayUrl(config.gateway);
  if (gateway.href !== config.gateway) throw new Error("Invalid saved gateway.");
  const { prepareNode } = await import("../dist/node-runner.js");
  const terminalPath = join(homedir(), ".jait", "terminal.json");
  const base = gatewayHttpUrl(gateway);
  const clients = new Map();
  const stop = new AbortController();
  let runner;
  let state = "connecting";
  let revision = 0;
  let remembered = [];
  const send = (socket) => {
    if (socket.writable) socket.write(JSON.stringify({ state }) + "\n");
  };
  const publish = (next) => {
    if (stop.signal.aborted) return;
    state = next;
    for (const socket of clients.keys()) send(socket);
  };
  const applyRoots = () => {
    const active = [...clients.values()].filter(Boolean);
    runner?.setTerminalChatProjectRoots([...remembered, ...active]);
  };
  const refresh = async () => {
    const current = ++revision;
    const roots = await trustedNodeFolders(terminalPath, base, config.nodeId).catch(() => []);
    if (revision !== current || stop.signal.aborted) return;
    // A removable drive may be offline at login. PathGuard rechecks the real
    // path on each operation, including after a folder is moved or replaced.
    remembered = roots.filter((root) => isAbsolute(root) && resolve(root) === root);
    applyRoots();
  };
  const shutdown = () => {
    if (stop.signal.aborted) return;
    stop.abort();
    unwatchFile(modePath(dir));
    unwatchFile(terminalPath);
    server.close();
    runner?.stop();
    for (const socket of clients.keys()) socket.destroy();
    clients.clear();
  };
  const handle = (socket) => {
    socket.on("error", () => socket.destroy());
    socket.setTimeout(3000, () => socket.destroy());
    socket.once("close", () => {
      if (clients.delete(socket) && !stop.signal.aborted) applyRoots();
    });
    let accepted = false;
    readLines(socket, (request) => {
      if (accepted) {
        if (request.action === "refresh" && clients.has(socket)) void refresh();
        else socket.destroy();
        return;
      }
      if (request.key !== config.key || stop.signal.aborted) return socket.destroy();
      accepted = true;
      if (request.action === "stop") {
        shutdown();
        socket.end('{"state":"stopped"}\n');
      } else if (request.action === "status") {
        send(socket);
        socket.end();
      } else if (request.action === "attach") {
        const { root } = request;
        if (root !== undefined && (typeof root !== "string" || !isAbsolute(root))) return socket.destroy();
        socket.setTimeout(0);
        // A temporary grant lives on this socket. A killed terminal cannot
        // leave its folder enabled, even if its own cleanup never executes.
        clients.set(socket, root);
        applyRoots();
        send(socket);
      } else {
        socket.destroy();
      }
    });
  };
  const server = await listen(dir, workerChannel(config.key), handle);
  process.once("SIGTERM", shutdown);
  process.once("SIGINT", shutdown);
  watchFile(modePath(dir), { interval: 1000 }, async () => {
    const current = await readMode(dir).catch(() => undefined);
    if (current?.mode !== "background" || current.key !== config.key ||
        current.gateway !== config.gateway || current.nodeId !== config.nodeId) shutdown();
  });
  watchFile(terminalPath, { interval: 1000 }, () => void refresh());
  await refresh();
  let backoff = 1000;
  while (!stop.signal.aborted) {
    runner = prepareNode({
      gateway: gateway.href, nodeName: config.nodeName, quiet: true,
      onStatus: ({ state }) => publish(state),
    });
    if (runner.nodeId !== config.nodeId || !isBrowserCredential(runner.terminalChatCredential(), "jait-node-")) {
      shutdown();
      return;
    }
    applyRoots();
    try {
      // The paired runner owns reconnects after registration. At login the
      // network may still be down, so also retry the initial registration.
      await runner.start();
      return;
    } catch {
      runner.stop();
      publish("disconnected");
      await delay(backoff, undefined, { signal: stop.signal }).catch(() => {});
      backoff = Math.min(30_000, backoff * 2);
    }
  }
}

serve(process.argv[2]).catch((error) => {
  if (error.code !== "EADDRINUSE") {
    console.error("Could not start the Jait background node. Check 'jait node status' or pair the device again.");
    process.exitCode = 1;
  }
});
