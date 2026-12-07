import { randomUUID } from "node:crypto";
import { mkdir, readFile, rename, rm, writeFile } from "node:fs/promises";
import { isIPv4 } from "node:net";
import { dirname, join } from "node:path";
import { createInterface } from "node:readline";
import { Writable } from "node:stream";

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

function prompt(label, signal, secret = false) {
  if (signal.aborted) throw signal.reason;
  // Readline owns raw mode, line editing and cancellation on Linux and Windows.
  // Suppress its echo entirely when collecting a password.
  const output = secret ? new Writable({ write(_chunk, _encoding, done) { done(); } }) : process.stderr;
  const readline = createInterface({ input: process.stdin, output, terminal: true, historySize: 0 });
  if (secret) process.stderr.write(label);
  return new Promise((resolve, reject) => {
    const cancel = () => readline.close();
    readline.once("SIGINT", () => {
      reject(new Error("Input cancelled."));
      readline.close();
    });
    readline.once("close", () => {
      signal.removeEventListener("abort", cancel);
      if (secret) process.stderr.write("\n");
      reject(signal.reason ?? new Error("Input cancelled."));
    });
    signal.addEventListener("abort", cancel, { once: true });
    readline.question(secret ? "" : label, (answer) => {
      resolve(answer);
      readline.close();
    });
  });
}

async function signIn(gateway, signal) {
  const username = (await prompt("Gateway username: ", signal)).trim();
  if (!username) throw new Error("Enter your gateway username to pair this node.");
  const password = await prompt("Gateway password: ", signal, true);
  if (!password) throw new Error("Enter your gateway password to pair this node.");

  const endpoint = new URL(gateway);
  endpoint.protocol = gateway.protocol === "wss:" ? "https:" : "http:";
  endpoint.pathname = gateway.pathname.replace(/\/ws$/u, "/api/auth/login");
  let response;
  try {
    response = await fetch(endpoint, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ username, password }),
      redirect: "error",
      signal: AbortSignal.any([signal, AbortSignal.timeout(10_000)]),
    });
  } catch {
    throw new Error("Could not reach the gateway sign-in endpoint. Check the URL and try again.");
  }
  if (response.status === 401 || response.status === 403) {
    throw new Error("Gateway sign-in was denied. Check your username and password.");
  }
  if (!response.ok) throw new Error(`Gateway sign-in returned HTTP ${response.status}.`);
  const result = await response.json().catch(() => null);
  if (typeof result?.access_token !== "string" || !result.access_token) {
    throw new Error("The gateway sign-in response did not contain an access token.");
  }
  return result.access_token;
}

async function readSavedConnection(path) {
  try {
    const saved = JSON.parse(await readFile(path, "utf8"));
    if (typeof saved?.gateway === "string") return saved;
  } catch (error) {
    if (error.code !== "ENOENT" && !(error instanceof SyntaxError)) throw error;
  }
  return undefined;
}

async function saveConnection(path, gateway, nodeName) {
  const temp = `${path}.${randomUUID()}.tmp`;
  await mkdir(dirname(path), { recursive: true, mode: 0o700 });
  try {
    const connection = JSON.stringify({ gateway: gateway.href, nodeName });
    await writeFile(temp, `${connection}\n`, { flag: "wx", mode: 0o600 });
    await rename(temp, path);
  } finally {
    await rm(temp, { force: true });
  }
}

export async function connectNode(args) {
  if (args.includes("--help") || args.includes("-h")) {
    console.log(`Usage: jait node [gateway-url] [--name <name>] [--pair]

Connect this computer to a Jait gateway. Enter the gateway URL at the prompt
or pass it on the command line. The first connection asks you to sign in.
Run jait node again to reconnect using the saved gateway. Press Ctrl+C to stop.

Options:
  --name <name>  Name shown on the gateway (defaults to this computer's hostname)
  --pair         Sign in again to replace this gateway's saved credential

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
  process.on("SIGINT", shutdown);
  process.on("SIGTERM", shutdown);
  let runner;
  try {
    const saved = await readSavedConnection(statePath);
    if (!gateway) {
      if (saved) {
        gateway = gatewayUrl(saved.gateway);
      } else if (interactive) {
        gateway = gatewayUrl(await prompt("Gateway URL: ", stop.signal));
      } else {
        throw new Error("Pass a gateway URL to 'jait node' or set JAIT_PRIMARY_GATEWAY.");
      }
    }
    const savedName = saved?.gateway === gateway.href && typeof saved.nodeName === "string" ? saved.nodeName : undefined;
    const nodeName = options.name ?? (process.env.JAIT_NODE_NAME?.trim() || savedName);
    runner = prepareNode({ gateway: gateway.href, nodeName });
    let token;
    if (options.pair || !runner.hasCredential) {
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
      if (!token) token = await signIn(gateway, stop.signal);
    }
    if (stop.signal.aborted) return;
    await Promise.race([runner.start(token), stopped]);
    if (stop.signal.aborted) return;
    await saveConnection(statePath, gateway, nodeName);
    console.log("Jait node connected. Open Settings → Nodes on your gateway to grant capabilities. Press Ctrl+C to stop.");
    await stopped;
  } catch (error) {
    if (!stop.signal.aborted) throw error;
  } finally {
    runner?.stop();
    process.off("SIGINT", shutdown);
    process.off("SIGTERM", shutdown);
  }
}
