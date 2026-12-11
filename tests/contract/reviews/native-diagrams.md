# Native path guards and the diagram tool

References: security/path-guard.ts and tools/diagram-tools.ts.
Target: gateway_rust_diagrams. Three tests compare real TypeScript modules with
the native implementations.

Path checks cover POSIX normalization, absolute/relative paths, traversal,
null-byte/error precedence, global/custom denials and case comparisons, the
reference's ..-prefix rejection, root access, final internal/external/dangling
and cyclic symlinks, absent files and disabled checks. Linux is the tested
platform. Like the reference, this is a lexical guard with an optional final
entry symlink check; parent symlinks are not traversed by that optional check.
This work preserves policy and does not expand authorization.

The diagram contract compares metadata byte for byte with the reference
`createDiagramTool()`, exact results and messages, UTF-16 limits (20,000
diagram units and 200 title units), invalid/null/missing input, Unicode
trimming and the default title.

Architecture retirement: the upstream deleted `routes/architecture.ts`,
`services/architecture-diagrams.ts` and `tools/architecture-tools.ts`, replacing
the page with floor plans, while keeping `tools/diagram-tools.ts` as a pure
`diagram.render` tool and keeping the `architecture_diagrams` table and the
`architecture.render-result` WebSocket handler. The native side now matches:
the HTTP route, its service and the architecture tool set are gone, and
`tools::diagrams` serves only `diagram.render`. Storage and UI-command
assertions left with the deleted reference modules; the surviving surface has
no store, session targeting or websocket sink to assert. Evidence:
.jait/artifacts/provider-parity/architecture-retirement.md.
