# Honor Full Access for external requests

## Why

A Full Access chat can interrupt a routine OpenAI search with an approval strip. Skipping the strip still leaves a decision for the agent before it sends information to another service.

## What Changes

Have the agent assess each request first. If it is clearly appropriate and authorized, proceed. When unsure, ask the user in chat whether to send it and wait for agreement. Keep the tool approval flow in Supervised mode and preserve independent safeguards in both modes.

## Impact

Update Rust chat instructions, provider consent handling, the Jait Bible and the action authorization spec. This adds no permission, provider setting or saved approval.
