## Decisions

Open the graph and refresh cache through the same scoped project directory. Default an omitted change list to empty and reject malformed fields. Match file and rename destination paths to graph entries using their exact strings and leave unmatched paths without cards.

Cap each file read and keep the JSON reply within the existing query output limit. A missing cache gives an explicit empty result. An unreadable, linked, or invalid cache produces a clear error. Reuse the managed query authorization and cancellation.
