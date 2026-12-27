## Decisions

Count at most one stall per checked turn. Use the existing review verdict and repeated summary with unchanged evidence. When a comparable count is available and review supplies no progress signal, a flat count can also detect churn. Compare against the last checkpoint so asynchronous file observations cannot erase the baseline. Credit milestone and measured advances even if the reviewer misses them. A positive review can credit a resolved blocker while the count stays flat.

At three stalls, persist a local reassessment instead of requesting a follow or wait decision. Keep the prior proposal as context for receipts and unresolved checks. Require inspection of existing results, a different path to an observable outcome, and batching of costly verification where safe. Continue recovery until progress resumes. Preserve ordinary wait, consent, budget, cancellation and completion handling. An answer to a pending question takes priority.

## Risks

A flat counter can hide useful intermediate work. Recovery changes the prompt and leaves tactics to the agent. It never grants completion or pauses a loop on a model verdict alone. A missed scheduler wake without a checkpoint is a separate failure mode.
