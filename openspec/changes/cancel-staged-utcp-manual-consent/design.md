## Decisions

Retain the authenticated installation owner and active local chat checks at stage entry and completion. Wait for the individual consent decision and the caller's cancellation token together. Give an observable cancellation priority over a simultaneously ready decision and recheck cancellation after comparing the stored target snapshot and immediately before handing back the in-memory proposal.

Use ConsentManager's existing cancellation claim to remove only the stage's pending request under the queue lock. Finalize the claim off the async worker through the existing consent transition. The queue retains its usual ownership, request identity, decision and expiry rules. If the owner has already decided, preserve that settled decision and discard the canceled candidate.

Keep the test scope in disposable fixtures. Check prompt removal and late approval with the real consent queue, using an in-memory store or the project's fixture storage. Keep the final saved-owner check under the commit lock as a prerequisite for a future writer.
