## Approach

Recognize only project state reads in the existing dispatcher. Route HEAD through the same checks as GET with no body. Set private, no-store on the resulting response, including early denials. Use decoded query pairs to distinguish a single keys parameter from repeated values. Pass trimmed nonempty comma-separated names to the existing state service. Keep the service responsible for legacy project.ui migration.

## Verification

Seed synthetic state through the existing binary fixture. Request a subset, a missing key and complete state. Check anonymous and other-user denials and empty HEAD bodies. Rerun affected review cases and private exclusions. Rollback restores the original request dispatch without changing stored data.
