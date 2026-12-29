# Tool-initiated team Thread stop verification

Strict OpenSpec validation passed before the Rust implementation in execution `79f3ab17-cee8-4636-8929-59760561bac8` on terminal `term-01a2bdd0-a3c8-79fd-ad05-9e05a5abeac8`.

Both stop paths now record the passive notice, interrupt the Thread and cancel its deliveries in one transaction. Each path still applies its own existing owner and provider binding checks before calling that write. The tool also retains consent and its cancellation check. The room message uses the validated source assignment and contains the stop fact with neutral attribution. The stop helper writes only to the scoped room store and sends no new delivery.

The first batch ran all seven Thread recovery tests successfully. It did not select the team tests because the module is mounted under `routes::chat::team_execution`, not `routes::team_`. The runner correctly rejected the batch as incomplete. See [the retained log](../../../.jait/artifacts/gateway-rust/bible-tool-team-stop-e9Ybph.log) from execution `359496dd-ed2a-4611-8af3-de6ca15a29a3` on terminal `term-01a2bdd4-70f7-7b7d-838a-7adc2e0649e6`.

The corrected [focused batch](../../../.jait/artifacts/gateway-rust/bible-team-stop-plan-worker-jVIpnw.log) passed all 37 team execution, Thread recovery and Plan Run tests in execution `7d3d015a-9a72-44f8-84cd-815237e6dca0` on terminal `term-01a2bdd8-ac17-7214-b654-2ee7a0cc5085`. The mounted tool test covers consent refusal, foreign owner refusal, cancellation, rollback if delivery cancellation fails, a successful stop and a repeated stop. It checks the notice in authorized room history, cancelled running and queued deliveries and an unrelated queued delivery. The passing HTTP regression also covers unavailable provider control, foreign or mismatched room bindings and a late worker result.

The room entry uses the existing gateway discussion renderer. No shared in-chat preview was available for a screenshot.
