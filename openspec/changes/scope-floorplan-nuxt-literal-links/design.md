## Decisions

Use the existing private build scan on Linux. Match the bundled scanner, extractor, resolver and Nuxt helper bytes. In this scanner chain a plain JavaScript or TypeScript source without any explicit-import marker can contribute an import edge only through Nuxt call inference. Limit filtering to a unique, single-name edge from one exact plain script. Preserve grouped and dynamic edges.

Read the candidate through the existing bounded project-scoped reader. Require its bytes to match the scan fingerprint. The conservative JavaScript tokenizer must find the call-like spelling inside a quoted literal and no corresponding identifier token in code. Use only inputs whose lexical boundaries are understood. An import marker, unsupported syntax, stale source, duplicated record or uncertain link provenance preserves the edge.

Filter the private input consumed by the bundled builder. The canonical scan, authored files, and standalone scanner and builder remain available as before. Refresh uses the same logic after the bundled scan records the current source.
