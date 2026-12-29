Refresh the embedded Health object only when the export includes Health and the built map has a Health object. Read the selected project's `floorplan/health-dismissed.json` through the existing scoped regular-file reader. Treat a missing, unreadable, unsupported, or invalid list as empty. Exports that omit Health need no dismissal file access.

Use the bundled Health match rule. Match the first record with the issue's ID. A saved severity must still match when present. Remove the trailing line suffix from saved locations and count occurrences by file. Consume one saved occurrence for each current location and allow unused saved occurrences. Line moves and fewer occurrences can stay dismissed. A severity change or an occurrence beyond the saved count for that file makes the issue visible again. Records with no saved severity remain supported.

Keep the issue data and replace the saved dismissal list and its summary in the shared copy. Drop private `reason` fields and omit `dismissed` when the current list is empty. Continue serializing with the existing script escaping and export content security policy. The export only reads its inputs.

Use the saved offline TypeScript gateway comparison for the stale export and the bundled Health helper for the expected counts. Exercise the authenticated Rust route with the isolated gateway binary and an offline project fixture.
