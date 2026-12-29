## ADDED Requirements

### Requirement: Compare public question ownership behavior

The offline comparison SHALL verify the complete responses and side effects of owned requests and explicitly verify both gateways' behavior for the unowned request.

#### Scenario: An authenticated caller lists and attempts to cancel an unowned request

- **WHEN** the fixture lists requests with and without repeated session filters, then attempts cancellation of the unowned request
- **THEN** the TypeScript reference includes and cancels the unowned request, recording its resolution
- **AND** Rust excludes it from both public lists, rejects cancellation, and preserves it internally without resolving it
- **AND** owned requests retain matching responses, events, results and pending state
