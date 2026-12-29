## Why

Repeated username or password fields leave the login decision dependent on how a JSON parser resolves duplicate keys.

## What changes

Reject repeated top-level username and password fields on password login before looking up or verifying credentials. Preserve ordinary login requests and the existing handling of other authentication routes.
