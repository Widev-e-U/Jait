## Why

When a Windows desktop changes its sharing preference, the webview registers the device again. If a replacement socket reports a new preference before it registers for file access, worker discovery must keep the two connections separate.

## What Changes

Exercise the gateway through two paired connections to the same desktop. Verify the existing connection boundary through the consent-controlled list action. Keep the desktop notification local.

## Impact

The tests use isolated devices and synthetic credentials. No new public event, permission or worker action is introduced.
