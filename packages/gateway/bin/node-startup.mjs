// Per-user startup for the outbound node. This never manages the gateway service.
import { execFile, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdir, rm } from "node:fs/promises";
import { homedir } from "node:os";
import { dirname, isAbsolute, join } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import { writePrivateFile } from "./terminal-state.mjs";

const worker = fileURLToPath(new URL("./node-worker.mjs", import.meta.url));
const loginKey = String.raw`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`;
const exec = promisify(execFile);
const run = (file, args) => exec(file, args, { timeout: 10_000, windowsHide: true });

export function serviceName(dir) {
  return "jait-node-" + createHash("sha256").update(dir).digest("hex").slice(0, 16);
}

function configHome() {
  const home = process.env.XDG_CONFIG_HOME;
  return home && isAbsolute(home) ? home : join(homedir(), ".config");
}

function serviceFile(dir, manager) {
  const name = serviceName(dir);
  if (manager === "launchd") return join(homedir(), "Library", "LaunchAgents", `dev.jait.${name}.plist`);
  if (manager === "systemd") return join(configHome(), "systemd", "user", `${name}.service`);
  return join(configHome(), "autostart", `${name}.desktop`);
}

export async function startupManager() {
  if (process.platform === "win32") return "windows";
  if (process.platform === "darwin") return "launchd";
  if (process.platform === "linux") {
    try {
      await run("systemctl", ["--user", "show", "--property=Version", "--value"]);
      return "systemd";
    } catch {
      if (process.env.XDG_CURRENT_DESKTOP || process.env.DISPLAY || process.env.WAYLAND_DISPLAY) return "desktop";
    }
  }
  return "detached";
}

export function startupDefinition(manager, name, args) {
  if (args.some((arg) => !isAbsolute(arg) || /\p{Cc}/u.test(arg))) {
    throw new Error("Node startup requires absolute paths without control characters.");
  }
  if (manager === "windows") {
    if (args.some((arg) => arg.includes('"'))) throw new Error("Invalid node startup path.");
    const command = args.map((arg) => `"${arg.replace(/\\+$/u, (slashes) => slashes.repeat(2))}"`).join(" ");
    if (command.length > 260) throw new Error("Node startup paths exceed the Windows sign-in command length.");
    return command;
  }
  if (manager === "launchd") {
    const xml = (s) => s.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;");
    return `<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>dev.jait.${name}</string>
<key>ProgramArguments</key><array>${args.map((s) => `<string>${xml(s)}</string>`).join("")}</array>
<key>RunAtLoad</key><true/>
<key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
</dict></plist>
`;
  }
  const quote = (arg) => `"${arg.replaceAll("%", "%%").replace(/["\\]/gu, "\\$&")}"`;
  if (manager === "desktop") {
    const command = args.map((arg) => quote(arg).replace(/[\x60$]/gu, "\\$&").replaceAll("\\", "\\\\")).join(" ");
    return `[Desktop Entry]
Type=Application
Name=Jait node
Exec=${command}
Terminal=false
`;
  }
  return `[Unit]
Description=Jait background node
After=network-online.target

[Service]
Type=simple
ExecStart=:${args.map(quote).join(" ")}
Restart=on-failure
RestartSec=5
UMask=0077

[Install]
WantedBy=default.target
`;
}

async function startDetached(dir) {
  // Do not pass bootstrap credentials or a terminal's environment to the worker.
  const allowed = /^(HOME|USER|LOGNAME|SHELL|PATH|LANG|LC_.*|TZ|SYSTEMROOT|WINDIR|COMSPEC|PATHEXT|USERPROFILE|APPDATA|LOCALAPPDATA|TEMP|TMP|TMPDIR|NODE_EXTRA_CA_CERTS|SSL_CERT_FILE)$/iu;
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => allowed.test(key)));
  const child = spawn(process.execPath, [worker, dir], {
    cwd: homedir(), env, detached: true, stdio: "ignore", windowsHide: true,
  });
  await new Promise((resolve, reject) => {
    child.once("error", reject);
    child.once("spawn", resolve);
  });
  child.unref();
}

export async function startService(dir, manager) {
  const name = serviceName(dir);
  if (manager === "detached") return startDetached(dir);
  const definition = startupDefinition(manager, name, [process.execPath, worker, dir]);
  if (manager === "windows") {
    await run("reg.exe", ["add", loginKey, "/v", name, "/t", "REG_SZ", "/d", definition, "/f"]);
    return startDetached(dir);
  }
  const path = serviceFile(dir, manager);
  await mkdir(dirname(path), { mode: 0o700, recursive: true });
  await writePrivateFile(path, definition);
  if (manager === "systemd") {
    await run("systemctl", ["--user", "daemon-reload"]);
    await run("systemctl", ["--user", "enable", "--now", `${name}.service`]);
  } else if (manager === "launchd") {
    await run("launchctl", ["bootstrap", `gui/${process.getuid()}`, path]);
  } else {
    await startDetached(dir);
  }
}

export async function removeService(dir, manager) {
  const name = serviceName(dir);
  if (manager === "detached") return;
  if (manager === "windows") {
    await run("reg.exe", ["delete", loginKey, "/v", name, "/f"]);
    return;
  }
  const path = serviceFile(dir, manager);
  if (manager === "systemd") {
    await run("systemctl", ["--user", "disable", "--now", `${name}.service`]);
  } else if (manager === "launchd") {
    await run("launchctl", ["bootout", `gui/${process.getuid()}/dev.jait.${name}`]).catch(() => {});
  }
  await rm(path, { force: true });
  if (manager === "systemd") await run("systemctl", ["--user", "daemon-reload"]);
}
