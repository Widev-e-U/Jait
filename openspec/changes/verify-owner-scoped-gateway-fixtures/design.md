## Context

The previous binary run saw two owned node accounts after creation, one saved backend for the second user and an unknown-request response for a nonexistent prompt.

## Decisions

Check exact account identifiers, counts and node labels for each caller. Never filter the response to hide unexpected accounts. Require the initial one-profile check on both callers. Check the second user's own Ollama profile without refreshing the network, clear that user's cookie through the authenticated route and retain the original empty list assertion on a forced refresh. Exercise missing and foreign prompts using the same body, then verify the owner receives the required-value error on an existing request. Keep the pending prompt, success, cancellation and repeated submission checks.

## Risks

A broad count or status range could hide a cross-owner leak. Require exact results and error messages. Distinguish a missing prompt from an empty answer. Recheck every affected matrix review before granting any credit.
