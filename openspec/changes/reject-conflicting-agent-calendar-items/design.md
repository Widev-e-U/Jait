## Approach

Compare each eligible calendar item's projected evidence with the earlier projection for the same ID. Identical projections collapse into one item. A conflict uses the existing unavailable snapshot path, which preserves the cursor and withdraws cached evidence.

## Rollback

Remove the duplicate projection check.
