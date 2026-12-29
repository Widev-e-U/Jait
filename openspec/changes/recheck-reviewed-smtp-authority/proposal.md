# Recheck reviewed email authority at SMTP dispatch

## Why

[The Bible](../../JAIT-BIBLE.md#protect-the-person-using-jait) and [decision 14](../define-rust-gateway-product/decisions.md#14-protect-the-user-and-keep-consequential-decisions-under-their-control) require current authorization when sending a reviewed message. The personal mail tool checks its chat and mailbox before the outgoing server lookup. During address resolution and authentication, the owner can disable the tool, move the chat or change the sending account. The native SMTP transport checks the network destination again but lacks the approved account and chat context.

## What changes

Recheck the reviewed personal email send after resolving the server, after authentication and before handing off message content. Preserve existing approval, mailbox, message, cancellation and network safeguards. Keep the public email routes, unsent drafts, other providers and mailbox verification unchanged.
