## Decisions

Send the period alone for rolling ranges, retaining provider and model when selected. Send exact times only for custom ranges and the existing all flag for all time. Scope the last successful response to its query and cancel work on changes. Retry a transient failure once before offering manual recovery.

Use a responsive shadcn chart with stacked reported and estimated tokens. Keep the table as an equivalent way to inspect exact values. Put the time span beside the total and secondary filters below the plot. Preserve the existing dialog and shared controls.

## Trade-offs

Load the chart library on demand to avoid adding it to initial chat rendering. Validate changes against the isolated web fixture with sample history. No private chat data is needed.
