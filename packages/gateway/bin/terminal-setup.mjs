import { realpath } from "node:fs/promises";
import { dirname } from "node:path";
import { withModeLock } from "./node-channel.mjs";
import { setTimeout as delay } from "node:timers/promises";
import { choose, gatewaySignIn, isAccessToken, prompt } from "./terminal-auth.mjs";
import { readPrivateTerminalState, writePrivateTerminalState } from "./terminal-state.mjs";

const MAX_TRUSTED_FOLDERS_PER_SCOPE = 80;
const MAX_STORED_SCOPES = 16;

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

function scopeKey(origin, nodeId) {
  return `${origin}|${nodeId}`;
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

/**
 * Validate a saved bearer token and silently slide its 7-day expiry via
 * POST /api/auth/refresh when supported, falling back to GET /api/auth/me on
 * older gateways or minimal test servers.
 */
async function verifyOrRefreshToken(base, token, signal) {
  const timeout = AbortSignal.timeout(10_000);
  let response;
  try {
    response = await fetch(new URL("api/auth/refresh", base), {
      method: "POST",
      headers: { authorization: `Bearer ${token}` },
      redirect: "error",
      signal: signal ? AbortSignal.any([signal, timeout]) : timeout,
    });
  } catch {
    throw new Error("Could not reach the gateway to check your sign-in.");
  }

  if (response.status === 200) {
    const payload = await response.json().catch(() => null);
    if (isAccessToken(payload?.access_token) && typeof payload?.user?.id === "string") {
      return { account: payload.user, token: payload.access_token };
    }
  } else if (response.status === 204 || response.status === 401 || response.status === 403) {
    await response.body?.cancel();
    return undefined;
  } else {
    await response.body?.cancel();
    if (response.status !== 404 && response.status !== 405 && response.status !== 501) {
      throw new Error(`The gateway could not check your sign-in (HTTP ${response.status}).`);
    }
  }

  const account = await tokenAccount(base, token, signal);
  return account ? { account, token } : undefined;
}

function readTrustedFolders(state) {
  if (!state || typeof state.trustedFolders !== "object" || state.trustedFolders === null || Array.isArray(state.trustedFolders)) {
    return {};
  }
  const out = {};
  for (const [key, list] of Object.entries(state.trustedFolders).slice(-MAX_STORED_SCOPES)) {
    if (!Array.isArray(list)) continue;
    const valid = list.filter((entry) => typeof entry === "string" && entry.length > 0 && entry.length <= 2048);
    if (valid.length > 0) out[key] = valid.slice(-MAX_TRUSTED_FOLDERS_PER_SCOPE);
  }
  return out;
}

export async function trustedNodeFolders(statePath, base, nodeId) {
  const state = await readPrivateTerminalState(statePath);
  return readTrustedFolders(state)[scopeKey(gatewayAddress(base), nodeId)] ?? [];
}

function isFolderTrusted(state, origin, nodeId, projectPath) {
  const folders = readTrustedFolders(state)[scopeKey(origin, nodeId)];
  return Array.isArray(folders) && folders.includes(projectPath);
}

function updateTrustedFolders(state, origin, nodeId, projectPath, trusted) {
  const map = readTrustedFolders(state);
  const key = scopeKey(origin, nodeId);
  const existing = (map[key] ?? []).filter((entry) => entry !== projectPath);
  if (trusted) {
    existing.push(projectPath);
    map[key] = existing.slice(-MAX_TRUSTED_FOLDERS_PER_SCOPE);
  } else if (existing.length > 0) {
    map[key] = existing;
  } else {
    delete map[key];
  }
  return map;
}

function readSelections(state) {
  if (!state || typeof state.selections !== "object" || state.selections === null || Array.isArray(state.selections)) {
    return {};
  }
  const out = {};
  for (const [key, value] of Object.entries(state.selections).slice(-MAX_STORED_SCOPES)) {
    if (!value || typeof value !== "object" || Array.isArray(value)) continue;
    const entry = {};
    if (typeof value.provider === "string" && value.provider.trim()) entry.provider = value.provider.trim();
    if (typeof value.model === "string" && value.model.trim()) entry.model = value.model.trim();
    if (typeof value.reasoningEffort === "string" && value.reasoningEffort.trim()) entry.reasoningEffort = value.reasoningEffort.trim();
    if (Object.keys(entry).length > 0) out[key] = entry;
  }
  return out;
}

function updateSelections(state, origin, nodeId, selection) {
  const map = readSelections(state);
  const key = scopeKey(origin, nodeId);
  const clean = {};
  if (typeof selection?.provider === "string" && selection.provider.trim()) clean.provider = selection.provider.trim();
  if (typeof selection?.model === "string" && selection.model.trim()) clean.model = selection.model.trim();
  if (typeof selection?.reasoningEffort === "string" && selection.reasoningEffort.trim()) {
    clean.reasoningEffort = selection.reasoningEffort.trim();
  }
  if (Object.keys(clean).length > 0) map[key] = clean;
  else delete map[key];
  return map;
}

async function trustFolderReadline(projectPath) {
  const label = JSON.stringify(projectPath).replace(/[\p{Cc}\p{Bidi_Control}]/gu, (character) =>
    "\\u" + character.codePointAt(0).toString(16).padStart(4, "0"));
  console.error(`\nFolder ${label}`);
  console.error("When you chat, Jait may read files in this folder and send their contents to your configured model providers.");
  for (;;) {
    const answer = (await prompt("Trust this folder? [y/N]: ")).trim().toLowerCase();
    if (answer === "y" || answer === "yes") return "remember";
    if (!answer || answer === "n" || answer === "no") return "deny";
    console.error("Enter y or n.");
  }
}

// Several terminals can use the same background node. Read under the same
// lock as the write so saving a model cannot restore trust another chat removed.
function updateTerminalState(path, update) {
  return withModeLock(dirname(path), async () => {
    const saved = await readPrivateTerminalState(path);
    const current = saved && typeof saved === "object" ? saved : {};
    const next = { ...current, ...update(current) };
    for (const [k, v] of Object.entries(next)) {
      if (v === undefined) delete next[k];
    }
    if (JSON.stringify(next) !== JSON.stringify(current)) await writePrivateTerminalState(path, next);
    return next;
  }, "terminal-settings");
}

export async function clearSavedTerminalLogin(statePath) {
  let hadLogin = false;
  await updateTerminalState(statePath, (current) => {
    hadLogin = Boolean(current.token);
    return { token: undefined };
  });
  return hadLogin;
}

export async function runInteractiveTerminal({
  setup,
  gatewayUrl,
  statePath,
  localGateway,
  startGateway,
  openChat,
  prompts,
  version,
}) {
  const existingState = await readPrivateTerminalState(statePath);
  const saved = setup ? undefined : existingState;
  let mutableState = existingState && typeof existingState === "object" ? { ...existingState } : {};

  const persistState = async (patch) => {
    mutableState = await updateTerminalState(statePath, typeof patch === "function" ? patch : () => patch);
  };

  let role = saved?.role === "gateway" || saved?.role === "node" ? saved.role : undefined;
  if (!role) {
    const selected = await choose(
      "How will you use this computer?",
      [
        {
          label: "Gateway — run Jait here and open terminal chat",
          description: "Start the local Jait gateway on this machine and open chat",
        },
        {
          label: "Node — connect to an existing Jait gateway and open terminal chat",
          description: "Pair this machine as a node on a remote Jait gateway and open chat",
        },
      ],
      undefined,
      {
        ui: prompts,
        subtitle: "First-time setup — saved for future launches",
        initialIndex: prompts && existingState?.role === "node" ? 1 : 0,
      },
    );
    role = selected === 0 ? "gateway" : "node";
  }

  const signIn = async (base, { health, signal } = {}) => {
    const origin = gatewayAddress(base);
    const previous = saved?.origin === origin ? saved : undefined;
    const hintState = existingState?.origin === origin ? existingState : undefined;
    let token = previous?.token;
    let authMethod = previous?.authMethod === "password" || previous?.authMethod === "token"
      ? previous.authMethod
      : undefined;
    let account;
    let notice;

    if (isAccessToken(token)) {
      const verified = await verifyOrRefreshToken(base, token, signal);
      if (verified) {
        account = verified.account;
        token = verified.token;
      } else {
        notice = "Your saved access token has expired or was rejected. Sign in again.";
        if (!prompts) console.error(notice);
      }
    }

    if (!account) {
      if (!prompts) console.error(`Gateway ${origin}`);
      const result = await gatewaySignIn(base, {
        createUser: health?.hasUsers === false,
        savedUsername: previous?.username ?? hintState?.username,
        savedMethod: setup ? undefined : authMethod,
        signal,
        ui: prompts,
        gatewayLabel: origin,
        notice,
      });
      token = result.token;
      authMethod = result.method;
      account = await tokenAccount(base, token, signal);
      if (!account) {
        throw new Error("The access token was rejected. Use a valid Jait token from this gateway or sign in with your account.");
      }
    }

    const auth = {
      origin,
      token,
      username: typeof account.username === "string" ? account.username : undefined,
      authMethod,
    };
    await persistState({
      role,
      origin: auth.origin,
      token: auth.token,
      username: auth.username,
      authMethod: auth.authMethod,
    });
    return auth;
  };

  const trustProject = async (auth, nodeId) => {
    const projectPath = await realpath(process.cwd());
    if (!isFolderTrusted(mutableState, auth.origin, nodeId, projectPath)) {
      const decision = prompts
        ? await prompts.trustFolder({ projectPath, gatewayLabel: auth.origin })
        : await trustFolderReadline(projectPath);
      if (decision === "deny") {
        if (!prompts) console.error("Chat canceled.");
        return;
      }
      if (decision === "remember") {
        await persistState((state) => ({
          trustedFolders: updateTrustedFolders(state, auth.origin, nodeId, projectPath, true),
        }));
      }
    }

    return projectPath;
  };

  const enterChat = async (base, auth, nodeId, projectPath, nodeStatus) => {
    const savedSelection = readSelections(mutableState)[scopeKey(auth.origin, nodeId)];
    return openChat({
      gatewayUrl: base.href,
      token: auth.token,
      scopedNodeChat: auth.scopedNodeChat,
      nodeCredential: auth.nodeCredential,
      project: { projectPath, nodeId },
      role,
      version,
      nodeStatus,
      savedSelection,
      onSaveSelection: async (selection) => {
        await persistState((state) => ({
          selections: updateSelections(state, auth.origin, nodeId, selection),
        }));
      },
      onLogout: async () => {
        await nodeStatus?.logout();
        await persistState({ token: undefined });
        await auth.onLogout?.();
      },
      trustControl: {
        isRemembered: () => isFolderTrusted(mutableState, auth.origin, nodeId, projectPath),
        setRemembered: async (remember) => {
          await persistState((state) => ({
            trustedFolders: updateTrustedFolders(state, auth.origin, nodeId, projectPath, remember),
          }));
          nodeStatus?.refreshTrust();
        },
      },
    });
  };

  if (role === "node") {
    const { connectNode } = await import("./node-connect.mjs");
    return connectNode(gatewayUrl ? [gatewayUrl] : [], {
      prompts,
      quiet: Boolean(prompts),
      chat: {
        signIn: (base, signal) => signIn(base, { signal }),
        useApproval: async (base, token) => {
          const origin = gatewayAddress(base);
          await persistState({ role, origin, token: undefined, username: undefined, authMethod: undefined });
          return { origin, token, scopedNodeChat: true };
        },
        setup,
        trustProject,
        open: enterChat,
      },
    });
  }

  const origin = localGateway();
  if (gatewayUrl && new URL(gatewayUrl).href !== origin.href) {
    throw new Error("Run 'jait setup' and choose Node to connect to another gateway.");
  }
  const health = await waitForLocalGateway(origin, startGateway);
  const auth = await signIn(origin, { health });
  if (saved?.role !== "gateway" && !prompts) {
    console.error(`To connect an AI provider, open ${new URL("/settings?tab=api", origin).href}`);
  }
  const projectPath = await trustProject(auth, "gateway");
  if (projectPath) return enterChat(origin, auth, "gateway", projectPath);
}
