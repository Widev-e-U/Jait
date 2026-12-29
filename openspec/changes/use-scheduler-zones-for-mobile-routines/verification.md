# Mobile routine verification

## Initial gateway run

Execution `3eaf6980-c427-4008-968f-b1d9d390293f` on `term-01a2c1c6-072b-7dc8-9580-753a0b31b06d` failed overall. The [runner log](../../../.jait/artifacts/bible-outlook-01a2bd25/outlook7.log) matched 101 selected inputs before and after the run against manifest `b4a3a47b7afcafe23711b731a163461dc496d240c009540a638d24f066073033`. Inspection `deea3feb-98c0-4b42-bbf1-6fb1d655fa85` compared every named result and exit code with its individual log. The [report](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/report.json) records 31 passes. The [mobile case](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/012-binary_mobile_routes.log) returned 400 for Europe/Berlin at creation. None of its later assertions counted. This run predates the saved-agent, routine and concurrent queue and loop changes. It provides no migration approval.

## Implementation and inspection

Inspections `93d503d5-d31c-454d-ac36-cd5949422b4b` and `0c0034b5-9750-4721-b311-73fa534f6492` identified a system-only zone lookup and the bundled scheduler resolver. Execution `01dc758d-f555-4333-ba1f-95ad45aef728` passed [strict validation](../../../.jait/artifacts/bible-zones-01a2bd25/strict.log) first. Execution `1a1b4505-a59b-4bf1-969a-1bf5a52eb6da` checked the [six inputs](../../../.jait/artifacts/bible-zones-01a2bd25/before.sha256) and applied the [route and fixture changes](../../../.jait/artifacts/bible-zones-01a2bd25/zones.patch). Its broader comparison found a concurrent change to loop progress storage. Inspections `10e1d25a-d205-4eb0-9d6f-3ff3a727c635` and `0e48daf0-532e-4d5d-9f95-134d83d06a3e` reviewed that diff. Execution `b1032f6c-5b81-4eae-bc7d-882be6aed86d` verified formatting, both patches in reverse, 79 focused and 122 broader inputs, and 33 named cases.

The [handler](../../../packages/gateway-rust/src/routes/mobile.rs) authenticates before reading jobs and rejects invalid input before the list, update or create calls. Those operations still use the authenticated user. Empty, long and traversal names fail before any filesystem probe. The resolver consults the bundled index after syntax checks and the existing system fallback remains available. No scheduler timing logic changed. The [binary case](../../../packages/gateway-rust/tests/binary_mobile_routes.rs) now reads back the original job after three invalid changes and checks UTC on the successful update.

## First frozen gateway checks

Execution `b2d54e5c-19b1-4600-83c7-d19ea733020e` passed both saved-agent dispatch cases and the mobile time zone unit case in [the frozen library batch](../../../.jait/artifacts/bible-zones-01a2bd25/zones1-library.log), confirmed by inspection `8614de56-a807-4f02-a885-1a88328baa94`. The overall batch failed one [outcome comparison](../align-responsibility-outcome-limits/verification.md), and six live email inputs changed during the run. The later suites did not run. Authenticated checks remain open.
