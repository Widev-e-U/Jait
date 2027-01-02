## Design

An update hook belongs to the single writer connection. Use run_mut for the registration operation and require a mutable connection at the registration method. Leave every reader, claim and notification as implemented. Let normal database queue admission and cancellation apply. The callback remains a wake-up hint and does not access the database.

## Verification

Run the existing scheduler checks, inspect the isolated gateway build and ensure only registration changed. Retain the original deadline and ownership requirements.
