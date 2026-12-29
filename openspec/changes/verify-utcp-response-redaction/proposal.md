## Why

Removing an echoed vault credential can join adjacent text into a new occurrence of that credential. A response should only be returned after the redaction has been checked.

## What Changes

Check each rewritten JSON string before returning a vault-backed UTCP response. Withhold an unsafe response through the existing redaction failure path.
