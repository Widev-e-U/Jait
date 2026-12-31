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

## Device message delivery

The sender and receiver in the existing messenger transport must use matching inputs for a message addressed to either a signed one-time key or a device key. Keep the sender, message format and verification checks unchanged. Exercise the existing in-memory store and loopback delivery tests with distinct fixture devices. No live accounts are needed.

The [Matrix session formats](https://spec.matrix.org/latest/olm-megolm/megolm/#data-exchange-formats) distinguish a version 1 backup export from a version 2 signed session. Use the existing SDK export as a fixed interoperability fixture. Send signed sessions for new direct shares. Keep compatibility with the earlier native export tag confined to restored backups. Reject invalid signed data before storing anything.

Use the normal validation plan and its exact passing-case matcher against captured Rust test output. Keep the recorded targets stable. Restore the two test locations to the paths required by the ledger, without changing their assertions or any coverage records.

An interactive Bash child with a controlling terminal may suspend the entire background test group. Start only the prompt-hook test child in its own session. The real terminal service is unchanged.

Share a real room key before the first event, in the same order used by the sender. [Matrix exports](https://spec.matrix.org/latest/client-server-api/#key-exports) carry a map of string public keys. Keep signatures separate from those values, preserve original sender metadata when forwarding and keep the Olm envelope and verification rules unchanged.

The browser bridge sends one ready event before responses. Assert the event and the complete sequence of replies. Preserve the method text when reporting an unknown method, and reserve error normalization for handler exceptions.

Keep strict native lint checks enabled. Use a single private type alias for the existing Messenger key tuple. Preserve its layout, field order and behavior.
