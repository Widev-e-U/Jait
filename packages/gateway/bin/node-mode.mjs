import { randomBytes } from "node:crypto";
import { setTimeout as delay } from "node:timers/promises";
import { choose } from "./terminal-auth.mjs";
import { writePrivateTerminalState } from "./terminal-state.mjs";
import { contact, modePath, probe, readMode, reserveForeground, withModeLock } from "./node-channel.mjs";
import { removeService, startupManager, startService } from "./node-startup.mjs";

function matches(config, target) {
  return config?.gateway === target.gateway && config.nodeId === target.nodeId;
}

export async function savedNodeMode(dir, target) {
  const saved = await readMode(dir);
  return matches(saved, target) ? saved.mode : undefined;
}

export async function chooseNodeMode(ui, current, signal, headless = false) {
  const options = [
    headless
      ? { label: "This run only", description: "Disconnect this node when you press Ctrl+C." }
      : { label: "Single chat session", description: "Disconnect when you leave terminal chat." },
    { label: "Run in the background", description: "Stay online for web chat and start at sign-in when available." },
  ];
  const note = "Jait saves this choice. Only remembered folders stay available after chat closes. Change this with jait settings.";
  if (!ui) console.error(note);
  const index = await choose("How long should this node stay connected?",
    ui ? options : options.map(({ label, description }) => `${label} — ${description}`),
    signal, { ui, subtitle: "Node settings", note, initialIndex: current === "background" ? 1 : 0 });
  return index === 1 ? "background" : "session";
}

async function disable(dir, previous, target) {
  // Withdraw authorization before stopping the worker, including when a
  // service manager is unavailable or a startup races this change.
  await writePrivateTerminalState(modePath(dir), { ...target, mode: "session" });
  if (previous?.mode !== "background") return;
  await probe(dir, previous, "stop").catch(() => undefined);
  try {
    await removeService(dir, previous.manager);
  } catch {
    throw new Error("Background access was disabled, but the login entry could not be removed. Check your user startup settings.");
  }
}

export function useSingleSession(dir, target, { connect = false, remember = true } = {}) {
  return withModeLock(dir, async () => {
    const saved = await readMode(dir);
    if (!remember && saved?.mode === "background") {
      throw new Error("A background node is configured for another gateway. Stop it with 'jait node stop' before pairing.");
    }
    const lease = connect ? await reserveForeground(dir) : undefined;
    try {
      if (remember && (!matches(saved, target) || saved.mode !== "session")) await disable(dir, saved, target);
      return lease;
    } catch (error) {
      lease?.close();
      throw error;
    }
  });
}

export async function stopBackgroundNode(dir) {
  return withModeLock(dir, async () => {
    const saved = await readMode(dir);
    if (saved?.mode !== "background") return false;
    await disable(dir, saved, { gateway: saved.gateway, nodeId: saved.nodeId, nodeName: saved.nodeName });
    return true;
  });
}

export async function nodeStatusMessage(dir) {
  const saved = await readMode(dir);
  if (!saved) return "No node mode saved. Run 'jait' and choose Node.";
  if (saved.mode === "session") return "Single chat session. No background node is enabled.";
  const result = await probe(dir, saved);
  const startup = saved.manager === "detached"
    ? "No login service is available. Run 'jait' again after logout or a restart."
    : "Starts automatically at sign-in.";
  return `Background node ${result?.state ?? "not running"}. ${startup} Run 'jait node stop' to disable it.`;
}

export function attachBackgroundNode(dir, target, options = {}) {
  return withModeLock(dir, async () => {
    const previous = await readMode(dir);
    const reuse = matches(previous, target) && previous.mode === "background" && !options.replace;
    if (reuse && await probe(dir, previous)) return contact(dir, previous, "attach", options);
    // All foreground launches take this same reservation under the settings
    // lock. Do not silently displace another terminal's single-session node.
    (await reserveForeground(dir)).close();
    if (!reuse && previous?.mode === "background") await disable(dir, previous, target);
    const config = reuse ? previous : {
      ...target, mode: "background", manager: await startupManager(), key: randomBytes(32).toString("hex"),
    };
    options.signal?.throwIfAborted();
    if (!reuse) await writePrivateTerminalState(modePath(dir), config);
    try {
      await startService(dir, config.manager);
      const deadline = Date.now() + 10_000;
      do {
        options.signal?.throwIfAborted();
        try {
          return await contact(dir, config, "attach", options);
        } catch (error) {
          if (!["ENOENT", "ECONNREFUSED"].includes(error.code)) throw error;
          await delay(100, undefined, { signal: options.signal });
        }
      } while (Date.now() < deadline);
    } catch (error) {
      if (!reuse) await disable(dir, config, target);
      if (options.signal?.aborted) throw error;
      throw new Error("The background node could not connect. Check 'jait node status', or use 'jait settings node session' to run a single session.");
    }
    if (!reuse) await disable(dir, config, target);
    throw new Error("The node service did not start. Check your user startup settings.");
  });
}
