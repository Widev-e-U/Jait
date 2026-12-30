## 1. Specify

- [x] 1.1 Trace native insert and update responses and reproduce ignored writes.
- [x] 1.2 Validate this change strictly before editing the gateway.

## 2. Implement

- [x] 2.1 Check one authorized persisted record in the worker transaction and keep failures private.
- [x] 2.2 Cover ignored and altered writes, rollback, retry and unchanged authorization through native chat.

## 3. Verify

- [x] 3.1 Check independent storage observations for allowed and denied writes and inspect the commit boundary.
- [x] 3.2 Run mounted registry, scoped controls and memory contracts and update the compliance map.
