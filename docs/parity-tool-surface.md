# Tool surface parity: Rust gateway vs TypeScript reference

This document tracks differences between the tool declarations embedded in the
Rust gateway (`packages/gateway-rust/src/tools/*.json`) and the live reference
declarations in `packages/gateway/src/tools/*.ts`.

It is a gap register, not a completion claim. Each entry names the evidence that
found it and the work needed to close it.

## Method

`packages/gateway-rust/tooling/extract-tool-metadata.mjs` imports one reference
tools module and invokes its factory with inert proxies, so the returned
`ToolDefinition` objects can be read without touching a database or network
transport. Comparing those definitions against the embedded Rust declarations
yields a per-key diff.

The sweep that produced the results below compares each embedded declaration to
its reference counterpart on `description`, `tier`, `category`, `risk`,
`defaultConsentLevel`, `discovery`, `displayName` and `parameters`.

Reference modules are matched to tools by the `name: '<tool>.<action>'` literal
in the TypeScript source. A broader match that also accepted any quoted
occurrence of a tool name was tried and rejected: it let modules that merely
mention a tool claim it before the module that declares it, which silently
dropped 46 tools from the comparison. The strict match is the measurement of
record.

Current measurement (2025-01 revision `e82e0afc7` and later):

| Measure | Count |
| --- | --- |
| Embedded declarations in Rust | 96 |
| Compared against a reference declaration | 90 |
| Identical on every compared key | 82 |
| Differing | 8 |

## Differing declarations

### `loop.goal` — missing `maxTurns` and `steering`

The reference accepts a turn budget (`maxTurns`) and a steering mode
(`steering: off | review`). `services/chat_loops.rs` implements neither: there is
no turn budget field and no review-mode insertion point. The Rust declaration
deliberately does not advertise these parameters, so clients receive an honest
schema instead of a promise the gateway cannot keep.

Closing this needs runtime work, not metadata: a persisted turn budget that
pauses the loop when spent, and the review steering path.

### `project.create`, `project.move`, `project.transfer`, `project.assign_repository`

The reference project tools were redesigned and the Rust copies still declare
the earlier shape. The differences are behavioural, not cosmetic:

| Tool | Reference | Rust |
| --- | --- | --- |
| `project.create` | `assignRepository`, detects a repository from the project root | older `nodeId` / `parentId` / `instructions` shape |
| `project.move` | `nodeId`, `rootPath` — repoints node and folder, risk `medium`, consent `once` | `parentId`, `title` — reparenting only, risk `write` |
| `project.transfer` | copies files to a connected node over SCP, verifies the destination, then retargets: `sshHost`, `sshPort`, `sshUser`, `rootPath`, risk `high`, consent `always`, plus an alias/capability `discovery` block | `targetRootPath`, risk `write`, no discovery block |
| `project.assign_repository` | `repoId`, `projectRoot`; detects or creates a repository when `repoId` is omitted | `repositoryId` only, and requires an explicit id |

All four also lack `tier` and `category`, and carry different `risk` /
`defaultConsentLevel` values. Because these differ on risk and consent level,
they are security-relevant: aligning the declarations without aligning the
implementations would either over- or under-state the consent a client shows.

### `screen.share` — missing device control

The reference tool can control a remote device: `observe`, `move`, `click`
(with `button`, `clicks`), `type` (`text`), `key` (`combo`), `scroll`
(`direction`, `amount`), plus `x`, `y`, `includeScreenshot` and `waitAfterMs`.
The Rust declaration offers viewing and session management only.

Adding the parameters without the input-injection path would be a false
advertisement, so this is implementation work.

## Declarations with no reference match

Six embedded declarations have no `name: '<tool>'` literal in the reference
tree: `agent.message`, `agent.spawn`, `chat.traces`, `loop.pause`,
`project.list`, `session.search`.

Two explanations are possible and they were not yet separated by inspection:
the reference may declare them through a computed name, or the Rust gateway may
expose a tool the reference does not have. `loop.pause` is the case worth
checking first, because an extra tool is a behavioural difference in the
opposite direction from a missing one.

## Reconciled in this increment

`loop.check`, `loop.status`, `messenger.attachment`, `messenger.messages` and
`messenger.search` now match the reference exactly, and `loop.goal` matches on
every key except the two parameters above. `loop.check` gained
`waitForExecution` and `loop.goal` gained `milestones`, both of which
`services/chat_loops.rs` already parses, so the declarations became accurate
without behaviour changes.

## `project.*`: a policy-vocabulary mismatch, not stale wording

These five declarations were listed as "pre-redesign shape". Reading both sides
shows the mismatch is larger than a schema refresh: the reference carries a
four-field policy vocabulary that the Rust declarations do not use at all.

Reference (`packages/gateway/src/tools/project-tools.ts`):

| Tool | tier | category | risk | defaultConsentLevel |
| --- | --- | --- | --- | --- |
| `project.create` | standard | gateway | low | none |
| `project.assign_repository` | standard | gateway | low | none |
| `project.move` | standard | gateway | medium | once |
| `project.transfer` | standard | gateway | high | always |

Rust (`src/tools/project-tools-metadata.json`) declares
`risk: "read" | "write"` and nothing else — no `tier`, no `category`, no
`defaultConsentLevel`, for all five tools (including `project.list`).

Consequences worth stating plainly:

- The reference gives `project.transfer` the strongest consent level it has
  (`always`), because moving a project to another node is destructive. A client
  that reads the Rust declaration learns no such requirement.
- `risk` values are a different vocabulary (`read`/`write` versus
  `low`/`medium`/`high`), so any client logic that branches on risk levels
  cannot interpret the Rust declarations consistently.
- `tools/registry.rs` derives a missing `risk`/`defaultConsentLevel` from name
  and category (`fn risk`, `fn consent`). With no category and a non-standard
  risk value, the derived consent falls through to the generic branch, which
  does not produce `always` for transfer.

Open question this raise, not answered here: the enforced consent levels live
per tool in `src/runtime/chat_tools.rs`, and a search of that permission table
did not turn up entries for these five tools. Either they are permitted through
another mechanism or the declarations are the only policy in force. This needs
an answer before `project.*` is aligned, because matching the declarations
without knowing the enforcement point could advertise a stricter policy than
the gateway applies.

## Known gap in this register

The comparison covers declaration metadata only. It cannot show whether a
Rust handler implements a declaration's documented semantics — the
`attachmentsOnly` / `eventId` claims were spot-checked in
`src/tools/messenger.rs`, but no systematic handler-versus-description audit
exists yet.
