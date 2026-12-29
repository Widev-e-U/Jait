## Decisions

Use the scoped graph reader and the existing Floorplan tool cancellation path. Match the reference selection rule: include a file when it or an attached route is marked auto or review. Group by node and count its files and routes. Offer a bounded file-count option and a mode that includes already-described files. Keep output within the query response budget, with an explicit summary when a graph or worksheet list exceeds the supported bound.

The preview reads only the graph. Use node IDs and filenames solely as display data. Do not construct output paths from them or open source files. Keep the existing standalone command for worksheet generation.

Use the saved socket-isolated bundled reports to check inclusion, file counts, route counts and grouping. Verify that the managed preview leaves preexisting worksheet and description files untouched.
