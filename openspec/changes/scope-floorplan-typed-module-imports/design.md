## Decisions

Use the existing private build scan and the bundled scanner, extractor, resolver and Nuxt implementation checks. Limit the correction to a plain .mts or .cts file whose only import is a simple static named import of a sibling .mjs or .cjs file. Match a single recorded edge to the generic .ts sibling by its exact name. The matching .mts or .cts sibling must be a separate scanned code file.

Verify the importer, generic target and matching typed target with bounded project-scoped reads. The exact runtime file must be absent in the scan and on disk. Leave ambiguous edges, unrecognized syntax and stale records as recorded by the bundled scanner. Missing typed siblings keep the existing result.

Change the destination in the private builder input. The canonical scan, standalone commands and authored files remain available for other consumers.
