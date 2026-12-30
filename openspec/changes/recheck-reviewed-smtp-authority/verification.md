# Reviewed SMTP authority

## Dispatch inspection

The [personal mail reviewer](../../../packages/gateway-rust/src/runtime/mail_tools.rs) binds the approved account, tool, arguments and execution context. Inspections `d14f7dc6-570c-42e9-b301-41c47efb12e7`, `29cc7c84-d57c-4d0d-8e39-660cb7f54531` and `578726cc-2ca2-41e0-bf85-7805b26f0551` traced the signature and [tool dispatch](../../../packages/gateway-rust/src/tools/email_tools.rs). The [mailbox service](../../../packages/gateway-rust/src/services/email/service.rs) checks the selected account after preparation and the reviewed reply path compares the resolved message again before SMTP. These checks must remain.

Inspections `8b42f4b8-50b4-4eee-a6d0-14f9bb079ad8`, `3884f8f5-7d06-45da-8b21-d82829f7902f`, `112447a8-c0c2-4ef1-8006-493ad86f0e0a` and `a82ca99d-0dff-4181-9f48-9909ec9d79a8` followed [server pinning](../../../packages/gateway-rust/src/services/email/imap.rs), [gateway host construction](../../../packages/gateway-rust/src/runtime/channels_mount.rs) and [native authorization](../../../packages/gateway-rust/src/services/email/transport.rs). The post-authentication callback checks protocol, server name, port and login presence. It has no chat, current settings or approved account. The wire sends the envelope and waits for permission to send content before opening the uncertain-send journal entry. Changes during these waits need a separate authority check. The [baseline](../../../.jait/artifacts/bible-smtp-01a2bd25/before.sha256) identifies the inspected implementation and fixtures. Provider-managed replies, including the implicit Outlook audience, remain a separate review question.

## Specification

Execution `b6557d80-a77a-4d3b-8402-66c702916768` on `term-01a2c1aa-99e6-7690-8ef6-23132f94bc87` passed [strict offline validation](../../../.jait/artifacts/bible-smtp-01a2bd25/strict.log) before implementation. Inspection `5ac32b48-45d1-4903-b80f-ea00ebe3a74e` verified the baseline and existing wire tests.

## Wire regression and inspection

Execution `f1f1a661-0f1b-46a3-82ca-85da462cf8d1` prepared the [separate patch](../../../.jait/artifacts/bible-smtp-01a2bd25/smtp.patch) against the checked inputs. Execution `d65d83d4-1143-43a0-951e-981c0730cd57` on `term-01a2c1b0-3797-7877-ae32-0c992d8feccf` passed [seven wire tests](../../../.jait/artifacts/bible-smtp-01a2bd25/wire.log). The [local probe](../../../.jait/artifacts/bible-smtp-01a2bd25/wire.py) uses the proposed review, SMTP command loop and journal, current MIME composer and in-memory duplex sockets. It starts at the authenticated wire boundary, without opening a network connection. It does not exercise TLS authentication or the mounted tool.

The recording peer received zero bytes after a denial before the sender, after the first recipient and after the server invited content. No denied case created an uncertain or accepted journal entry. The authorized case sent to all three recipients and produced one accepted entry. A pending review respected both a closed permission window through cancellation and the socket deadline. The original disconnect, cancellation, dropped-future, rejected recipient and blind-copy safeguards passed.

Inspections `b381115c-ccda-45f7-b6c4-acf16926a9b9` and `8fb0e376-908f-4a6e-b357-729a2719f639` followed the proposed callback from the tool to the protocol host. Only a reviewed IMAP account send receives the check. A missing host implementation refuses reviewed delivery. The gateway forwards the check to the native host, which retains destination pinning, transport policy, MIME composition and authentication before sending. The new checks precede the sender, each recipient and the first body byte. The last check precedes the journal entry, so a rejection there cannot record an uncertain delivery. Late loss of an acknowledgment still leaves uncertain evidence. The gateway cannot recall addresses or content already transmitted.

## Resolver fixture

Execution `2ae53624-225e-426b-9cee-0164782be5bf` on `term-01a2c1b2-3fb2-7fde-ac84-2a8ff2f27774` passed the [resolver comparison](../../../.jait/artifacts/bible-smtp-01a2bd25/tool1.log) on the proposed patch. The [local harness](../../../.jait/artifacts/bible-smtp-01a2bd25/tool.py) invokes the reviewed tool dispatcher and mailbox service using a migrated database, controlled resolver, recording host and injected authority callback. Disabling email_send, moving the chat and changing the mailbox during outgoing host resolution each prevented submission. A new review submitted the signed content once. The harness omits the gateway consent executor and full personal chat checks. Those still require the mounted fixture. No live mail was sent.

## Applied SMTP checks

Execution `c1d000d8-38f9-4c81-a1dd-338132ed46c5` on `term-01a2c1b4-187c-79b8-aef0-e92e55131a40` ran the [original dispatcher](../../../.jait/artifacts/bible-smtp-01a2bd25/original.py) against the same injected changes. The [recording host](../../../.jait/artifacts/bible-smtp-01a2bd25/original.log) observed one submission in each unauthorized state. This isolates the difference from a preexisting denial or invalid test address.

Execution `04bb094b-82a9-4155-9e3e-b673d2d4df1e` on `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` applied the [eight-file patch](../../../.jait/artifacts/bible-smtp-01a2bd25/smtp.patch) with digest `ce1fc81f2840a59206b7199307140b2182a510f536d16d006a9f1a7c952b26e3`. Formatting, whitespace and reverse applicability passed. The [applied sources](../../../.jait/artifacts/bible-smtp-01a2bd25/after.sha256) matched the proposal. The wider check covered 47 focused and 93 broader inputs. Inspection `df1363c8-ab15-4088-b58c-1bb30e53e571` confirmed those hashes and [seven passing wire cases on the applied code](../../../.jait/artifacts/bible-smtp-01a2bd25/applied-wire.log). The [separate Outlook review](../recheck-outlook-draft-authority/verification.md) concerns a different provider path.

Execution `7434c41d-bccf-438c-9153-1305711c8484` passed the seven wire cases and stopped because the local tool harness missed the tests directory. After correcting that fixture path, `deeac63c-3558-4f67-a62d-7549edb4241e` on `term-01a2c1b8-d52d-7e72-8aee-ddf04534b936` passed the [applied dispatcher comparison](../../../.jait/artifacts/bible-smtp-01a2bd25/applied-tool2.log). Each of the three changes blocked submission and a fresh authorized review allowed one send to the recording host. This harness injects the caller check. Verification through the mounted consent executor remains open.

Execution `29394405-d2ec-453c-88ad-4339a572b875` on `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` passed [gateway compilation with tests](../../../.jait/artifacts/bible-smtp-01a2bd25/smtpcheck1.log) with warnings before the Outlook change. All 47 focused inputs matched manifest `b87549b12de91fa05f71fa7980ce3995bf15d93af99a4ee3a65d69b5ab72af82` before and after compilation. This step did not execute the tests.

## Isolated gateway results

The gateway required individual review for the selected mailbox. Rejection, dry run and foreign reads caused no unauthorized effects. This fixture exercises shared consent with a simulated Graph mailbox. The SMTP resolver and wire require their own tests.

- [mail_tools_require_exact_account_and_individual_change_approval](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/031-binary_email_refresh.log)

See the [shared run and its limits](../use-scheduler-zones-for-mobile-routines/verification.md#initial-gateway-run). Only the listed cases are counted here.

## Mounted consent and SMTP controls

The [serial gateway library run](../../../.jait/artifacts/bible-acp-edit-01a2bd25/mounted-regressions-serial.log) passed all 51 selected tests. Execution `f85204c7-5eb4-494b-bae4-79c72b87269a` confirmed Cargo exit zero and matched all 15 selected inputs before, after, and against the working tree.

The personal tool fixture drove the real approval question and changed the tool setting, chat project or mailbox while the simulated SMTP resolver was running. Each change blocked submission. A fresh authorized review sent the recorded body once to the configured recording host. The wire cases checked the envelope, recipient and content boundaries, along with cancellation and deadline handling.
