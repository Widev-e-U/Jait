import { execFile } from "node:child_process";
import { mkdir, mkdtemp, readFile, stat, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { promisify } from "node:util";
import { expect, test } from "vitest";

const startup = new URL("../../gateway/bin/node-startup.mjs", import.meta.url);

test("user startup quotes paths and rejects command injection", async () => {
  const { startupDefinition } = await import(startup.href);
  const name = "jait-node-fixture";
  const args = ["/opt/node", "/app space/worker.mjs", "/%n $USER & state"];
  const unit = startupDefinition("systemd", name, args);
  expect(unit).toContain('ExecStart=:"/opt/node"');
  expect(unit).toContain('%%n $USER & state"');
  expect(unit).toContain("Restart=on-failure");
  expect(unit).toContain("WantedBy=default.target");
  const plist = startupDefinition("launchd", name, args);
  expect(plist).toContain("<key>RunAtLoad</key><true/>");
  expect(plist).toContain("%n $USER &amp; state</string>");
  const desktop = startupDefinition("desktop", name, args);
  expect(desktop).toContain("%%n \\\\$USER & state");
  expect(desktop).toContain("Terminal=false");
  const short = ["/node", "/app space/worker.mjs", "/node state"];
  expect(startupDefinition("windows", name, short)).toEqual('"/node" "/app space/worker.mjs" "/node state"');
  expect(() => startupDefinition("windows", name, ['/dir/with"quote'])).toThrow();
  expect(() => startupDefinition("windows", name, ["/" + "a".repeat(300)])).toThrow();
  for (const manager of ["systemd", "launchd", "desktop", "windows"]) {
    expect(() => startupDefinition(manager, name, ["relative"])).toThrow();
    expect(() => startupDefinition(manager, name, ["/dir\nExecStart=/unexpected"])).toThrow();
  }
});

test.skipIf(process.platform !== "linux")("installs and removes only the user's node unit with an isolated service manager", async () => {
  const { serviceName } = await import(startup.href);
  const root = await mkdtemp(join(tmpdir(), "jait-unit-"));
  const home = join(root, "home");
  const dir = join(home, "state with spaces");
  const config = join(home, ".config");
  const name = serviceName(dir);
  const unit = join(config, "systemd", "user", name + ".service");
  const installed = join(root, "unit");
  const invocations = join(root, "calls");
  await mkdir(dir, { recursive: true });
  await writeFile(join(root, "systemctl"), '#!/bin/sh\nprintf "%s\\n" "$*" >> "$CALLS"\n', { mode: 0o755 });
  // This child can only find the stub manager. Never contact the host service.
  await promisify(execFile)(process.execPath, ["--input-type=module", "-e", `
    import { copyFile } from "node:fs/promises";
    import { startupManager, startService, removeService } from ${JSON.stringify(startup.href)};
    const manager = await startupManager();
    if (manager !== "systemd") throw new Error("Missing stub service manager");
    await startService(process.env.STATE, manager);
    await copyFile(process.env.UNIT, process.env.COPY);
    await removeService(process.env.STATE, manager);
  `], {
    timeout: 5000,
    env: { HOME: home, XDG_CONFIG_HOME: config, PATH: root, CALLS: invocations, STATE: dir,
      UNIT: unit, COPY: installed, JAIT_PRIMARY_TOKEN: "private-token-that-must-not-be-copied" },
  });
  const definition = await readFile(installed, "utf8");
  expect(definition).toContain('node-worker.mjs"');
  expect(definition).toContain(`"${dir}"`);
  expect(definition).not.toContain("private-token");
  expect((await stat(installed)).mode & 0o077).toBe(0);
  await expect(stat(unit)).rejects.toMatchObject({ code: "ENOENT" });
  expect((await readFile(invocations, "utf8")).trim().split("\n")).toEqual([
    "--user show --property=Version --value", "--user daemon-reload",
    `--user enable --now ${name}.service`, `--user disable --now ${name}.service`,
    "--user daemon-reload",
  ]);
});
