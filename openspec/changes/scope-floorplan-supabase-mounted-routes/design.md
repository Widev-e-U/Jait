## Context

The source row for `scripts/lib/supabase-functions.mjs` is untranslated. The bundled helper already identifies the function entry and prefixes matching routes. The graph builder uses route records alongside a separate set of inferred calls indexed back into those routes.

The pinned offline fixture reproduced two out-of-mount declarations and two inferred calls attributed to the `notify` function. One declaration uses the sibling function's name as a path. A private alternate scan preserved the two mounted `notify` routes, the direct `heartbeat` and `notify-preview` functions, and an independent `/healthz` endpoint. Valid call sites still resolved to their original route and source line. The file, node and screen records matched the baseline. Canonical project inputs remained byte-for-byte identical.

- Reference result: `.jait/artifacts/gateway-rust/floorplan-supabase-mounted-path-reference-HD6b9F.json`
- Fixture: `.jait/artifacts/gateway-rust/floorplan-supabase-mounted-path-reference-yeXr0T.mjs`
- Tracked terminal execution: `d4640bef-75a7-4c6d-bbdd-d26cba01a2ba`
- The result has companion input and output SHA-256 receipts.

## Goals

- Correct the graph projection only for exact, scanned Supabase entry files with affirmative mounted-route evidence.
- Keep a project's canonical scan and authored files intact and preserve valid inferred call references after route indexes shift.
- Reuse the scoped, size-bounded private scan input already used by the bundled builder.

## Decisions

1. Recognize the bundled helper's exact entry shape under `supabase/functions/<name>/index.<extension>`, including its supported extensions and name characters. Require a same-file scanner route at `/functions/v1/<name>` or below it at a segment boundary. A synthetic `supabase-edge` direct fallback or evidence from a sibling does not establish a mounted router.
2. Apply the correction to route records from that same entry file. Retain the mounted path and descendants. Leave route observations from imported or neighboring files outside the affected set. Preserve the existing order and data for surviving route records.
3. Filter only scanner-derived HTTP calls that identify an omitted route by target file, method, route path and, when available, the route's source line. Preserve calls with an equivalent surviving route. When the metadata cannot establish whether a call targets a candidate, preserve the affected observations together. The builder resolves indexes from the corrected pair of route and call lists. The existing handling of stale authored route references applies.
4. Compose the transform with existing private scan corrections on the same scan object. Reuse the bundled-helper check and the original fallback for unsupported, unsafe or unavailable inputs. The canonical scan, architecture, descriptions, custom flows, and recent-work definitions stay on their existing paths.

## Scope

This proposal covers the projection used by managed Linux builds and source-backed refreshes. The scan endpoint, bundled TypeScript output, standalone CLI, blueprint processing, route matching heuristics, generated health policy, and public interfaces stay outside the implementation scope. No server, edge function or application under review is started by the fixture.
