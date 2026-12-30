import { createInterface } from "node:readline";
import { Writable } from "node:stream";

export class InputCancelled extends Error {
  constructor() {
    super("Input cancelled.");
  }
}

function rethrowIfCancelled(error) {
  if (error instanceof InputCancelled || error?.cancelled === true) {
    throw new InputCancelled();
  }
  throw error;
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

export async function promptText(label, { signal, secret = false, ui, subtitle, placeholder, defaultValue, hint, validate } = {}) {
  if (ui) {
    try {
      return await ui.input({
        title: label,
        subtitle,
        placeholder,
        defaultValue,
        secret,
        hint,
        validate,
        signal,
      });
    } catch (error) {
      rethrowIfCancelled(error);
    }
  }
  for (;;) {
    const value = await prompt(label, signal, secret);
    const resolved = value || defaultValue || "";
    const problem = validate?.(resolved);
    if (!problem) return resolved;
    console.error(problem);
  }
}

export async function choose(label, choices, signal, { ui, subtitle, note, initialIndex = 0 } = {}) {
  if (ui) {
    try {
      return await ui.choose({
        title: label,
        subtitle,
        note,
        choices,
        initialIndex,
        signal,
      });
    } catch (error) {
      rethrowIfCancelled(error);
    }
  }
  console.error(`\n${label}`);
  choices.forEach((choice, index) => {
    const text = typeof choice === "string" ? choice : choice.label;
    console.error(`  ${index + 1}. ${text}`);
  });
  for (;;) {
    const answer = (await prompt(`Selection [${initialIndex + 1}]: `, signal)).trim();
    if (!answer) return initialIndex;
    const index = choices.findIndex((_, idx) => answer === String(idx + 1));
    if (index >= 0) return index;
    console.error(`Enter a number from 1 to ${choices.length}.`);
  }
}

export function isAccessToken(value) {
  return typeof value === "string" && /^[!-~]+$/u.test(value);
}

export async function gatewaySignIn(
  base,
  { createUser = false, savedUsername, savedMethod, signal, ui, gatewayLabel, notice } = {},
) {
  const subtitle = gatewayLabel ? `Gateway ${gatewayLabel}` : undefined;
  let method;
  if (!createUser && (savedMethod === "password" || savedMethod === "token")) {
    method = savedMethod;
  } else {
    const selected = await choose(
      "How would you like to sign in?",
      [
        {
          label: createUser ? "Create the first user account" : "Sign in with username and password",
          description: createUser
            ? "Register the gateway owner account and stay signed in"
            : "Sign in with your gateway account — your session stays saved",
        },
        {
          label: "Use a Jait access token",
          description: "Authenticate with an existing bearer token",
        },
      ],
      signal,
      { ui, subtitle, note: notice },
    );
    method = selected === 1 ? "token" : "password";
  }

  if (method === "token") {
    if (ui) {
      const token = (await promptText("Enter Jait access token", {
        signal,
        secret: true,
        ui,
        subtitle,
        hint: notice ?? "Run 'jait setup' anytime to switch sign-in methods.",
        placeholder: "Paste access token…",
        validate: (value) => (isAccessToken(value.trim()) ? undefined : "Enter a Jait access token without spaces."),
      })).trim();
      return { token, method };
    }
    for (;;) {
      const token = (await prompt("Jait access token (hidden): ", signal, true)).trim();
      if (isAccessToken(token)) return { token, method };
      console.error("Enter a Jait access token without spaces.");
    }
  }

  const defaultUsername = !createUser && typeof savedUsername === "string" &&
    !/[\p{Cc}\p{Bidi_Control}]/u.test(savedUsername) ? savedUsername.trim() : "";

  let username = "";
  if (ui) {
    username = (await promptText(createUser ? "Choose a username" : "Gateway username", {
      signal,
      ui,
      subtitle,
      defaultValue: defaultUsername || undefined,
      placeholder: defaultUsername ? undefined : "Username",
      hint: notice ?? (createUser ? "Create the first administrator account for this gateway." : "Run 'jait setup' anytime to switch gateway or sign-in method."),
      validate: (value) => (value.trim() ? undefined : "Enter a username."),
    })).trim();
  } else {
    let usernamePrompt = createUser ? "New username: " : "Gateway username: ";
    if (defaultUsername) usernamePrompt = `Gateway username [${defaultUsername}]: `;
    while (!username) {
      username = (await prompt(usernamePrompt, signal)).trim() || defaultUsername;
    }
  }

  let password;
  if (ui) {
    for (;;) {
      password = await promptText(createUser ? "Create a password" : `Password for ${username}`, {
        signal,
        secret: true,
        ui,
        subtitle,
        placeholder: "Password",
        hint: createUser ? "Use at least 8 characters." : "Your session token is saved privately in ~/.jait/terminal.json.",
        validate: (value) => {
          if (!value) return "Enter your password.";
          if (createUser && value.length < 8) return "Use at least 8 characters.";
          return undefined;
        },
      });
      if (!createUser) break;
      const confirm = await promptText("Confirm password", {
        signal,
        secret: true,
        ui,
        subtitle,
        placeholder: "Confirm password",
      });
      if (password === confirm) break;
      notice = "The passwords did not match. Try again.";
    }
  } else {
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
  return { token: result.access_token, method };
}

export async function gatewayAccessToken(base, options = {}) {
  const { token } = await gatewaySignIn(base, options);
  return token;
}
