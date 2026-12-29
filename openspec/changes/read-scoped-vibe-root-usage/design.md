## Design

Use the verified directory handle for the provider account home. Open the default root journal beneath that handle with the existing scoped file reader. Validate the ACP session ID before opening its directory. Read only new bytes in bounded, regular, single-link JSONL files. Skip linked files, incomplete lines, duplicate action IDs and invalid counters. If the root changes identity, omit fallback usage.

Snapshot file positions before the prompt. After settlement, use the existing ACP token parser and preserve valid prompt usage, including zero counts. Run journal work in a bounded blocking lane. Keep child journals, custom paths and accounts without a verified Linux home outside this slice.
