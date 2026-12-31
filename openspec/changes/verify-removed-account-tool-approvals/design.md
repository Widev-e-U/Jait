## Approach

Use the isolated state and consent fixture to register an account and save one eligible approval. Check the authenticated list and its privacy header. Remove exactly that account from the fixture database and compare the prior login with an anonymous request. Require the exact denial body so even partial approval metadata fails the test.

## Boundaries

Use only the fixture's loopback address and database. Do not execute the approved tool. This tests the HTTP response, not internal database access or the timing of concurrent deletion. The Node reference also denies removed users, so denial alone earns no comparative credit.
