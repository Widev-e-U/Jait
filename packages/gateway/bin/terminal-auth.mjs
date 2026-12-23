import { createInterface } from "node:readline";
import { Writable } from "node:stream";

export class InputCancelled extends Error {
  constructor() {
    super("Input cancelled.");
  }
}

export function prompt(label, signal, secret = false) {
  signal?.throwIfAborted();
  // Let readline handle editing and cancellation without echoing secrets.
  const output = secret ? new Writable({ write(_chunk, _encoding, done) { done(); } }) : process.stderr;
  const readline = createInterface({ input: process.stdin, output, terminal: true, historySize: 0 });
  if (secret) process.stderr.write(label);
  return new Promise((resolve, reject) => {
    const cancel = () => readline.close();
    readline.once("SIGINT", cancel);
    readline.once("close", () => {
      signal?.removeEventListener("abort", cancel);
      if (secret) process.stderr.write("\n");
      reject(new InputCancelled());
    });
    signal?.addEventListener("abort", cancel, { once: true });
    readline.question(secret ? "" : label, (answer) => {
      resolve(answer);
      readline.close();
    });
  });
}

export async function choose(label, choices, signal) {
  console.error(`\n${label}`);
  choices.forEach((choice, index) => console.error(`  ${index + 1}. ${choice}`));
  for (;;) {
    const answer = (await prompt("Selection [1]: ", signal)).trim();
    if (!answer) return 0;
    const index = choices.findIndex((_, index) => answer === String(index + 1));
    if (index >= 0) return index;
    console.error(`Enter a number from 1 to ${choices.length}.`);
  }
}

export function isAccessToken(value) {
  return typeof value === "string" && /^[!-~]+$/u.test(value);
}

export async function gatewayAccessToken(base, { createUser = false, savedUsername, signal } = {}) {
  const method = await choose("How would you like to sign in?", [
    createUser ? "Create the first user account" : "Sign in with username and password",
    "Use a Jait access token",
  ], signal);
  if (method === 1) {
    for (;;) {
      const token = (await prompt("Jait access token (hidden): ", signal, true)).trim();
      if (isAccessToken(token)) return token;
      console.error("Enter a Jait access token without spaces.");
    }
  }

  const defaultUsername = !createUser && typeof savedUsername === "string" &&
    !/[\p{Cc}\p{Bidi_Control}]/u.test(savedUsername) ? savedUsername.trim() : "";
  let usernamePrompt = createUser ? "New username: " : "Gateway username: ";
  if (defaultUsername) usernamePrompt = `Gateway username [${defaultUsername}]: `;
  let username = "";
  while (!username) {
    username = (await prompt(usernamePrompt, signal)).trim() || defaultUsername;
  }
  let password;
  for (;;) {
    password = await prompt("Password (hidden): ", signal, true);
    if (!createUser && password) break;
    if (password.length < 8) {
      console.error(createUser ? "Use at least 8 characters." : "Enter your gateway password.");
    } else if (password === await prompt("Confirm password (hidden): ", signal, true)) {
      break;
    } else {
      console.error("The passwords did not match. Try again.");
    }
  }

  const endpoint = new URL(createUser ? "api/auth/register" : "api/auth/login", base);
  const deadline = AbortSignal.timeout(10_000);
  let response;
  try {
    response = await fetch(endpoint, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ username, password }),
      redirect: "error",
      signal: signal ? AbortSignal.any([signal, deadline]) : deadline,
    });
  } catch {
    throw new Error("Could not reach the gateway sign-in endpoint. Check the URL and try again.");
  }
  if (!response.ok) {
    await response.body?.cancel();
    if (createUser && (response.status === 403 || response.status === 409)) {
      throw new Error("The gateway already has an account. Run 'jait' again and sign in.");
    }
    if (!createUser && (response.status === 401 || response.status === 403)) {
      throw new Error("Gateway sign-in was denied. Check your username and password.");
    }
    throw new Error(`Gateway sign-in returned HTTP ${response.status}.`);
  }
  const result = await response.json().catch(() => null);
  if (!isAccessToken(result?.access_token)) {
    throw new Error("The gateway sign-in response did not contain a valid access token.");
  }
  return result.access_token;
}
