## Why

Chat usage can fail when a device clock leads the gateway. On phones the filters and repeated timestamps also consume most of the dialog before the graph appears.

## What Changes

- Use the existing gateway periods for rolling ranges and recover from transient errors.
- Put an interactive shadcn chart and token totals first. Keep exact UTC dates, provider and model filtering, counts and costs available.

## Impact

Changes the web Usage dialog and its fixture tests. Adds Recharts to the web package. No API or storage changes.
