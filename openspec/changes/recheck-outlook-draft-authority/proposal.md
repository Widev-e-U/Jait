# Recheck Outlook draft authority after reading the approved version

## Why

[The Bible](../../JAIT-BIBLE.md#protect-the-person-using-jait) and [decision 14](../define-rust-gateway-product/decisions.md#14-protect-the-user-and-keep-consequential-decisions-under-their-control) require checking current authority when sending an approved message. The personal Outlook tool compares a saved draft with its preview, but fetching the draft and attachment pages can outlast the chat or mailbox permission. Matching content alone cannot establish current authorization.

## What changes

Recheck the original chat, enabled tool and reviewed mailbox after the final comparison and immediately before the send request. Keep individual approval, version and recipient comparison, attachment limits, redaction, cancellation, provider routing and the existing success response. Limit this change to email_draft_send. Other Outlook operations and composing replies remain separate.
