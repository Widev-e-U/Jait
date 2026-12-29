## Why

Refreshing a saved Floorplan blueprint through the gateway replaces it with a map of the current code. The bundled Floorplan refresh command redraws the blueprint from the saved plan and preserves the existing map if the plan is invalid.

## What changes

- Refresh an existing blueprint from the project's saved plan.
- Preserve the existing cached scan and rendered map when the plan cannot be read or validated.
- Keep the ordinary source scan and the existing authenticated refresh response and notifications.
