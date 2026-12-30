import { isIPv4 } from "node:net";
import { hostname, platform } from "node:os";
import { join } from "node:path";
import { gatewayAccessToken, promptText } from "./terminal-auth.mjs";
import { readPrivateTerminalState, writePrivateTerminalState } from "./terminal-state.mjs";

import { isBrowserCredential, requestBrowserApproval, savedBrowserApprovalIsActive } from "./node-browser-approval.mjs";

import {
  attachBackgroundNode, chooseNodeMode, nodeStatusMessage, savedNodeMode,
  stopBackgroundNode, useSingleSession,
} from "./node-mode.mjs";

const CONNECTION_FILE = "node-connection.json";

export function gatewayUrl(input) {
  const value = input.trim();
  const invalid = () => new Error("Enter a gateway URL without credentials, a query, or a fragment.");
  if (!value || /[?#\\\x00-\x1f\x7f]/u.test(value)) throw invalid();
  let gateway;
  try {
    gateway = new URL(value.includes("://") ? value : `https://${value}`);
  } catch {
    throw invalid();
  }
  if (!gateway.hostname || gateway.username || gateway.password) throw invalid();
  if (gateway.protocol === "http:") gateway.protocol = "ws:";
  if (gateway.protocol === "https:") gateway.protocol = "wss:";
  const { hostname } = gateway;
  const loopback = hostname === "localhost" || hostname === "[::1]" ||
    (isIPv4(hostname) && hostname.startsWith("127."));
  if (gateway.protocol !== "wss:" && !(gateway.protocol === "ws:" && loopback)) {
    throw new Error("Use an HTTPS or WSS gateway URL. HTTP and WS are allowed only on loopback.");
  }
  const path = gateway.pathname.replace(/\/+$/u, "");
  gateway.pathname = path.endsWith("/ws") ? path : `${path}/ws`;
  return gateway;
}

export function gatewayHttpUrl(gateway) {
  const base = new URL(gateway);
  base.protocol = gateway.protocol === "wss:" ? "https:" : "http:";
  base.pathname = gateway.pathname.replace(/\/ws$/u, "/");
  return base;
}

function parseArgs(args) {
  const options = { pair: false };
  for (let index = 0; index < args.length; index += 1) {
    const arg = args[index];
    if ((arg === "--background" || arg === "--foreground") && !options.mode) {
      options.mode = arg === "--background" ? "background" : "session";
    } else if (arg === "--pair") {
      options.pair = true;
    } else if (arg === "--name" && args[index + 1]?.trim() && !args[index + 1].startsWith("-")) {
      options.name = args[++index].trim();
    } else if (!arg.startsWith("-") && options.gateway === undefined) {
      options.gateway = arg;
    } else {
      throw new Error("Invalid node arguments. Run 'jait node --help' for usage.");
    }
  }
  return options;
}

async function readSavedConnection(path) {
  const saved = await readPrivateTerminalState(path);
  return typeof saved?.gateway === "string" ? saved : undefined;
}

// Ask with the account alone. Only a gateway advertising this challenge
// should receive a device credential on its scoped HTTP surface.
async function supportsPairedChat(base, token, signal) {
  const response = await fetch(new URL("api/terminal-chat/auth/settings", base), {
    method: "HEAD",
    headers: { authorization: `Bearer ${token}` },
    redirect: "error",
    signal: AbortSignal.any([signal, AbortSignal.timeout(5_000)]),
  });
  if (response.status === 401) return response.headers.get("www-authenticate") === "Jait-Paired-Node";
  if (response.ok || response.status === 404 || response.status === 405) return false;
  throw new Error(`The gateway could not check terminal chat support (HTTP ${response.status}).`);
}

export async function nodeSettings(args, prompts) {
  const usage = "Usage: jait settings [node [background|session]]";
  if (args[0] === "--help" || args[0] === "-h") {
    console.log(usage + "\nChoose whether the paired node stays online after terminal chat closes.");
    return;
  }
  if (args.length > 2 || (args.length && args[0] !== "node") ||
      (args.length === 2 && !["background", "session"].includes(args[1]))) throw new Error(usage);
  if (!args[1] && !prompts && !(process.stdin.isTTY && process.stderr.isTTY)) throw new Error(usage);
  const { getStateDirectory, prepareNode } = await import("../dist/node-runner.js");
  const dir = getStateDirectory();
  const saved = await readSavedConnection(join(dir, CONNECTION_FILE));
  if (!saved) throw new Error("Run 'jait' and choose Node to pair this computer first.");
  const gateway = gatewayUrl(saved.gateway).href;
  const runner = prepareNode({ gateway, quiet: true });
  const target = { gateway, nodeId: runner.nodeId, nodeName: saved.nodeName };
  const mode = args[1] ?? await chooseNodeMode(prompts, await savedNodeMode(dir, target));
  if (mode === "background") {
    if (!runner.hasCredential) throw new Error("Pair this node first with 'jait node --pair'.");
    const attachment = await attachBackgroundNode(dir, target);
    attachment.close();
  } else {
    await useSingleSession(dir, target);
  }
  console.log(await nodeStatusMessage(dir));
}

export async function stopSavedNode() {
  const { getStateDirectory } = await import("../dist/node-runner.js");
  return stopBackgroundNode(getStateDirectory());
}

export async function connectNode(args, { chat, prompts, quiet = false } = {}) {
  if (args.includes("--help") || args.includes("-h")) {
    console.log(`Usage: jait node [gateway-url] [--name <name>] [--pair] [--background|--foreground]
       jait node status
       jait node stop

Connect this computer to a Jait gateway. Enter the gateway URL at the prompt
or pass it on the command line. Follow the approval link when prompted.
Run jait node again to reconnect using the saved gateway. Press Ctrl+C to
disconnect a foreground node. Use jait settings to change the saved mode.

Options:
  --background   Keep the node online after this command exits
  --foreground   Disable background startup and stay connected until Ctrl+C
  status         Show the saved mode and background connection status
  stop           Stop the background node and switch to single sessions
  --name <name>  Name shown on the gateway (defaults to this computer's hostname)
  --pair         Request approval again. If the device is already approved,
                 revoke its approval in the gateway before pairing again.

Environment:
  JAIT_PRIMARY_GATEWAY  Set a gateway URL for unattended runs
  JAIT_PRIMARY_TOKEN    Pair with an existing gateway access token
  JAIT_NODE_NAME        Set the node name when --name is omitted
  JAIT_STATE_DIR        Override the local node state directory
`);
    return;
  }

  if (!chat && args.length === 1 && args[0] === "stop") {
    console.log(await stopSavedNode() ? "Background node stopped. Future chats use a single session." : "No background node is enabled.");
    return;
  }
  if (!chat && args.length === 1 && args[0] === "status") {
    const { getStateDirectory } = await import("../dist/node-runner.js");
    console.log(await nodeStatusMessage(getStateDirectory()));
    return;
  }

  const options = parseArgs(args);
  const explicitGateway = options.gateway ?? process.env.JAIT_PRIMARY_GATEWAY?.trim();
  let gateway = explicitGateway ? gatewayUrl(explicitGateway) : undefined;
  const { getStateDirectory, prepareNode } = await import("../dist/node-runner.js");
  const dir = getStateDirectory();
  const statePath = join(dir, CONNECTION_FILE);
  const interactive = process.stdin.isTTY && process.stderr.isTTY;
  const stop = new AbortController();
  const shutdown = () => stop.abort();
  const stopped = new Promise((resolve) => stop.signal.addEventListener("abort", resolve, { once: true }));
  const removeShutdownHandlers = () => {
    process.off("SIGINT", shutdown);
    process.off("SIGTERM", shutdown);
  };
  process.on("SIGINT", shutdown);
  process.on("SIGTERM", shutdown);
  let runner;
  let attachment;
  let foreground;
  try {
    const saved = await readSavedConnection(statePath);
    if (!gateway) {
      if (saved) {
        gateway = gatewayUrl(saved.gateway);
      } else if (interactive) {
        const entered = await promptText(prompts ? "Gateway URL" : "Gateway URL: ", {
          signal: stop.signal,
          ui: prompts,
          subtitle: "Node setup — saved for future launches",
          placeholder: "https://jait.example.com",
          hint: "Enter the HTTPS URL of your Jait gateway.",
          validate: (value) => {
            try {
              gatewayUrl(value);
              return undefined;
            } catch (error) {
              return error instanceof Error ? error.message : "Enter a valid gateway URL.";
            }
          },
        });
        gateway = gatewayUrl(entered);
      } else {
        throw new Error("Pass a gateway URL to 'jait node' or set JAIT_PRIMARY_GATEWAY.");
      }
    }
    const savedName = saved?.gateway === gateway.href && typeof saved.nodeName === "string" ? saved.nodeName : undefined;
    const nodeName = options.name ?? (process.env.JAIT_NODE_NAME?.trim() || savedName);

    let currentNodeState = "connecting";
    const statusListeners = new Set();
    const onStatus = (event) => {
      currentNodeState = event.state;
      for (const listener of statusListeners) listener(event);
    };
    const prepare = () => prepareNode({ gateway: gateway.href, nodeName, quiet, onStatus });
    runner = prepare();
    const target = { gateway: gateway.href, nodeName, nodeId: runner.nodeId };
    const base = gatewayHttpUrl(gateway);
    const hasSavedApproval = saved?.gateway === gateway.href && saved.nodeId === runner.nodeId &&
      isBrowserCredential(saved.credential, "jait-node-") &&
      isBrowserCredential(saved.chatToken, "jait-terminal-chat-");
    let approval;
    if (!options.pair && hasSavedApproval &&
        (!chat || await savedBrowserApprovalIsActive(base, saved.chatToken, stop.signal))) {
      approval = { credential: saved.credential, chatToken: saved.chatToken };
    }
    // A rejected browser approval can leave a stale node credential. Otherwise,
    // a paired node only needs its separate terminal sign-in to open chat.
    if (!approval && interactive && !process.env.JAIT_PRIMARY_TOKEN?.trim() &&
        (options.pair || !runner.hasCredential || hasSavedApproval)) {
      const os = platform();
      approval = await requestBrowserApproval(base, {
        id: runner.nodeId,
        name: nodeName || hostname(),
        platform: os === "win32" ? "windows" : os === "darwin" ? "macos" : "linux",
        capabilities: ["filesystem", "terminal"],
      }, stop.signal);
      if (approval) {
        await writePrivateTerminalState(statePath, {
          gateway: gateway.href, nodeName, nodeId: runner.nodeId, ...approval,
        });
      }
    }
    const chatSignIn = approval
      ? await chat?.useApproval(base, approval.chatToken)
      : await chat?.signIn(base, stop.signal);
    let token = approval?.credential;
    if (!approval && (options.pair || !runner.hasCredential)) {
      token = process.env.JAIT_PRIMARY_TOKEN?.trim();
      if (token && !explicitGateway) {
        throw new Error("Pass a gateway URL explicitly when using JAIT_PRIMARY_TOKEN.");
      }
      if (token && process.env.JAIT_PRIMARY_GATEWAY?.trim() &&
          gatewayUrl(process.env.JAIT_PRIMARY_GATEWAY).href !== gateway.href) {
        throw new Error("The gateway URL differs from JAIT_PRIMARY_GATEWAY. Clear JAIT_PRIMARY_TOKEN before pairing another gateway.");
      }
      if (!token && !interactive) {
        throw new Error("Pair this node in an interactive terminal or set JAIT_PRIMARY_TOKEN with an explicit gateway URL.");
      }
      if (!token) {
        token = chatSignIn?.token ?? await gatewayAccessToken(base, { signal: stop.signal, ui: prompts });
      }
    }
    if (stop.signal.aborted) return;
    const projectPath = await chat?.trustProject(chatSignIn, runner.nodeId);
    if (chat && !projectPath) return;
    const prior = await savedNodeMode(dir, target);
    const promptMode = !options.mode && (chat || interactive) && (!prior || chat?.setup);
    let mode = options.mode ?? (promptMode
      ? await chooseNodeMode(prompts, prior, stop.signal, !chat)
      : prior ?? "session");
    if (stop.signal.aborted) return;

    // A one-time account token is used only by the foreground pairing. The
    // service starts with the resulting gateway-specific device credential.
    const needsPairing = options.pair || !runner.hasCredential ||
      (approval && runner.terminalChatCredential() !== approval.credential);
    if (mode === "session" || needsPairing) {
      foreground = await useSingleSession(dir, target, {
        connect: true, remember: Boolean(chat || options.mode || prior || promptMode),
      });
      await Promise.race([runner.start(token), stopped]);
      if (stop.signal.aborted) return;
    }
    if (!approval) await writePrivateTerminalState(statePath, { gateway: gateway.href, nodeName });
    const attach = async () => {
      runner.stop();
      foreground?.close();
      foreground = undefined;
      attachment = await attachBackgroundNode(dir, target, {
        root: projectPath, signal: stop.signal, onStatus, replace: Boolean(options.name && nodeName !== savedName),
      });
    };
    if (mode === "background") await attach();
    if (stop.signal.aborted) return;
    if (!chat) {
      if (mode === "background") {
        console.log(await nodeStatusMessage(dir));
        return;
      }
      console.log("Jait node connected. Press Ctrl+C to stop.");
      await stopped;
      return;
    }

    let auth = chatSignIn;
    if (!approval && chatSignIn?.token && await supportsPairedChat(base, chatSignIn.token, stop.signal)) {
      const nodeCredential = runner.terminalChatCredential();
      if (!nodeCredential) throw new Error("Missing the paired device credential for terminal chat.");
      auth = { ...chatSignIn, scopedNodeChat: true, nodeCredential };
    }
    const resumeSession = async () => {
      attachment?.close();
      attachment = undefined;
      foreground = await useSingleSession(dir, target, { connect: true });
      mode = "session";
      runner = prepare();
      await runner.start();
      if (auth.scopedNodeChat) runner.setTerminalChatProjectRoot(projectPath);
    };
    const nodeStatus = {
      get state() { return currentNodeState; },
      get mode() { return mode; },
      subscribe(listener) {
        statusListeners.add(listener);
        return () => statusListeners.delete(listener);
      },
      refreshTrust: () => attachment?.refresh(),
      logout: () => useSingleSession(dir, target),
      async setMode(next) {
        if (next === mode && (mode === "session" || currentNodeState === "connected")) return;
        if (next === "session") {
          await resumeSession();
          return;
        }
        try {
          attachment?.close();
          await attach();
          mode = "background";
        } catch (error) {
          // A failed login-service installation should not break a live chat.
          if (mode === "session") await resumeSession();
          throw error;
        }
      },
    };
    if (mode === "session" && auth.scopedNodeChat) runner.setTerminalChatProjectRoot(projectPath);
    removeShutdownHandlers();
    if (!quiet) console.error(mode === "background" ? await nodeStatusMessage(dir) : "Jait node connected for this session.");
    await chat.open(base, auth, runner.nodeId, projectPath, nodeStatus);
  } catch (error) {
    if (!stop.signal.aborted) throw error;
  } finally {
    attachment?.close();
    runner?.stop();
    foreground?.close();
    removeShutdownHandlers();
  }
}
