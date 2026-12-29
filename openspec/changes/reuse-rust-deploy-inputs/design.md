## Design

Use the Git owner's deployment directory for one timestamp manifest and one advisory lock. Hold the lock from snapshot creation through staging so another checkout cannot reorder snapshots and builds. Fail closed on contention. Keep final targets separate. Cargo still evaluates source dependencies, profiles and compiler settings. Missing history produces fresh timestamps.
