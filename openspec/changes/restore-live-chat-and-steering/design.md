## Stream recovery

Use the existing history snapshot and event cursor. Recognize known session and diagnostic events during projection, including stderr from older ACP turns. Keep steering IDs in projected messages so later queue updates can recognize delivered guidance.

## Steering delivery

Reuse chat's bounded upload parser. Keep full image data in the provider request and reduce oversized transcript previews to filenames. Preserve the queue during an ACP session retry if delivery has yet to start. When a concurrent prompt is rejected as busy or completes as cancelled while the Jait turn is still active, the existing follow-up path delivers the pending guidance. Acknowledged messages reuse their receipt. User cancellation and withdrawal still fence delivery.
