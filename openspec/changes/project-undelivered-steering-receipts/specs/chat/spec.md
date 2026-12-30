## ADDED Requirements

### Requirement: Preserve undelivered steering receipts during transcript reconstruction
The Rust gateway SHALL keep a canonical undelivered steering receipt available for owner replay without treating it as transcript content.

#### Scenario: Cancellation leaves a receipt before another request
- **WHEN** a cancelled turn records only type steering.undelivered and a nonblank string queuedMessageId
- **THEN** live and historical projection SHALL skip the receipt without blocking the next authorized queued request

#### Scenario: Invalid receipt
- **WHEN** a receipt contains additional fields or a missing, blank or non-string identifier
- **THEN** both readers SHALL retain their unknown-frame refusal
