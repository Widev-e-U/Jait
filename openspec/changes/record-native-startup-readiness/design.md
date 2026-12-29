## Context

The TypeScript shim installs Web Crypto on a Node global when absent. The native token helpers use Rust libraries directly.

## Decisions

Check both reference branches in separate isolated Node processes. Run the existing native contract in a separate isolated executable before gateway or Tokio initialization. Use partial status because the tests establish startup readiness and exercise different runtime mechanisms.
