## Transaction

Use the existing profile store for both entry points. Check the authenticated owner's profile in the transaction and apply its existing deletion and detachment operations. Before committing, confirm that the removed profile ID is absent and that owner-scoped direct reports and Threads no longer reference it. Return a private failure if the transaction cannot confirm the outcome. Keep ownership predicates on all writes and use the existing missing-profile response when there is no owned target.

## Verification

Run the normal authenticated route and mounted profile tool with a retained row, a retained owner-scoped reference, a foreign caller, and a successful retry. Check the profile, related links, unaffected owner records and the lifecycle notification after the actual transaction.
