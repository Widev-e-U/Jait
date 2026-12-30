## Why

An agent lookup can fail for one owner and succeed for another. A cached 404 could hide the current owner's connection or intake.

## What Changes

Send Cache-Control: no-store on authenticated GET ownership misses for GitHub App detail and intake. Keep the existing status and body.
