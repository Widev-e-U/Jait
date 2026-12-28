import { mkdir, mkdtemp, realpath, symlink, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, it } from "vitest";
import { PathGuard } from "./path-guard.js";

it("permits new canonical paths but refuses aliases and changed roots", async () => {
  const base = fileURLToPath(new URL("../../../../.jait/artifacts/disposable/", import.meta.url));
  await mkdir(base, { recursive: true });
  const root = await realpath(await mkdtemp(join(base, "canonical-path-")));
  const guard = new PathGuard({ projectRoot: root });
  await mkdir(join(root, "dir"));
  await symlink("dir", join(root, "alias"), "dir");
  await writeFile(join(root, "file"), "");
  await expect(guard.validateCanonicalPath("dir/new", true)).resolves.toBe(join(root, "dir/new"));
  await expect(guard.validateCanonicalPath("dir/new")).rejects.toMatchObject({ code: "ENOENT" });
  await expect(guard.validateCanonicalPath("alias/new", true)).rejects.toThrow("Symbolic links");
  await expect(guard.validateWithSymlinkCheck("alias/new")).resolves.toBe(join(root, "alias/new"));
  await expect(guard.validateWithSymlinkCheck("file/new")).rejects.toMatchObject({ code: "ENOTDIR" });
  const moved = new PathGuard({ projectRoot: join(root, "alias") });
  await expect(moved.validateCanonicalPath(".")).rejects.toThrow("has moved");
  expect(guard.isAllowed(".SSH/config")).toBe(false);
  const lexical = new PathGuard({ projectRoot: root, checkSymlinks: false });
  await expect(lexical.validateWithSymlinkCheck("file")).resolves.toBe(join(root, "file"));
});
