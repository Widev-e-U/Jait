## Approach
Seed twelve outcomes in insertion order after profile creation and a newer record from the second account for the same agent. Store a conflicting history in the profile. Check the exact ten owner outcomes and keep the foreign list empty. Use the existing isolated binary and an in-memory Fastify replay.

## Risks
Startup activity could change ordering. Create the profile after startup and seed in one transaction. Withhold credit on any mismatch or source drift.
