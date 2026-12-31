## Decisions

Match the exact search path in the private response wrapper so that authentication failures and timeouts are covered. Dispatch both read methods through the same search. Decode keys before counting q values and trim the single value using JavaScript whitespace rules.

## Risks and verification

Keep project IDs and other routes outside the new match. Verify empty and ambiguous searches, shared session visibility, anonymous access and body suppression using the isolated membership fixture.
