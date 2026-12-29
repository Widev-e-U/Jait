## Decisions

Require a directly attributed Serverless row with its config and handler name intact. Match source bytes to the bundled scan's identifier using scoped, bounded reads.

Recognize a narrow static module form. If the file contains a matching local function and has a clearly attributable explicit export list, omit the direct route only when the handler is absent from that list. Preserve rows when export syntax, a wrapper, an inferred link or the source snapshot is ambiguous. Carry the correction in the existing private scan input without rewriting the canonical scan or authored files.

The bundled scanner rewrites barrel re-exports to the target file and can use line 1 when the target is missing from the scanned symbol table. The scan records byte counts and content identifiers for handler code, and currently records only a byte count for Serverless YAML. The route's existing file, line, handler and config fields do not establish direct attribution.

Require provenance supplied by the known bundled scanner for the specific route. Bind the original configured handler before resolution to the direct target, and bind the actual bytes read for the configuration to the exact snapshot read by the managed gateway. If a configuration does not carry this provenance, the gateway keeps the original route. Matching identity uses bounded, locally scoped reads. Keep re-exported, wrapped, substituted or included handlers out of the verified direct subset.

Inspect the full supported module with the existing bounded JavaScript tokenizer. Treat local names and externally visible aliases as evidence to preserve the route. Refuse ambiguous declarations and module modes. Attribute an inferred link only by an exact unique route key and line. Keep prior scan fields and standalone output behavior compatible.

The managed Linux scanner requests provenance through an optional argument after checking the bundled scanner and Serverless helper. Standalone callers and custom skills retain their existing invocation and output. Record only the direct route identity and content fingerprints for the configuration and the selected module. Exclude included or interpolated configuration, re-exports, wrappers, and duplicate routes from this evidence. Builds check both fingerprints through the existing scoped file reader and filter only a unique route and its exact inferred links in the private scan. Older caches retain their routes until a new scan supplies evidence.

The isolated binary runner mounts the checked skill fixture at the repository-relative location expected by compiled Floorplan tests and points the explicit fixture override to that same location. This keeps both styles of asset lookup on the single frozen read-only fixture without exposing the checkout. Tests that clear the gateway child's environment pass the runner's absolute Node path explicitly, so the child can start Node without an inherited search path.
