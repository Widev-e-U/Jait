## Context

The reference handler queues the receipt, optional buffered output and optional exit in that order. The Rust gateway also elects a viewer to control the terminal size. Two paired-node regressions require replay to be the next surface message after admission.

## Decisions

Use the existing stream serialization that already covers the pump and subscription receipt. Keep the bounded replay and existing delivery checks together. Emit the size notification afterwards even if there is no buffered output. Avoid waiting on a client or holding the hub state lock across authorization. Never send data for an unadmitted terminal.

## Verification

Run the reference subscription branch offline with synthetic buffers and ownership. Exercise the original paired-node replay and redaction cases without edits. Cover the notification order for empty and closed streams and retain the existing multi-viewer tests. Restoring ordering alone earns no comparative credit.
