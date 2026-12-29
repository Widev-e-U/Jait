## Approach

Read failure diagnostics as a distinct parser state before interpreting suite headings. Ignore copied test output until the failed suite closes. Never commit an incomplete suite. Preserve genuine failures across retries. Exercise local test transcripts with both line endings and compare the old and new results on the same input.

## Limits

Cargo text is diagnostic evidence. It does not authenticate a log or replace the isolated binary checks. A fully fabricated log cannot be distinguished from an authentic run using text alone. The migration gates and the two private exclusions remain independent.
