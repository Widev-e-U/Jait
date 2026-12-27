import { setTimeout as delay } from "node:timers/promises";

export function isBrowserCredential(value, prefix) {
  return typeof value === "string" && value.startsWith(prefix) &&
    /^[A-Za-z0-9_-]{1,512}$/u.test(value.slice(prefix.length));
}

async function request(base, route, signal, options = {}) {
  try {
    return await fetch(new URL(route, base), {
      ...options,
      redirect: "error",
      credentials: "omit",
      signal: AbortSignal.any([signal, AbortSignal.timeout(10_000)]),
    });
  } catch (error) {
    if (signal.aborted) throw error;
    throw new Error("Could not reach the gateway for node approval. Check the URL and try again.");
  }
}

async function readReply(response) {
  if (!response.headers.get("content-type")?.toLowerCase().startsWith("application/json") || !response.body) {
    await response.body?.cancel();
    throw new Error("The gateway did not return a node approval response.");
  }
  const decoder = new TextDecoder();
  let length = 0;
  let text = "";
  for await (const chunk of response.body) {
    length += chunk.byteLength;
    if (length > 8192) throw new Error("The gateway returned an oversized node approval response.");
    text += decoder.decode(chunk, { stream: true });
  }
  try {
    return JSON.parse(text + decoder.decode());
  } catch {
    throw new Error("The gateway returned an invalid node approval response.");
  }
}

export async function savedBrowserApprovalIsActive(base, token, signal) {
  const response = await request(base, "api/terminal-chat/auth/settings", signal, {
    headers: { authorization: `Bearer ${token}` },
  });
  await response.body?.cancel();
  if (response.status === 401 || response.status === 403) return false;
  if (!response.ok) throw new Error(`The gateway could not check the saved node approval (HTTP ${response.status}).`);
  return true;
}

export async function requestBrowserApproval(base, device, signal) {
  const route = "api/nodes/pairing";
  const started = await request(base, route, signal, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(device),
  });
  if (!started.ok) {
    await started.body?.cancel();
    // Older gateways use the existing interactive sign-in flow.
    if (started.status === 404 || started.status === 405) return undefined;
    throw new Error(`The gateway could not start node approval (HTTP ${started.status}).`);
  }
  const { requestId, pollToken, confirmationCode, expiresAt } = await readReply(started) ?? {};
  if (typeof requestId !== "string" || !/^[A-Za-z0-9_-]{1,128}$/u.test(requestId) ||
      !isBrowserCredential(pollToken, "jait-pair-") ||
      typeof confirmationCode !== "string" || !/^\d{8}$/u.test(confirmationCode) ||
      !Number.isSafeInteger(expiresAt)) {
    throw new Error("The gateway returned an invalid node approval request.");
  }

  const approval = new URL("node-pairing", base);
  approval.searchParams.set("requestId", requestId);
  console.error(`\nOpen this link to approve this node:\n  ${approval.href}`);
  console.error(`Confirmation code: ${confirmationCode}\nWaiting for approval. Press Ctrl+C to cancel.\n`);
  const deadlineAt = Math.min(expiresAt * 1000, Date.now() + 10 * 60_000);
  while (Date.now() < deadlineAt) {
    await delay(1200, undefined, { signal });
    const checked = await request(base, `${route}/${requestId}/poll`, signal, {
      method: "POST",
      headers: { authorization: `Bearer ${pollToken}` },
    });
    if (!checked.ok) {
      await checked.body?.cancel();
      if (checked.status === 404 || checked.status === 410) break;
      throw new Error(`The gateway could not check node approval (HTTP ${checked.status}).`);
    }
    const result = await readReply(checked);
    if (result?.status === "pending") continue;
    if (result?.status === "denied") throw new Error("Node approval was denied in the browser.");
    if (result?.status === "approved" &&
        isBrowserCredential(result.credential, "jait-node-") &&
        isBrowserCredential(result.chatToken, "jait-terminal-chat-")) {
      return { credential: result.credential, chatToken: result.chatToken };
    }
    throw new Error("The gateway returned an invalid node approval decision.");
  }
  throw new Error("The node approval expired. Start setup again for a new link.");
}
