## Decisions
Use one dedicated matrix-local snapshot by default for refresh requests. Hold the existing validation lock from source capture through verification. Preserve live and previously frozen modes. Keep independent loops in separate named snapshots. Measure focused edits separately from end-to-end builds before moving production code.
