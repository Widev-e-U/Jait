## Why

Decisions 9 and 12 require retrieval to respect the current source, including corrections and removal. Search reads the live conversation for authorization and content but displays a preview from its full-text index. In an isolated test with an outdated index, both message and Thread searches returned a match for a term absent from the source.

## What Changes

Check that each indexed match still represents the current record before ranking it for the caller. Preserve the existing authorized search behavior for consistent rows. Leave index maintenance, confirmation of deletion, conversation modes and the exact trace API unchanged.
