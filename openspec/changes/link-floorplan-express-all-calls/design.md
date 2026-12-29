## Decisions

Use the existing project-scoped source verification and private builder input. Confirm the bundled scanner, route matcher, and extractor before supplementing its HTTP links.

Limit the comparison to a literal root-relative URL in an awaited Fetch statement with a single explicit literal method option. Check that the source still matches the scan and has no competing binding for Fetch. The destination must be one exact recorded `ALL` route whose current source declares it on an Express app created in that file. Keep the existing route's method label and route line. Reuse an existing HTTP link when present, and keep ambiguous destinations and unrecognized forms as the scanner recorded them.

Run the bundled scanner and builder on the isolated catalog fixture to preserve the reference result. Check the managed Linux build and source-backed refresh against the same source, including default Fetch, method-specific routes, stale source, and ambiguity controls.
