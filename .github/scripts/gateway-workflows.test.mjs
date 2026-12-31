import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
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

function workflow(name) {
  return parse(readFileSync(new URL(`../workflows/${name}.yml`, import.meta.url), "utf8"));
}

function step(job, command) {
  const match = job.steps.find(item => item.run?.includes(command));
  assert.ok(match, `missing workflow command ${command}`);
  return match;
}

test("CI runs the clients and native browser, then builds Rust before web smoke tests", () => {
  const job = workflow("ci").jobs["lint-typecheck-test"];
  const commands = job.steps.map(item => item.run);
  assert.ok(commands.includes("bun run test"));
  for (const command of ["run.mjs test --lib", "bun run test:tools:browser"]) {
    assert.equal(step(job, command).if, undefined);
  }
  assert.ok(job.steps.indexOf(step(job, "run.mjs build --bin jait-gateway"))
    < job.steps.indexOf(step(job, "bun run test:smoke")));
  const { scripts } = JSON.parse(readFileSync(new URL("../../package.json", import.meta.url), "utf8"));
  assert.equal(scripts["test:tools:browser"], "node packages/gateway-rust/tooling/test-browser.mjs");
});

test("automatic contracts retain native checks and keep reference evidence manual", () => {
  const { on, jobs } = workflow("contract");
  assert.equal(on.workflow_dispatch.inputs.compare_reference.default, false);
  const manual = "github.event_name == 'workflow_dispatch' && inputs.compare_reference";
  const native = jobs["native-lane"];
  assert.equal(step(native, "test:gateway:rust --native-only").if,
    "github.event_name != 'workflow_dispatch' || !inputs.compare_reference");
  assert.equal(native.steps.find(item => item.run === "bun run test:gateway:rust")?.if, manual);
  const suite = jobs["contract-suite"];
  for (const command of ["capture-interfaces.mjs --check", "run.mjs interfaces", "--test tail_stream_cleanup", "--test gateway_updates"]) {
    assert.equal(step(suite, command).if, undefined);
  }
  for (const command of ["node --test tests/contract/tooling/source-review-node.test.mjs", "--test active_stream", "bun run test:contract:internal"]) {
    assert.equal(step(suite, command).if, manual);
  }
  assert.equal(suite.steps.find(item => item.run === "bun run test:contract")?.if, manual);
  for (const name of ["source-review", "translated", "contract-audit"]) assert.equal(jobs[name].if, manual);
});

test("native session checks and saved baseline protections run without a reference measurement", () => {
  const migration = workflow("gateway-migration-contracts");
  assert.equal(migration.on.workflow_dispatch.inputs.backend.default, "rust");
  const job = migration.jobs.contracts;
  for (const command of ["--test migration_76_77", "--test binary_chat_session_routes", "--test binary_node_credentials"]) {
    assert.equal(step(job, command).if, undefined);
  }
  assert.equal(step(job, "test:gateway:migration --backend").if, "github.event_name == 'workflow_dispatch'");
  const baseline = workflow("rust-component-baseline");
  assert.equal(baseline.on.workflow_dispatch.inputs.measure_reference.default, false);
  const coverage = baseline.jobs["component-baseline"];
  assert.equal(step(coverage, "component-coverage-gate.mjs compare").if, undefined);
  assert.equal(step(coverage, "component-coverage-run.mjs").if, "github.event_name == 'workflow_dispatch' && inputs.measure_reference");
});

test("the default client suite collects each active workspace and excludes the retired gateway", () => {
  const files = execFileSync(process.execPath, ["node_modules/vitest/vitest.mjs", "list", "--filesOnly"], {
    cwd: new URL("../../", import.meta.url),
    encoding: "utf8",
    timeout: 30_000,
  }).replaceAll("\\", "/").split(/\r?\n/);
  assert.ok(!files.some(file => file.includes("packages/gateway/")));
  for (const workspace of ["apps/web", "packages/api-client", "packages/cli", "packages/screen-share", "packages/shared"]) {
    assert.ok(files.some(file => file.includes(`${workspace}/src/`)), `missing client tests in ${workspace}`);
  }
});
