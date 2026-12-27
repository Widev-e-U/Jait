import { isIPv4 } from "node:net";
import { hostname, platform } from "node:os";
import { join } from "node:path";
import { gatewayAccessToken, promptText } from "./terminal-auth.mjs";
import { readPrivateTerminalState, writePrivateTerminalState } from "./terminal-state.mjs";

import { isBrowserCredential, requestBrowserApproval, savedBrowserApprovalIsActive } from "./node-browser-approval.mjs";

const CONNECTION_FILE = "node-connection.json";

function gatewayUrl(input) {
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

function gatewayHttpUrl(gateway) {
  const base = new URL(gateway);
  base.protocol = gateway.protocol === "wss:" ? "https:" : "http:";
  base.pathname = gateway.pathname.replace(/\/ws$/u, "/");
  return base;
}

function parseArgs(args) {
  const options = { pair: false };
  for (let index = 0; index < args.length; index += 1) {
    const arg = args[index];
    if (arg === "--pair") {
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

export async function connectNode(args, { chat, prompts, quiet = false } = {}) {
  if (args.includes("--help") || args.includes("-h")) {
    console.log(`Usage: jait node [gateway-url] [--name <name>] [--pair]

Connect this computer to a Jait gateway. Enter the gateway URL at the prompt
or pass it on the command line. Follow the approval link when prompted.
Run jait node again to reconnect using the saved gateway. Press Ctrl+C to stop.

Options:
  --name <name>  Name shown on the gateway (defaults to this computer's hostname)
  --pair         Request approval again to replace this gateway's saved credential

Environment:
  JAIT_PRIMARY_GATEWAY  Set a gateway URL for unattended runs
  JAIT_PRIMARY_TOKEN    Pair with an existing gateway access token
  JAIT_NODE_NAME        Set the node name when --name is omitted
  JAIT_STATE_DIR        Override the local node state directory
`);
    return;
  }

  const options = parseArgs(args);
  const explicitGateway = options.gateway ?? process.env.JAIT_PRIMARY_GATEWAY?.trim();
  let gateway = explicitGateway ? gatewayUrl(explicitGateway) : undefined;
  const { getStateDirectory, prepareNode } = await import("../dist/node-runner.js");
  const statePath = join(getStateDirectory(), CONNECTION_FILE);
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
    const nodeStatus = {
      get state() {
        return currentNodeState;
      },
      subscribe(listener) {
        statusListeners.add(listener);
        return () => statusListeners.delete(listener);
      },
    };

    runner = prepareNode({
      gateway: gateway.href,
      nodeName,
      quiet,
      onStatus: (event) => {
        currentNodeState = event.state;
        for (const listener of statusListeners) listener(event);
      },
    });
    const base = gatewayHttpUrl(gateway);
    let approval;
    if (!options.pair && saved?.gateway === gateway.href && saved.nodeId === runner.nodeId &&
        isBrowserCredential(saved.credential, "jait-node-") &&
        isBrowserCredential(saved.chatToken, "jait-terminal-chat-") &&
        (!chat || await savedBrowserApprovalIsActive(base, saved.chatToken, stop.signal))) {
      approval = { credential: saved.credential, chatToken: saved.chatToken };
    }
    if (!approval && interactive && !process.env.JAIT_PRIMARY_TOKEN?.trim() &&
        (chat || options.pair || !runner.hasCredential)) {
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
    await Promise.race([runner.start(token), stopped]);
    if (stop.signal.aborted) return;
    if (!approval) await writePrivateTerminalState(statePath, { gateway: gateway.href, nodeName });
    if (chat) {
      // Let terminal chat handle interrupts, including cancellation of an active turn.
      removeShutdownHandlers();
      if (!quiet) {
        console.error("Jait node connected.");
      }
      const scope = approval && chatSignIn?.scopedNodeChat ? {
        setProjectRoot: runner.setTerminalChatProjectRoot,
        onLogout: async () => {
          const saved = await readSavedConnection(statePath);
          if (saved?.gateway !== gateway.href || saved.nodeId !== runner.nodeId || saved.chatToken !== approval.chatToken) return;
          const { chatToken, ...connection } = saved;
          void chatToken;
          await writePrivateTerminalState(statePath, connection);
        },
      } : undefined;
      await chat.open(base, chatSignIn, runner.nodeId, nodeStatus, scope);
      return;
    }
    console.log("Jait node connected. Press Ctrl+C to stop.");
    await stopped;
  } catch (error) {
    if (!stop.signal.aborted) throw error;
  } finally {
    runner?.stop();
    removeShutdownHandlers();
  }
}
