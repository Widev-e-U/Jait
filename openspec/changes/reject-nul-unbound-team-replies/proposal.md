## Why

An unbound team assignment can receive a completion containing an embedded NUL. The stored reply then contains text that can be truncated by text-oriented consumers.

## What Changes

Reject such replies before committing the team result or thread transcript. Keep valid Unicode and multiline answers supported.
