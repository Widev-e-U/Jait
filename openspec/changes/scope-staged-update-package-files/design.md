## Design

Use the existing directory-anchored file reader to open the Linux candidate directory and inspect relative paths beneath its descriptor. Retain the package identity checks and two MiB limit on manifest reads. Required entry checks open regular files without reading their content.

## Offline route verification

The isolated update route test mounts its two fixed command fixtures read-only.
The stage and receipt remain on the existing private, non-executable writable
mount. The frozen manifest includes both command fixtures, and the runner checks
the copied bytes against it before attaching the mounts to the exact update test.
