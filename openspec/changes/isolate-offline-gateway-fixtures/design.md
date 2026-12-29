## Context

The node update test needs a local npm version lookup and the boot service test needs a pinned Graphify version. Each script must still reject unrelated commands. The credential reconnect test already has a mock primary on loopback.

## Decisions

Keep one checked-in script per command. Use the same bytes in ordinary tests and in the matrix. The matrix checks the frozen digest before mounting the file read-only for the exact suite and test. Each test checks the expected contents before passing the fixed path to its child. Keep writable locations non-executable. Retain the local image, no network, cleared child environment and separate temporary directories.

Provide an empty, private test home for credential rotation. Start only the gateway under test and let its existing process guard run. Keep the bootstrap token, reconnect, filesystem, registration and credential mode assertions.

## Risks

Exposing the npm stub in unrelated cases could conceal a regression. Check exact case selection and digest mismatch rejection. A missing or changed script must fail the test. No production code, test thresholds or public mappings change.

## Git and terminal measurements

For the team delivery and outbound file service checks, copy the regular, root-owned and non-group-writable Git executable under the disposable directory. Record its digest separately from Cargo binaries. Include its runtime libraries in discovery and bind the copy read-only at /usr/bin/git for these two cases only. Keep the existing no-network container and temporary filesystems. The test needs the system path because the gateway clears the parent environment.

Read the terminal dimensions with COLUMNS and LINES unset only inside the command substitution. The test still sends the original resize and owner input, requires the exact dimensions and rejects foreign input or output. A probe on the same local image reproduced stale inherited dimensions for two distinct sizes.

## WebSocket streaming

Wait for the subscription acknowledgement before the HTTP request. The mock provider must see file_list in the request before requesting the tool. Ask mode offers it directly in both gateways. Keep the loopback mock, original tool request, stream checks, session deletion and foreign-client exclusion. Leave default-mode tool exposure and consent untouched.
