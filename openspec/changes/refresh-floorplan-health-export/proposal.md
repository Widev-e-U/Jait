## Why

An exported Floorplan can keep showing the Health dismissals and counts from the last map build after the saved list has changed. A dismissal reason is a private note that should stay with the local project.

## What changes

- Refresh the Health dismissals and counts in the shared HTML using the selected project's current saved list.
- Apply the Floorplan match rules for severity and the number of findings in each file.
- Omit private dismissal reasons from the shared copy and keep the exported page offline.
