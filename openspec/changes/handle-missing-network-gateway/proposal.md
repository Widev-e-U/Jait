## Why

The Network page crashes when the topology API returns a null gateway. The Rust gateway can return this value alongside otherwise usable topology data.

## What Changes

Show available topology nodes and support resource inspection when gateway information is missing. Use the existing empty state when no nodes are available.

## Capabilities

### New Capabilities

- `network-topology`: Render available topology when gateway metadata is absent.

## Impact

Affects the web Network page and its browser coverage.
