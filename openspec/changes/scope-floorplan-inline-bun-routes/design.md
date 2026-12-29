## Decisions

Use the existing project-root handle and private scan input. Apply the correction only with the bundled extractor and route-table helper. Bound source reads, reject linked inputs and use literal path keys and declaration lines to correlate with the scan.

A bounded scanner should identify literal Bun.serve calls and only the immediate routes property of each inline argument. Fall back on an indirect argument or property, unsupported syntax, unavailable source, duplicated route provenance, or a call association that cannot be retained or removed unambiguously. Keep real route declarations and caller lines, explicit framework routes and static responses. Keep the existing behavior for false routes and source files without inline Bun.serve configuration.

Match the bundled scan's byte count and existing content identifier before correlating declarations. Suppress only literal keys in unused local config or nested development options when all Bun server arguments in that file are understood. Reject linked source files and preserve rows with overlapping declaration or call provenance.
