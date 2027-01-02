## Why

The extension list contains installation paths and configuration. A browser can retain these replies after the user signs out. A request for headers alone also reaches a handler that only accepts GET for plugin details and configuration.

## What Changes

Protect plugin reads and errors from storage. Give HEAD the same read-only lookup as GET and let the HTTP layer discard its body.

## Impact

Keep authentication, plugin IDs, configuration, response bodies and lifecycle actions unchanged. No plugin needs to run to read its metadata.
