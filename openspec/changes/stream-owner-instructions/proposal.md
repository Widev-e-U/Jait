## Why

Loading a large owner instruction file allocates space for every byte and then for every UTF-16 unit. The prompt only uses the first 12,000 units of trimmed text.

## What Changes

Stream the existing file into bounded storage. Preserve the JavaScript output and keep the existing access decisions, path selection and read failure handling.

## Impact

Only the Rust global instruction loader changes. No change to client contracts, prompt prose, permission checks or deployment is intended.
