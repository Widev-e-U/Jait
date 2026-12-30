## Approach

Set the response header after a successful intake lookup. Leave failures and writes unchanged. Verify the empty and populated states through the production binary and compare the same reads using offline TypeScript request injection.
