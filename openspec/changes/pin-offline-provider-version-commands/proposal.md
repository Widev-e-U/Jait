## Why

Two tests for provider updates create commands in writable directories that the offline matrix correctly marks non-executable. Their simulated versions and installation rules differ.

## What Changes

Give the local installation and periodic version tests their own immutable commands. Preserve the existing script bytes and local registry responses.

## Impact

Only integration test fixtures change. No real provider installation, external registry or additional runtime permissions.
