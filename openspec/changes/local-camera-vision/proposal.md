# Local camera vision

## Why
Chat lacks consent-bound local camera analysis.

## What Changes
Add discovery, verified setup and bounded ephemeral analysis.

## Impact
Gateway tools, consent and prompts.

The Rust gateway embeds the camera worker and tool definitions. Include both files in the inputs checked by the binary test runner.
