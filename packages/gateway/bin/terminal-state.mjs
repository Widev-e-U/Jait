import { randomUUID } from "node:crypto";
import { constants } from "node:fs";
import { mkdir, open, rename, rm, writeFile } from "node:fs/promises";
import { dirname } from "node:path";

export async function readPrivateTerminalState(path) {
  try {
    const flags = constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0) | (constants.O_NONBLOCK ?? 0);
    const file = await open(path, flags);
    try {
      const stat = await file.stat();
      if (!stat.isFile() || stat.size > 16_384 ||
          (process.getuid && (stat.uid !== process.getuid() || (stat.mode & 0o077) !== 0))) return undefined;
      return JSON.parse(await file.readFile("utf8"));
    } finally {
      await file.close();
    }
  } catch (error) {
    if (error.code !== "ENOENT" && error.code !== "ELOOP" && !(error instanceof SyntaxError)) throw error;
    return undefined;
  }
}

export async function writePrivateTerminalState(path, state) {
  await writePrivateFile(path, `${JSON.stringify(state)}\n`);
}

export async function writePrivateFile(path, contents) {
  const temp = `${path}.${randomUUID()}.tmp`;
  await mkdir(dirname(path), { recursive: true, mode: 0o700 });
  try {
    await writeFile(temp, contents, { flag: "wx", mode: 0o600 });
    await rename(temp, path);
  } finally {
    await rm(temp, { force: true });
  }
}
