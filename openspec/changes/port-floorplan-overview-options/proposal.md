## Why

The bundled query command accepts the usual kind and limit options on overview requests and returns the same overview. The native gateway still starts Node for those requests.

## What Changes

Recognize a well-formed kind or limit option, or one of each in either order, when choosing the existing native overview path. Keep the command's original arguments available to the fallback.

## Impact

The Rust query service handles more of the bundled CLI's argument contract without a child process. The generated viewer command stays available.
