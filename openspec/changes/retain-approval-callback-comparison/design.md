## Context
The historical key names a socket candidate. The current inventory records the actual internal provider emitter separately.

## Decisions
Add the callback only to the list used for comparisons, in its previous sort position. Preserve the actual socket row if a direct sender appears. Never supply a mapped test for the callback.

## Risks
Duplicating the historical key would make reviews ambiguous. Test both direct and internal delivery, and check that the original inventory remains unchanged.
