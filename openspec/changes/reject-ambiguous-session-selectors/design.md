## Context

The session creation route reads routing fields from a parsed JSON object. The password login route already checks selected fields for duplicates while it reads the source JSON.

## Decisions

Reuse the bounded body parser and allow callers to supply a check for JSON objects. The session creation check reads only the multiplicity of the three routing fields. Existing origin and authentication handling, parser errors, and handling of single fields are preserved.
