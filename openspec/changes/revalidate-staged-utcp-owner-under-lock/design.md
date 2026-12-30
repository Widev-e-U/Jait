## Decisions

Carry the authenticated caller, exact manual proposal and prior target as one private value tied to the settled one-time consent. Reuse the bounded scoped UTCP reader and existing unique-row ownership checks.

Reuse scoped directory handles to identify the state document across aliases and keep its reads anchored. Share an async lock per directory identity within the managed gateway process. Acquire it with a cancellation-aware wait, then confirm the current directory still matches the staged handle. Check cancellation after acquisition, recheck the caller and active local chat, and compare the current target with the approved snapshot. Keep the guard attached to a valid candidate for any subsequent publication boundary. Preserve unrelated rows.

Exercise stored manual ownership transfer, loss of gateway ownership with the same active chat, target changes, creation conflicts and cancellation with deterministic barriers around the lock. Keep the fixture local and keep the public writer unmounted. Any later publisher needs a final scoped identity, revision and cancellation check immediately before publication.

Hold the document lock until the approved candidate is waiting. Transfer only the active chat to the second fixture user. Check the original gateway owner and the new chat owner independently before releasing the lock.
