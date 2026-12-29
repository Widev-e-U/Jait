## Context

The toggle and install handlers share a bounded authenticated parser. Their accepted fields differ.

## Decisions

Check only the decoded enabled field on the toggle route. Ignore nested or unrelated names. Read the complete serialized record after each rejection and exercise the existing disable, invalid string, enable and missing skill cases.

## Risks

Returning a bad request alone does not demonstrate that state stayed intact. Use a last value different from the original in every conflicting case and read back the registry.
