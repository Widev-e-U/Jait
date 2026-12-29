## Entry point

Run `jait-gateway --offline-npm-inventory /absolute/package/directory` locally.
The command prints the selected lockfile and direct dependency rows as JSON to
standard output. It does not initialize gateway state or invoke package managers.
Workspace discovery, Bun and non-npm manifests, and online signals remain in
the shared skill.

## File selection

Use the caller's explicit package directory as the directory anchor. Open fixed
filenames through the existing Linux scoped regular-file reader. Prefer a sibling
`npm-shrinkwrap.json` over `package-lock.json`. A genuinely absent shrinkwrap permits
fallback. Unsafe or malformed inputs fail before printing a report. Bound each
input to 4 MiB. Resolve direct dependency entries against the selected npm lock,
including the legacy top-level dependency table.
