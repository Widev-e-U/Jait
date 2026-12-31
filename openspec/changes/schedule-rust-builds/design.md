## Decisions
Keep the deployment coordinator and acquire command admission only at the Cargo step. Use ordered waiter tickets and bounded priority on the existing exclusive lock. Keep independent targets separate. Report job types and timings without arguments or environment. Coordinate identical concurrent runner calls with a per-input lock and durable run evidence. Preserve separate runs if inputs differ or cannot be identified. Copy validated native unit binaries before releasing admission.

## Risks
Never reuse completed work as a cache. Ignore dead tickets and release coordination on cancellation. Retain the command deadline, compiler guard and conservative fallback for unsupported test layouts. Existing processes retain their original queue logic until they exit.
