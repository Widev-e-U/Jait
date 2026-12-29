## Decisions

Check for the existing self-check scope key in the pre-update notification query. Key presence covers empty and project scopes and survives renames. Only error status bypasses this exclusion. Keep owner, running state and team delivery checks intact. Filtering before publication also prevents replay on reconnect.
