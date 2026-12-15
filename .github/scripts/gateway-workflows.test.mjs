import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { posix } from "node:path";
import { test } from "node:test";

const { parse } = createRequire(new URL("../../packages/gateway/package.json", import.meta.url))("yaml");

const sharedInputs = [
  "packages/gateway/src/server.ts",
  "packages/shared/src/chat-loop.ts",
  "packages/screen-share/package.json",
  "package.json",
  "bun.lock",
];
const componentInputs = [
  "packages/api-client/src/client.ts",
  "tests/contract/tooling/component-coverage-baseline.v2.json",
  "tests/contract/fixtures/provider-mcp-binding.ts",
  "tests/e2e/scripts/start-dev-stack.mjs",
  "tests/vitest-state.ts",
  ".github/scripts/release-git.sh",
  "vitest.config.ts",
  ".github/workflows/ci.yml",
  ".github/workflows/release.yml",
];
const migrationInputs = [
  "apps/web/public/icon.svg",
  "packages/gateway-rust/src/lib.rs",
  "tests/contract/tests/migration_boundaries.rs",
  "tests/contract/drivers/active-stream.ts",
];
const unrelated = [
  "README.md",
  "docs/vision.md",
  "apps/web/src/index.css",
  "apps/mobile/App.tsx",
  "tests/e2e/manager-pages.spec.ts",
];
const workflows = {
  contract: [
    ...componentInputs,
    ...migrationInputs,
    ".github/actions/contract-setup/action.yml",
    "tests/e2e/scripts/run-isolated.mjs",
    "tests/fixtures/local-deploy-digest.json",
    "tests/source-review/Cargo.toml",
    "docker/Dockerfile.sandbox",
  ],
  "gateway-migration-contracts": migrationInputs,
  "rust-component-baseline": componentInputs,
};

for (const [name, inputs] of Object.entries(workflows)) {
  test(`${name} runs for its inputs and skips unrelated pushes and pull requests`, () => {
    const file = `.github/workflows/${name}.yml`;
    const { on } = parse(readFileSync(new URL(`../../${file}`, import.meta.url), "utf8"));
    assert.ok(Object.hasOwn(on, "workflow_dispatch"));
    assert.deepEqual(on.pull_request, on.push);
    assert.deepEqual(on.push.branches, ["main"]);
    const triggers = path => on.push.paths.some(pattern => posix.matchesGlob(path, pattern));
    for (const path of [file, ...sharedInputs, ...inputs]) {
      assert.ok(triggers(path), `missing workflow input ${path}`);
    }
    for (const path of unrelated) {
      assert.ok(!triggers(path), `unrelated workflow input ${path}`);
    }
  });
}
