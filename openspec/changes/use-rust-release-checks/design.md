## Context

Android release builds take their version from the gateway package. The release script validates changes before editing the package versions. The gateway implementation under test is now Rust.

## Decisions

Use the repository Rust runner and its compile queue. Keep Vitest for clients and shared workspaces, excluding the retired gateway. Run browser checks against an ephemeral local fixture in a new browser profile. Require a passing test result even if the test selector changes. Reuse installed dependencies. Keep browser and native checks fresh whenever host inputs are outside the evidence fingerprint.

## Risks

A broad test glob or a legacy browser command can bring back the retired suite. Test the selected commands and their failure behavior. Keep the release process separate from deployment and historical migration evidence.

## Historical comparisons

The old gateway is a reference for migration reports, not a prerequisite for a routine release. Preserve the reference workflows and their original assertions on manual dispatch. For automatic checks, retain the native validation plan, including its required test names, and record those results separately so they cannot claim parity. Run native migration and session checks on the active implementation. Continue checking the committed component baseline against the base branch.

## Comparisons inside Rust tests

Some Rust test functions start Bun or Node to obtain live answers from the retired gateway. Opt those comparisons into a Cargo feature for manual runs. Keep ordinary Rust cases in the same modules active and use a native duplicate-event expectation in the shared agent fixture. The explicit comparison still checks both implementations. Keep the existing browser integration test separate because it needs a real executable.

## Native regressions

Reproduce each failing native case independently of the retired comparison drivers. Match status output and remote device selection to their documented contracts. Keep test accounts, folders, simulated providers and transport responses isolated. Assert private sessions are excluded and cancelled destructive operations leave the simulated system alone. Do not repair a fixture by granting more access in production.
