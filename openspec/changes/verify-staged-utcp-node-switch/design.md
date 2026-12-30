## Approach

Hold the document lock until an approved request queues. Change only the stored session metadata, keeping the same owner and active chat. Verify that validation rejects the candidate after admission and leaves the document unchanged. Use the existing successful local control and isolated public denial test.

## Risks

A failed setup could mask an early rejection. Assert admission to the lock before checking validation and confirm the session update affected one row.
