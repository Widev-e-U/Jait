## Decision

Use the existing bounded JSON body parser and check the original JSON for repeated credential fields before handing the decoded body to password verification. Check only the top-level login fields so unrelated metadata and other routes follow their existing contracts.
