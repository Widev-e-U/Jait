import { realpath } from "node:fs/promises";
import { setTimeout as delay } from "node:timers/promises";
import { choose, gatewayAccessToken, isAccessToken, prompt } from "./terminal-auth.mjs";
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
  throw new Error(`Jait did not become ready at ${origin.origin}. Check the configured port and 'jait daemon logs'.`);
}

function gatewayAddress(base) {
  return base.pathname === "/" ? base.origin : base.href;
}

async function tokenAccount(base, token, signal) {
  const timeout = AbortSignal.timeout(10_000);
  let response;
  try {
    response = await fetch(new URL("api/auth/me", base), {
      headers: { authorization: `Bearer ${token}` },
      redirect: "error",
      signal: signal ? AbortSignal.any([signal, timeout]) : timeout,
    });
  } catch {
    throw new Error("Could not reach the gateway to check your sign-in.");
  }
  if (response.status === 401 || response.status === 403) {
    await response.body?.cancel();
    return undefined;
  }
  const account = await response.json().catch(() => null);
  if (!response.ok || typeof account?.id !== "string") {
    throw new Error(`The gateway could not check your sign-in (HTTP ${response.status}).`);
  }
  return account;
}

async function signIn(base, { saved, health, signal }) {
  const origin = gatewayAddress(base);
  const previous = saved?.origin === origin ? saved : undefined;
  let token = previous?.token;
  let account;
  if (isAccessToken(token)) {
    account = await tokenAccount(base, token, signal);
    if (!account) console.error("Your saved access token has expired or was rejected. Sign in again.");
  }

  if (!account) {
    console.error(`Gateway ${origin}`);
    token = await gatewayAccessToken(base, {
      createUser: health?.hasUsers === false, savedUsername: previous?.username, signal,
    });
    account = await tokenAccount(base, token, signal);
    if (!account) {
      throw new Error("The access token was rejected. Use a valid Jait token from this gateway or sign in with your account.");
    }
  }
  return { origin, token, username: typeof account.username === "string" ? account.username : undefined };
}

async function rememberSignIn(statePath, saved, role, auth) {
  if (saved?.role !== role || saved?.origin !== auth.origin ||
      saved.token !== auth.token || saved.username !== auth.username) {
    await writePrivateTerminalState(statePath, { role, ...auth });
  }
}

async function trustFolder(projectPath) {
  const label = JSON.stringify(projectPath).replace(/[\p{Cc}\p{Bidi_Control}]/gu, (character) =>
    "\\u" + character.codePointAt(0).toString(16).padStart(4, "0"));
  console.error(`\nFolder ${label}`);
  console.error("When you chat, Jait may read files in this folder and send their contents to your configured model providers.");
  for (;;) {
    const answer = (await prompt("Trust this folder? [y/N]: ")).trim().toLowerCase();
    if (answer === "y" || answer === "yes") return true;
    if (!answer || answer === "n" || answer === "no") return false;
    console.error("Enter y or n.");
  }
}

export async function runInteractiveTerminal({ setup, gatewayUrl, statePath, localGateway, startGateway, openChat }) {
  const saved = setup ? undefined : await readPrivateTerminalState(statePath);
  let role = saved?.role === "gateway" || saved?.role === "node" ? saved.role : undefined;
  if (!role) {
    const selected = await choose("How will you use this computer?", [
      "Gateway — run Jait here and open terminal chat",
      "Node — connect to an existing Jait gateway and open terminal chat",
    ]);
    role = selected === 0 ? "gateway" : "node";
  }

  const enterChat = async (base, auth, nodeId) => {
    await rememberSignIn(statePath, saved, role, auth);
    const projectPath = await realpath(process.cwd());
    if (!await trustFolder(projectPath)) {
      console.error("Chat canceled.");
      return;
    }
    return openChat({ gatewayUrl: base.href, token: auth.token, project: { projectPath, nodeId } });
  };

  if (role === "node") {
    const { connectNode } = await import("./node-connect.mjs");
    return connectNode(gatewayUrl ? [gatewayUrl] : [], {
      chat: { signIn: (base, signal) => signIn(base, { saved, signal }), open: enterChat },
    });
  }

  const origin = localGateway();
  if (gatewayUrl && new URL(gatewayUrl).href !== origin.href) {
    throw new Error("Run 'jait setup' and choose Node to connect to another gateway.");
  }
  const health = await waitForLocalGateway(origin, startGateway);
  const auth = await signIn(origin, { saved, health });
  if (saved?.role !== "gateway") {
    console.error(`To connect an AI provider, open ${new URL("/settings?tab=api", origin).href}`);
  }
  return enterChat(origin, auth, "gateway");
}
