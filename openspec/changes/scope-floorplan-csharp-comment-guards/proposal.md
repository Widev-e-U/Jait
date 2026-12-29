## Why

Floorplan can report a C# endpoint as protected when the only authentication check on its declaration line appears in a comment. This can leave the endpoint out of the sign-in findings.

## What changes

For managed Rust Floorplan builds and source-backed refreshes, verify inline findings for uniquely matched, single-line ASP.NET method-group routes. If the declaration has no inline logic and the checked text appears in a trailing comment, remove the inline finding from the builder input so normal authorization assessment can continue.

## Impact

Preserve explicit authorization, caller checks discovered in the handler, other route forms and findings with ambiguous or stale source. Keep the saved scan and authored source intact.
