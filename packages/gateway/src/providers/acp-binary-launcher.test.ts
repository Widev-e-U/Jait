import { execFile } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { promisify } from "node:util";
import { describe, expect, it } from "vitest";

const execFileAsync = promisify(execFile);

async function withExecutableFixture(verify: (launch: (checksum?: string) => ReturnType<typeof execFileAsync>, checksum: string) => Promise<void>): Promise<void> {
  const scratch = join(import.meta.dirname, "../../../../.jait/artifacts/disposable");
  await mkdir(scratch, { recursive: true });
  const root = await mkdtemp(join(scratch, "acp-standalone-test-"));
  try {
    const binary = await readFile("/bin/echo");
    const checksum = createHash("sha256").update(binary).digest("hex");
    const preload = join(root, "download.mjs");
    await writeFile(preload, `globalThis.fetch = async () => new Response(Bun.file("/bin/echo"));\n`);
    const launch = (sha256?: string) => {
      const spec = Buffer.from(JSON.stringify({
        id: "standalone-agent",
        version: "1.0.0",
        target: process.arch === "arm64" ? "linux-aarch64" : "linux-x86_64",
        archive: "https://example.com/download?file=standalone-agent",
        cmd: "./bin/agent",
        args: ["standalone ACP agent"],
        sha256,
      })).toString("base64url");
      return execFileAsync("bun", ["--preload", preload, join(import.meta.dirname, "acp-binary-launcher.ts"), spec], {
        env: { ...process.env, JAIT_ACP_BINARY_ROOT: root },
        timeout: 5_000,
      });
    };
    await verify(launch, checksum);
  } finally {
    await rm(root, { recursive: true, force: true });
  }
}

describe.skipIf(process.platform !== "linux")("ACP binary launcher standalone downloads", () => {
  it("installs and runs a registry executable with a matching checksum", async () => {
    await withExecutableFixture(async (launch, checksum) => {
      await expect(launch(checksum)).resolves.toMatchObject({ stdout: "standalone ACP agent\n" });
    });
  });

  it("rejects standalone executables without a matching checksum", async () => {
    await withExecutableFixture(async (launch) => {
      await expect(launch()).rejects.toMatchObject({ stderr: expect.stringContaining("Missing checksum") });
      await expect(launch("0".repeat(64))).rejects.toMatchObject({ stderr: expect.stringContaining("Checksum mismatch") });
    });
  });
});
