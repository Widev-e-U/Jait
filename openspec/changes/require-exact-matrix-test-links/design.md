## Context

The inventory supplies one file and test pair per line to the matrix. A substring can occur in a longer name or in a path. A matching declaration in an unrelated reviewed file does not link that test to the interface.

## Decisions

Match one complete inventory entry against the reviewed path and declaration. Preserve support for multiple links and nested Rust modules. Keep the existing source, comparison, fingerprint and private-event checks. Do not infer successful execution from a matched link.

## Verification

Reproduce the false positives on the original map. Verify exact links and both private exclusions, then compare the identities of every green item against fresh review fingerprints. Discard comparisons whose inputs changed during testing.
