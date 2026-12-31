## ADDED Requirements

### Requirement: Decoupled PTY holder processes survive gateway restarts

Local terminals managed through the PTY holder runtime SHALL execute inside detached user-owned holder processes communicating over private sockets verified by OS peer credentials, so gateway restarts and redeploys preserve running shells and output buffers.

#### Scenario: Gateway disconnects and reconnects to a live holder

- **WHEN** a terminal is spawned via `PtyHolder`, the gateway client disconnects, and a new client reconnects to the holder socket
- **THEN** the underlying shell process stays alive with its original PID, retained output offsets remain continuous, and new input/output flows normally
- **AND** connections from a different OS user are rejected via `SO_PEERCRED`

#### Scenario: Kept terminal authenticates OSC 7577 resume metadata

- **WHEN** a program inside a `--keep` terminal emits an OSC 7577 sequence signed with that terminal's `OSC7577_TOKEN`
- **THEN** the holder verifies the SHA-256 MAC and timestamp window and records the resume argv and cwd
- **AND** unsigned or forged OSC 7577 sequences are ignored

### Requirement: Multi-viewer terminal size arbitration, automatic input, and credit flow control

The gateway WebSocket terminal hub SHALL arbitrate PTY sizing across multiple viewers, tag automatic terminal query replies without claiming user control, and bound per-viewer delivery with credit flow control without stalling fast viewers.

#### Scenario: Two viewers attach to the same terminal

- **WHEN** viewer A and viewer B both subscribe to a terminal and viewer A holds `SIZE_CONTROL`
- **THEN** a `terminal.resize` from viewer B or an `observeOnly` viewer records viewer B's preferred dimensions without resizing the PTY
- **AND** when viewer B sends human `terminal.input` or viewer A disconnects, `SIZE_CONTROL` transfers to viewer B and applies viewer B's size

#### Scenario: Terminal sends an automatic query reply

- **WHEN** a client sends `terminal.input` with `automatic: true`
- **THEN** the gateway writes the bytes to the PTY without transferring `SIZE_CONTROL` to that client

#### Scenario: Slow viewer exhausts its credit window

- **WHEN** a flow-controlled viewer stops replenishing `terminal.credit` while a fast viewer stays active
- **THEN** live chunks continue unimpeded to the fast viewer while pausing for the slow viewer
- **AND** when the slow viewer sends `terminal.credit`, it receives a catch-up chunk marked `resynced: true`
