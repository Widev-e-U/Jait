## Decisions
Use the existing `browser.type` tool with a write-only `password` argument. A call supplies exactly one of `text` and `password`. Use a direct tool call so a script or workflow does not contain the credential. Check the target before and after focus so a changed or ambiguous field cannot receive the password. Ordinary typing still excludes password and file inputs. A password field by itself does not request handoff.

Check the site, account, purpose and potential harm before using a supplied password. Pause for clarification if needed. Keep handoff for private entry and challenges. Filling a field grants no additional authority to submit a form or take other actions.

The bundled model prompts are a generated reference. Adapt their login guidance when composing live chat instructions. Describe direct password entry only when the session can use `browser.type`. Keep user and project instructions intact.

## Risks
Passwords supplied in chat can remain in history. Do not echo them in responses, browser snapshots or form review. Mask the password in the gateway’s approval previews, tool events, direct tool history and audits. Pass the original value only to the executor. Keep existing browser control, secret-safe session and consent checks.
