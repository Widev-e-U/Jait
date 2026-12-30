## Decision
Reuse the private history response after the stored owner lookup. Keep the temporary branch separate. Exercise held and ready queue entries in the existing isolated fixture.
## Risks and rollback
Polling must always read fresh state. Reverting the header helper restores the previous behavior without changing stored data.
