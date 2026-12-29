# Native request usage verification

Strict OpenSpec validation passed before the source edit in execution `44f5834c-b471-4d4f-bfa5-4b4ab307e058`. Formatting, whitespace and strict validation passed after the edit in execution `84039858-569b-4be8-87ae-b8f47d51ff46`.

Direct inspection confirmed that the native model labels the existing estimate after its last request sizing pass and before the provider transport. The usage aggregator still accepts only measured input and output totals and adds `costStatus: "unknown"` without adding an amount or changing the existing `cost` field. Case handling for absent provider reports and owner-scoped trace retrieval uses the existing paths. The usage history reader still requires a valid currency, basis and amount before adding any monetary total.

The first batch ran in execution `59102c11-d3ac-477e-be97-1994b484755a` on terminal `term-01a2be0f-4319-7a5d-9932-0dbc67e0219d`. Aggregation, history import and resize passed. The mounted test reached foreign denial after passing the estimate, measured totals, missing report and trace opt-in assertions. Its exact denied response assertion omitted the existing Chat navigation link. The actual result contained the chat identifier, `found: false` and that link.

The corrected assertion requires those exact fields and no message or usage data. The combined rerun is execution `a66fe3d9-cdc8-45bf-902b-292558984ae0` on the same terminal. It passed all ten checks, including the mounted foreign-owner denial and the usage aggregation, history import and resize checks.
