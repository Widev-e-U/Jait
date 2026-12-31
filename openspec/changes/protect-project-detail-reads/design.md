## Decision

Match the existing single project segment in the response wrapper so early authentication failures also receive the header. Keep HEAD handling unchanged because dispatching another method to the detail query could trigger remote root resolution.
