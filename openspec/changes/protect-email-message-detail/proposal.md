## Why
A cache could retain an email subject or body. The isolated TypeScript message handler omitted cache instructions on eight GET and HEAD requests.

## What Changes
Apply the existing private read policy to individual message responses and errors.

## Impact
Keep authentication, account selection, message decoding, provider restrictions and response formats unchanged.
