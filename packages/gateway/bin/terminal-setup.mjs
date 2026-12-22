import { setTimeout as delay } from "node:timers/promises";
import { choose, gatewayAccessToken, isAccessToken } from "./terminal-auth.mjs";
import { readPrivateTerminalState, writePrivateTerminalState } from "./terminal-state.mjs";

async function localHealth(origin, deadline) {
  const timeout = AbortSignal.timeout(1_500);
  try {
    const response = await fetch(new URL("/health", origin), {
      redirect: "error",
      signal: deadline ? AbortSignal.any([deadline, timeout]) : timeout,
    });
    if (!response.ok) {
      await response.body?.cancel();
      return undefined;
    }
    const health = await response.json();
    if (health?.healthy === true && typeof health.version === "string") return health;
  } catch { /* The service may still be starting. */ }
  return undefined;
}

async function waitForLocalGateway(origin, startGateway) {
  const running = await localHealth(origin);
  if (running) return running;

  console.error(`Starting the local gateway at ${origin.origin}…`);
  startGateway(origin.port || "80");
  const deadline = AbortSignal.timeout(45_000);
  while (!deadline.aborted) {
    const health = await localHealth(origin, deadline);
    if (health) return health;
    await delay(250);
  }
  throw new Error(`Jait did not become ready at ${origin.origin}. Check 'jait daemon logs'. If the gateway uses another port, pass its URL to 'jait chat --gateway-url'.`);
}

async function acceptsToken(origin, token) {
  let response;
  try {
    response = await fetch(new URL("/api/auth/me", origin), {
      headers: { authorization: `Bearer ${token}` },
      redirect: "error",
      signal: AbortSignal.timeout(10_000),
    });
  } catch {
    throw new Error("Could not reach the gateway to check your sign-in.");
  }
  if (response.status === 401 || response.status === 403) {
    await response.body?.cancel();
    return false;
  }
  const account = await response.json().catch(() => null);
  if (!response.ok || typeof account?.id !== "string") {
    throw new Error(`The gateway could not check your sign-in (HTTP ${response.status}).`);
  }
  return true;
}

async function signIn(origin, { remembered, statePath, health, save }) {
  if (remembered?.origin === origin.origin && isAccessToken(remembered.token)) {
    if (await acceptsToken(origin, remembered.token)) return remembered.token;
    console.error("Your saved access token has expired or was rejected. Sign in again.");
  }

  console.error(`Gateway ${origin.origin}`);
  const token = await gatewayAccessToken(origin, { createUser: health?.hasUsers === false });
  if (!await acceptsToken(origin, token)) {
    throw new Error("The access token was rejected. Use a valid Jait token from this gateway or sign in with your account.");
  }
  if (save) await writePrivateTerminalState(statePath, { role: "gateway", origin: origin.origin, token });
  return token;
}

export async function runInteractiveTerminal({ command, args, statePath, localGateway, startGateway, openChat }) {
  const saved = command === "setup" ? undefined : await readPrivateTerminalState(statePath);
  const remembered = saved?.role === "gateway" ? saved : undefined;
  if (command === "chat") {
    return openChat(args, {
      gatewayUrl: remembered?.origin,
      authenticate: (origin) => signIn(origin, { remembered, statePath, save: remembered?.origin === origin.origin }),
    });
  }

  let role = saved?.role;
  if (role !== "gateway" && role !== "node") {
    const selected = await choose("How will you use this computer?", [
      "Gateway — run Jait here and open terminal chat",
      "Node — connect this computer to an existing Jait gateway",
    ]);
    role = selected === 0 ? "gateway" : "node";
  }
  if (role === "node") {
    const { connectNode } = await import("./node-connect.mjs");
    return connectNode([], { onConnected: () => writePrivateTerminalState(statePath, { role }) });
  }

  const origin = localGateway();
  const health = await waitForLocalGateway(origin, startGateway);
  return openChat([], {
    gatewayUrl: origin.href,
    authenticate: async (target) => {
      const token = await signIn(target, { remembered, statePath, health, save: true });
      if (!remembered) {
        console.error(`To connect an AI provider, open ${new URL("/settings?tab=api", target).href}`);
      }
      return token;
    },
  });
}
