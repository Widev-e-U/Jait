# Changelog

This changelog is generated from git history. Each "version up" must regenerate
it (see the Release & Deployment section in `AGENTS.md`). Entries are listed
newest-first; each release links back to the commits that shipped in it.

## [v0.2.24](https://github.com/Widev-e-U/Jait/releases/tag/v0.2.24) — 2027-01-02

- test: exercise skill cards with project tools and verify blocked milestone review ownership — a81d27423
- feat: add chat voice calls and agent machine management, improve Android recovery and update gateway and web clients — 00db9d04a
- fix: guard Matrix recovery in the reference adapter and refresh CI inventories — 74ccda817
- feat: improve floating chat and live settings, handle missing gateways, and recover Matrix history — 66f2249ed
- Integrate gateway, Messenger and client updates with deployment queue improvements — e4700544d

## [v0.2.23](https://github.com/Widev-e-U/Jait/releases/tag/v0.2.23) — 2026-12-31

- fix(gateway): close Chromium cleanly and retry test fixture cleanup — db7369010
- fix(gateway): repair native release failures in routing, Messenger, CLI and browser handling — bfdc17929
- ci: verify releases with Rust and make historical gateway comparisons manual — f3680f7e7
- test(gateway): track the paired terminal selection subscription — e6565bc8c
- feat(wear): refresh Agents, add voice calls and fix recording startup — 848019ba9
- Fix paired web sends and sync chat settings with the terminal — 61762fa06
- fix(deploy): rebuild terminal chat and paired node clients from frozen sources — 95a391218
- Apply skill invocation rules and load optional guidance for the current request — e732f69fa
- Keep programming instructions and model selection consistent in the native gateway — 1f6e6b3aa
- Keep inactive goal controls out of the default programming tool menu — 362dc9671
- Track embedded camera definitions and worker in Rust binary verification — 7dac9b0f7
- Integrate pending gateway, desktop, web client and deployment work — fbddcd4a0
- fix: open trusted terminal project files in web chat — f97ce80df
- feat(cli): configure paired nodes in the Jait terminal settings — 2f17b0367
- Cover migration 103 recovery and refresh persona-tools parity fingerprint — 3b924eb25
- Register local camera tools and enforce per-call approval in Rust gateway — b65a18071
- Document local camera setup, stopping and accuracy checks — 74b026c77
- Require individual approval for gateway camera access and downloads — c973b1ee2
- Add offline camera analysis with verified Ultralytics setup — 9ca8d83ac

## [v0.2.22](https://github.com/Widev-e-U/Jait/releases/tag/v0.2.22) — 2026-12-30

- Keep trusted terminal nodes online for web project chat — 2809111a5
- fix(gateway): recover failed agent self-check decisions — 38c409fe8
- Record verified gateway contract coverage — eb972245c
- Give scheduled agents tools for their assigned projects — 1809f5feb
- Recheck interrupted project work on gateway startup and expose agent decisions — d4367266a
- Reassess restarted agent checks, inherit assignment grants and show recent outcomes in Runs — 87cb00fd3
- Reuse incremental Rust builds and snapshot history across local deployments — e9f78fbe4
- Notify only on errors for agent self-check threads — f0a18d41a
- Use configured agent providers for private self-checks, log failures and extend gateway test fixtures — ad212cc79
- Update gateway chat, voice tests, mobile scheduling, deployment tooling and specs — f75831905
- Update gateway services, contract tests and incremental local deployments — 68a37e7fb

Choose Run in the background to keep your paired device online after terminal chat closes. Continue from web chat in a remembered folder, or change the setting with jait settings.

## [v0.2.21](https://github.com/Widev-e-U/Jait/releases/tag/v0.2.21) — 2026-12-29

- chore: collect pending changes for v0.2.21 — 5c59979db
- Preserve the browser origin on node pairing decisions — 666a02157
- Use synchronous Read::chain for Floorplan JSON prefixes — 864ba408f
- Fix Rust queue timeout and contract fixtures, update Floorplan JSON handling and review records — 1faaed6e7
- Verify team size before room creation in reference tests and refresh native relay and floorplan tests — a080485b0
- Isolate Linux contract servers, check native rollback and queue exits, and update team chat and floorplan — a562afcca
- Cover migration 100 recovery, refresh gateway inventory and serialize floorplan operations — 77f169983
- Match translated chat assertions to completion and pause branches — 7b6706ea2
- Update Rust chat recovery, supervised project chats and contract coverage records — 2d2094448
- Isolate Vitest fixtures from the gateway agent autonomy setting — e3f257af4
- Scope reviewed project chat creation to active personal ACP sessions — 72cdff02f
- Refresh translated assertions and drivers for fourteen changed gateway suites — d8c33b658
- Resolve PathGuard in copied consent executors for mutation tests — 2a708474b
- Reconcile progress after subscribing so immediate ledger writes are observed — e1bfdaa8a
- Support a verified Rust-to-Rust local gateway restart — b2acd318d
- Update translated CLI and compaction fixtures for current provider APIs — 364958b2e
- Keep the CLI provider introduction within the prompt budget — d468bb179
- Repair Rust migration and contract fixtures and integrate open gateway, client and tooling changes — 0fc7d9ef1

## [v0.2.20](https://github.com/Widev-e-U/Jait/releases/tag/v0.2.20) — 2026-12-28

- Restore Android question and approval popups — 6dbb1fc22

Restore Android popups for questions and approval requests. Publish the shared package required by the gateway.

## [v0.2.19](https://github.com/Widev-e-U/Jait/releases/tag/v0.2.19) — 2026-12-28

- Connect terminal node search to its trusted-folder guard — 0b3f8dbbc
- Preserve terminal node sign-in on older gateways — ba4c2f350
- Bound terminal completion prompts in Rust chat — 42503d089
- Use signed-in browser approval links for terminal nodes — 34a1d9c18
- Update gateway chat recovery, terminal node pairing, project watching and migration reports — c74d0d90f
- Animate stacked tool icons when chat calls group — 1980c955a
- Resolve deployment paths before handing off linked checkout builds — 908675259
- Allow only the latest verified local Rust gateway and check the running build — 7488759cb
- test(gateway): check manual file permissions and refresh migration reports — 3977ac9c0
- fix(web): match queued messages and steering actions to the composer — 3daebc254
- fix(web): restore standard composer icons and keep the actions menu centered — 36819106e
- Refresh gateway migration reports from the current improvement log — e1e4bf5d3
- Update Rust gateway tool discovery, registration, fixtures and migration documentation — beb6eebde
- Recover stalled chat loops and refresh saved session state — c14b779b8
- Update chat usage charts, project refreshes and session titles — dd9072e55
- Center the composer actions icon in its button and test its open state — 4e5e13f89
- Document gateway build measurements and check offline discovery responses — f1ac97034
- Integrate gateway instructions, run supervision, provider builds and composer spacing — f16efc39f
- Render all ten Jait personas in 3D across chat, teams, notifications and Wear OS — c9c4d6dc0
- fix: integrate chat reliability and gateway updates — 29d2f4e06
- fix(gateway-rust): add coordination review_exhausted for recovery settle — df745b746
- fix(gateway-rust): expose team_execution module to thread recovery — 663dd17a4
- fix(gateway-rust): expose coordination review for thread recovery settle — c26c2b790
- fix(gateway-rust): add imports and helpers for grafted recovery impl — 4b4550a3e
- fix(gateway-rust): graft recovery and free-usage helpers from checkpoint — 7a257412d
- fix(gateway-rust): restore Clone derives on grafted types — f0aee8015
- fix(gateway-rust): repair graft defects from alignment pass — 457335495
- fix(gateway-rust): align remaining checkpoint API mismatches — 8c7015260
- fix(gateway-rust): align ws consent guards with virtual consent rename — 152cf178b
- fix(gateway-rust): graft checkpoint APIs used by kept files — 0dc9457c9
- fix(gateway-rust): rebuild checkpoint merge coherently — 0aa9ba423
- fix(gateway-rust): remove duplicated stop-thread block from checkpoint merge — 9ed159d57
- fix(gateway-rust): repair gateway_providers listing after checkpoint merge — c2839065d
- Wire owner-scoped persona profile tools into the Rust runtime — d43c1644d
- wip(gateway-rust): checkpoint rust migration worktree through batch 238 — fedd65b9a
- Review gateway route, client, and service inventory drift — 35223c7b6
- Snapshot local Rust gateway inputs for isolated daily-driver verification — 0f8703fc1
- fix(gateway-rust): reconcile meeting recordings inventory — e81a5cf6e
- fix(ci): apply rustfmt to sources flagged by test:contract:fmt — 6879373b0
- feat: crate split, gateway handoff/deploy scripts, provider login flicker fix, chat UI updates — d2fcbdc1a
- Prevent GitHub App credential exposure in agent tools — 78ca3707e

## [v0.2.18](https://github.com/Widev-e-U/Jait/releases/tag/v0.2.18) — 2026-12-23

- feat(cli): add fullscreen Pi-style TUI, /providers flow, and persistent sign-in — d6c4260f9

## [v0.2.17](https://github.com/Widev-e-U/Jait/releases/tag/v0.2.17) — 2026-12-23

- fix(cli): open terminal chat after gateway or node setup — b8f6a9005

## [v0.2.16](https://github.com/Widev-e-U/Jait/releases/tag/v0.2.16) — 2026-12-22

- feat: add agent responsibilities and update workspace tools — e911d5582
- fix(gateway): allow literal GitHub GraphQL reads without approval — 09f8dec96

First-run setup on Linux lets you choose Gateway for local terminal chat or Node to connect this machine to an existing gateway. Sign in with an account or a Jait access token. Run `jait setup` to change your choice.

## [v0.2.15](https://github.com/Widev-e-U/Jait/releases/tag/v0.2.15) — 2026-12-22

- Check activity panel width against both container and viewport — 19d085287
- Add meeting chat, configurable meeting providers and reliable screenshot handling — 8227b5949
- Unify session naming and fix thread tool routing — d53486db5
- fix(tools): keep discovery aligned with session tool settings — a632beebe
- fix: improve thread tool routing and conversation activity — b68de3a98

## [v0.2.14](https://github.com/Widev-e-U/Jait/releases/tag/v0.2.14) — 2026-12-21

- fix(chat): retain loop progress updates and resolve finished waits — d39671d5a
- fix(chat): route dictation to the message being edited — 3215e5afc
- fix(gateway-rust): enable query encoding in integration tests — 76a5bb31b
- fix(gateway-rust): bound build queue waits and report the holder — 0bada8e05
- fix(floorplan): show copy feedback on modal actions — 77d22cd3d
- fix(meetings): reconcile screenshot edits and show copy feedback — f8ae39dc8
- fix(web): show active loop status and unconfirmed progress separately — f654da241
- fix(web): lift chats with new activity above saved sidebar order — 142198acd
- perf(gateway-rust): reduce chat, terminal and login latency — d511ef3f5
- fix(gateway-rust): reconcile migration candidate verification inputs — 85ac83479
- Integrate Rust migration candidate and bounded build queue — 5b6c8517b
- perf(gateway-rust): reduce allocation in runtime and API paths — f399ae250
- fix(web): simplify completion notification text — 339a9f6ad
- fix(chat): prevent duplicate steering messages — 3a13bdb3d
- Update Rust gateway route test fixtures — 64ec7cd70
- Retire inactive local deployment runtimes safely — e90dd163c
- Fix resuming agents from the web app — 9d1aa805f
- Exercise authenticated session recovery after abrupt Rust gateway shutdown — ef4a893f9
- Assert individual and session consent responses separately — b21e34fb8
- Redact sensitive UTCP fields in registry audit snapshots without altering execution — bb5d8a78e
- Verify pending terminal approval survives a browser reload without tool replay — 848d950cd
- Report queue and Cargo timings from local Rust build evidence — 04654432a
- Clean up scratch directories after contract tooling tests — 589a69f51
- Expand Rust gateway route, conversation and profile tests — 88036d138

## [v0.2.13](https://github.com/Widev-e-U/Jait/releases/tag/v0.2.13) — 2026-12-20

- fix(mobile): equalize visible header gaps when an update is available — 3ec580e79
- fix(chat): match the message editor to the composer and keep the chat target fixed — 2acd41f7b
- test(notifications): verify read sync through View reply — cf058b494
- test(web): check chat reference chips in the extracted message renderer — a48cf2053
- fix(providers): retry compaction busy responses and scope Muse host access to full-access sessions — b97671256
- fix(notifications): preview final replies when no chat summary is available — b6ef2d636
- chore: land rust disk-janitor measurement changes on main — 2dc8c23bf
- chore: land open working-tree changes on main — 40571ffbb
- chore: land remaining open working-tree changes on main — 0911dc192
- chore: land all open working-tree changes on main — 073baff17

## [v0.2.12](https://github.com/Widev-e-U/Jait/releases/tag/v0.2.12) — 2026-12-20

- test(web): check chat reference chips in the extracted message renderer — a48cf2053
- fix(providers): retry compaction busy responses and scope Muse host access to full-access sessions — b97671256
- fix(notifications): preview final replies when no chat summary is available — b6ef2d636
- chore: land rust disk-janitor measurement changes on main — 2dc8c23bf
- chore: land open working-tree changes on main — 40571ffbb
- chore: land remaining open working-tree changes on main — 0911dc192
- chore: land all open working-tree changes on main — 073baff17

## [v0.2.11](https://github.com/Widev-e-U/Jait/releases/tag/v0.2.11) — 2026-12-19

- Repair JaitWorker setup retry and show tray setup badge — 6fb2c9361

Fixes JaitWorker setup retry after a failed first Share: existing distros are verified and reconfigured instead of trusted blindly, configuration is rewritten after Ubuntu first-boot with a waited cold restart, and verification failures now show the collected evidence. Also enlarges the tray sync badge so it stays readable at tray size, amber while setting up and blue while sharing.

## [v0.2.10](https://github.com/Widev-e-U/Jait/releases/tag/v0.2.10) — 2026-12-18

- Install and configure JaitWorker automatically on first Share — bd25b938c
- Show Windows worker setup errors and active sharing in the tray — fd9e86b1c
- Add opt-in Windows resource worker with a tray stop switch — 960a19725
- Track loop progress automatically from project files in both gateways — f59f95589
- Initialize steering state in translated compaction fixtures — 15addfb08
- Refresh Rust API inventory from the merged checkout — ee68668a7
- Initialize steering state in compaction recovery fixture — f5b2659bc
- Align device routing test with manual chat notifications — 60d62b47b
- Integrate pending local gateway and client changes — d44ee8e8f
- Use merged room activity summaries and preserve frozen validation caches — ed1d579ec
- Reborrow invocation counters in Code Mode tests — 96afce7f8
- Preserve pending gateway, Code Mode, client and verification work — 89b045215
- Integrate staged Auto provider selection, Wear OS, gateway and contract changes — 6983f8a82
- Pass completed dependency summaries to native plan workers — f3bf69b4f
- Require explicit text scope and checks for saved plan agents — 59ca857ca
- Run approved text plans with owned saved agents — dbe22f9d9
- Verify plan JSON artifacts through scoped file handles — 021cf2712
- Honor native plan worker models and execute check-only tasks — c403aa128
- Refresh route inventory references for the plan changes — 14a27ea44
- Draft owner-scoped plans with native graph validation — 1be0d59da
- Use reviewed plan read permissions in the composed gateway — 8ebfb43aa
- Expose approved plan apply and cleanup with the client response contract — af6d53c5e
- Start approved plan runs through the scoped Rust tool registry — 140995cad
- Fence workflow integration while plan attempts can still run — fb0f422f6
- Release model history borrows before installing a checkpoint — a44eadd88
- Save native chat summaries against durable prompt boundaries — d12a78895
- Expose plan run cancellation and resumption through scoped tools — 920725221
- Fit native chat requests to the model context window — a3521b205
- Replay saved native chat checkpoints with journal validation — f238780ad
- Route legacy browser inspection through the same navigation checks — e55ac047e
- Check the exposed Rust parity tools in the binary catalog — cc77a2010
- Expose floor plan status through the scoped Rust dispatcher — 9c169a62a
- Connect Preview lifecycle tools to the authorized Rust service — 419f65cc8
- Exercise imported chat checkpoints through the Rust binary — afbc1162e
- Expose scoped Floor plan lookup to Rust chat tools — fd8246902
- Read the Floor plan graph with the bundled query command — 0c31d77bd
- Route Home Assistant through the Rust tool authorizer — f69328235
- Share Rust plan inspection between the API and tool dispatcher — 255d64a34
- Reconcile Rust gateway parity work with live main — 53f67d117
- docs(gateway-rust): record tool contracts and preview verification — 7efd45405
- fix(gateway-rust): continue saved-settings chat tool rounds — 70dc6ffc7
- fix(gateway-rust): continue saved-settings chat tool rounds — 84cfe1687
- Reconcile current Rust route candidates and the GitHub installation client — 4bbebf492
- Preserve valid chat history checkpoints during Rust projection — 556ee5a1d
- docs(gateway-rust): refresh live API inventory and mappings — 0606e6289
- Preserve valid chat history checkpoints during Rust projection — 1c72d0592
- docs(gateway-rust): refresh live API inventory and mappings — 3af5f99ce
- docs(gateway-rust): refresh the API inventory for current main — 5ead4b644
- Route direct Home Assistant tools through the native chat authorizer — 8937fa9bd
- Wire Home Assistant into authenticated Rust chat turns — 8969d3b5f
- test(gateway): wait for Muse device credentials — f3f464deb
- Preserve array handling in gateway payload parsing — f408dd994
- refactor(gateway,web): generalize duplicated small helpers into shared modules — fd5a9e8a4
- Wire floorplan and plan tools into the authenticated chat dispatcher — d0c2f833d
- Reconcile team chat, transport and contract tests with merged gateway — 661696bd6
- Share MCP alias resolution across the route and registry — 22889d282
- Validate plan integers without discarded defaults and distinguish null polling actions — 7305a8448
- Refresh persona timer and agent settings client source references — beaf81216
- Port guarded floorplan tools, plan creation, MCP naming and work tracking helpers — 2649d5d87
- Support Home Assistant conversation requests and extend tool metadata contracts — 0b2f5f372
- test(gateway-rust): reconcile parity and API inventory with main — 072b7fc40
- Match /api/auth/register HTTP 200 status in binary_parity_routes — 054587f64
- Fix Send futures, port binding, invited_reply projection, and test auth helpers — 938e1fa72
- Implement per-user consent tool approvals, wire new routes/services, and fix handoff steer order — ba1ec2d4c
- Implement Teams passkey route and Teams Microsoft calendar authorization — e33fa68bc
- Implement native browser profiles routes and private live-view viewer tokens — 3a2681644
- Use distinct model call IDs when retrying agent delivery across thread runs — 007e9f171
- Apply the shared notification rule to periodic agent decisions and update tasks — 4af18dc53
- Exercise a supervised team assignment through the restarted gateway binary — c38a60cec
- Deliver explicit agent notifications once and replay owned chat replies across reconnects — debd25812
- Supervise saved agent self-checks and enforce profile scope through chat and provider execution — 805817a47
- Route paired provider accounts by owner and node and recheck bindings on tool access — 098dc9af1
- Route paired provider accounts by owner and node and recheck bindings on tool access — c8be5d2d5
- Bind paired startup and late cleanup to the original connection — aeda74a7e
- Keep persona self-check threads supervised across team deliveries — f21929f06
- fix(loops): reconcile issue #273 fixes with live main — bb65ee090
- Bind paired startup and late cleanup to the original connection — d645f29d8
- Include ACP steering in feedback retry contract traces and drop unused import — 657e44ff3
- Bind paired thread startup and resume to revocable provider sessions — 2d95d185e
- Keep saved-agent direct chat context one-to-one — e1a94c721
- Keep saved-agent direct chat context one-to-one — 60ff2037f
- Update Rust voice transcript contract fixtures — 4f8b73063
- Include current team goal milestones in Rust agent context — 68bcfa162
- Update consent contract fixtures for workflow hooks — 709482488
- Preserve an existing frozen contract cache alongside live builds — 5093cc424
- Include team-room deletion in Rust route contract — 3aa01490a
- Name the composed MCP route dependencies — babf20098
- Route paired provider MCP to scoped Outlook attachments — ee03e7634
- Check paired MCP revocation around live authority lookup — e04206965
- Retire restored contracts for removed architecture route — 4301b6a46
- Validate paired MCP authority at the gateway boundary — d939d254e
- Add revocable scoped MCP leases for paired providers — 40d24e8af
- Clarify the paired provider MCP authentication contract — 4cd6b2299
- Map the composed paired provider startup gap — 4c40d61a0
- Confine paired desktop attachment reads on Windows — 6a807fbeb
- Support authorized Outlook draft attachments from paired projects — 7b6f0f42c
- Confine paired desktop attachment reads on Windows — 65e69d0c1
- Keep Outlook draft validation compatible with strict Clippy — ee5d6a1fc
- Keep Outlook draft validation compatible with strict Clippy — 1a5b8e34c
- Add scoped chunk reads to the paired desktop bridge — 9ce49d3e4
- Match HTML parsing events in email body validation — b766ba633
- Serialize Gmail and IMAP drafts as MIME messages — 129a3f818
- Preserve Outlook draft tool results and mailbox refresh — cd44663e5
- Record composed coverage for Git inventory — 559e8c6c0
- Support read-only Git inventory on older paired devices — dce50bed1
- Match TypeScript email body formatting with differential coverage — 8c178c0b0
- Port native Outlook inbox rule tools — c4db3303c
- Port native Outlook attachment listing and scoped saving — 4f5bea68b
- Require approval for high-risk native Outlook draft tools — 12d9bcb16
- Wire native email tools and port mailbox draft and Outlook operations — 60088d11b
- Exclude Rust unit test fixtures from mounted route inventory — 75293839a
- fix(evidence): restore chat.session/chat.open entries now supported on main — bc196f55b
- fix(loops): zod issue format, milestone persistence, and cancellation parity — dfc4dfedc
- test(rust): add missing ConsentRoutes fields in consent contract test — ab4457b36
- test(rust): fix stale McpToolContext construction in contract tests — 0969b87c8
- test(voice): align transcript effect expectation with relay publish — 805ee91e3
- test(voice): align transcript effect expectation with relay publish — 05a9e9109
- test(contract): cover AcpOwnerEvent::Steering in ACP retry trace (#273) — c5098eebd
- Fix stale schema column count in inventory test — 01c4029d5
- fix(gateway-rust): implement RelayIo open_chat/save_transcript on base ea73811c4 (#273) — 019815bcd
- fix(gateway-rust): drop unsupported chat.open/session evidence, fmt chat_projection (#273) — 1005ed6b9
- Reconcile coverage ledger and enforce supervised handoff authority — 223e4b977
- Reconcile native coverage ledger to live source inventory — f5ed82e3c
- feat(gateway-rust): enforce supervised team handoff authority — c02023330
- feat: nest projects in folders with optional repository — ef86d5c15

First Share with Jait click now installs and configures the JaitWorker WSL distribution automatically.

## [v0.2.9](https://github.com/Widev-e-U/Jait/releases/tag/v0.2.9) — 2026-12-18

- Show Windows worker setup errors and active sharing in the tray — fd9e86b1c
- Add opt-in Windows resource worker with a tray stop switch — 960a19725
- Track loop progress automatically from project files in both gateways — f59f95589
- Initialize steering state in translated compaction fixtures — 15addfb08
- Refresh Rust API inventory from the merged checkout — ee68668a7
- Initialize steering state in compaction recovery fixture — f5b2659bc
- Align device routing test with manual chat notifications — 60d62b47b
- Integrate pending local gateway and client changes — d44ee8e8f
- Use merged room activity summaries and preserve frozen validation caches — ed1d579ec
- Reborrow invocation counters in Code Mode tests — 96afce7f8
- Preserve pending gateway, Code Mode, client and verification work — 89b045215
- Integrate staged Auto provider selection, Wear OS, gateway and contract changes — 6983f8a82
- Pass completed dependency summaries to native plan workers — f3bf69b4f
- Require explicit text scope and checks for saved plan agents — 59ca857ca
- Run approved text plans with owned saved agents — dbe22f9d9
- Verify plan JSON artifacts through scoped file handles — 021cf2712
- Honor native plan worker models and execute check-only tasks — c403aa128
- Refresh route inventory references for the plan changes — 14a27ea44
- Draft owner-scoped plans with native graph validation — 1be0d59da
- Use reviewed plan read permissions in the composed gateway — 8ebfb43aa
- Expose approved plan apply and cleanup with the client response contract — af6d53c5e
- Start approved plan runs through the scoped Rust tool registry — 140995cad
- Fence workflow integration while plan attempts can still run — fb0f422f6
- Release model history borrows before installing a checkpoint — a44eadd88
- Save native chat summaries against durable prompt boundaries — d12a78895
- Expose plan run cancellation and resumption through scoped tools — 920725221
- Fit native chat requests to the model context window — a3521b205
- Replay saved native chat checkpoints with journal validation — f238780ad
- Route legacy browser inspection through the same navigation checks — e55ac047e
- Check the exposed Rust parity tools in the binary catalog — cc77a2010
- Expose floor plan status through the scoped Rust dispatcher — 9c169a62a
- Connect Preview lifecycle tools to the authorized Rust service — 419f65cc8
- Exercise imported chat checkpoints through the Rust binary — afbc1162e
- Expose scoped Floor plan lookup to Rust chat tools — fd8246902
- Read the Floor plan graph with the bundled query command — 0c31d77bd
- Route Home Assistant through the Rust tool authorizer — f69328235
- Share Rust plan inspection between the API and tool dispatcher — 255d64a34
- Reconcile Rust gateway parity work with live main — 53f67d117
- docs(gateway-rust): record tool contracts and preview verification — 7efd45405
- fix(gateway-rust): continue saved-settings chat tool rounds — 70dc6ffc7
- fix(gateway-rust): continue saved-settings chat tool rounds — 84cfe1687
- Reconcile current Rust route candidates and the GitHub installation client — 4bbebf492
- Preserve valid chat history checkpoints during Rust projection — 556ee5a1d
- docs(gateway-rust): refresh live API inventory and mappings — 0606e6289
- Preserve valid chat history checkpoints during Rust projection — 1c72d0592
- docs(gateway-rust): refresh live API inventory and mappings — 3af5f99ce
- docs(gateway-rust): refresh the API inventory for current main — 5ead4b644
- Route direct Home Assistant tools through the native chat authorizer — 8937fa9bd
- Wire Home Assistant into authenticated Rust chat turns — 8969d3b5f
- test(gateway): wait for Muse device credentials — f3f464deb
- Preserve array handling in gateway payload parsing — f408dd994
- refactor(gateway,web): generalize duplicated small helpers into shared modules — fd5a9e8a4
- Wire floorplan and plan tools into the authenticated chat dispatcher — d0c2f833d
- Reconcile team chat, transport and contract tests with merged gateway — 661696bd6
- Share MCP alias resolution across the route and registry — 22889d282
- Validate plan integers without discarded defaults and distinguish null polling actions — 7305a8448
- Refresh persona timer and agent settings client source references — beaf81216
- Port guarded floorplan tools, plan creation, MCP naming and work tracking helpers — 2649d5d87
- Support Home Assistant conversation requests and extend tool metadata contracts — 0b2f5f372
- test(gateway-rust): reconcile parity and API inventory with main — 072b7fc40
- Match /api/auth/register HTTP 200 status in binary_parity_routes — 054587f64
- Fix Send futures, port binding, invited_reply projection, and test auth helpers — 938e1fa72
- Implement per-user consent tool approvals, wire new routes/services, and fix handoff steer order — ba1ec2d4c
- Implement Teams passkey route and Teams Microsoft calendar authorization — e33fa68bc
- Implement native browser profiles routes and private live-view viewer tokens — 3a2681644
- Use distinct model call IDs when retrying agent delivery across thread runs — 007e9f171
- Apply the shared notification rule to periodic agent decisions and update tasks — 4af18dc53
- Exercise a supervised team assignment through the restarted gateway binary — c38a60cec
- Deliver explicit agent notifications once and replay owned chat replies across reconnects — debd25812
- Supervise saved agent self-checks and enforce profile scope through chat and provider execution — 805817a47
- Route paired provider accounts by owner and node and recheck bindings on tool access — 098dc9af1
- Route paired provider accounts by owner and node and recheck bindings on tool access — c8be5d2d5
- Bind paired startup and late cleanup to the original connection — aeda74a7e
- Keep persona self-check threads supervised across team deliveries — f21929f06
- fix(loops): reconcile issue #273 fixes with live main — bb65ee090
- Bind paired startup and late cleanup to the original connection — d645f29d8
- Include ACP steering in feedback retry contract traces and drop unused import — 657e44ff3
- Bind paired thread startup and resume to revocable provider sessions — 2d95d185e
- Keep saved-agent direct chat context one-to-one — e1a94c721
- Keep saved-agent direct chat context one-to-one — 60ff2037f
- Update Rust voice transcript contract fixtures — 4f8b73063
- Include current team goal milestones in Rust agent context — 68bcfa162
- Update consent contract fixtures for workflow hooks — 709482488
- Preserve an existing frozen contract cache alongside live builds — 5093cc424
- Include team-room deletion in Rust route contract — 3aa01490a
- Name the composed MCP route dependencies — babf20098
- Route paired provider MCP to scoped Outlook attachments — ee03e7634
- Check paired MCP revocation around live authority lookup — e04206965
- Retire restored contracts for removed architecture route — 4301b6a46
- Validate paired MCP authority at the gateway boundary — d939d254e
- Add revocable scoped MCP leases for paired providers — 40d24e8af
- Clarify the paired provider MCP authentication contract — 4cd6b2299
- Map the composed paired provider startup gap — 4c40d61a0
- Confine paired desktop attachment reads on Windows — 6a807fbeb
- Support authorized Outlook draft attachments from paired projects — 7b6f0f42c
- Confine paired desktop attachment reads on Windows — 65e69d0c1
- Keep Outlook draft validation compatible with strict Clippy — ee5d6a1fc
- Keep Outlook draft validation compatible with strict Clippy — 1a5b8e34c
- Add scoped chunk reads to the paired desktop bridge — 9ce49d3e4
- Match HTML parsing events in email body validation — b766ba633
- Serialize Gmail and IMAP drafts as MIME messages — 129a3f818
- Preserve Outlook draft tool results and mailbox refresh — cd44663e5
- Record composed coverage for Git inventory — 559e8c6c0
- Support read-only Git inventory on older paired devices — dce50bed1
- Match TypeScript email body formatting with differential coverage — 8c178c0b0
- Port native Outlook inbox rule tools — c4db3303c
- Port native Outlook attachment listing and scoped saving — 4f5bea68b
- Require approval for high-risk native Outlook draft tools — 12d9bcb16
- Wire native email tools and port mailbox draft and Outlook operations — 60088d11b
- Exclude Rust unit test fixtures from mounted route inventory — 75293839a
- fix(evidence): restore chat.session/chat.open entries now supported on main — bc196f55b
- fix(loops): zod issue format, milestone persistence, and cancellation parity — dfc4dfedc
- test(rust): add missing ConsentRoutes fields in consent contract test — ab4457b36
- test(rust): fix stale McpToolContext construction in contract tests — 0969b87c8
- test(voice): align transcript effect expectation with relay publish — 805ee91e3
- test(voice): align transcript effect expectation with relay publish — 05a9e9109
- test(contract): cover AcpOwnerEvent::Steering in ACP retry trace (#273) — c5098eebd
- Fix stale schema column count in inventory test — 01c4029d5
- fix(gateway-rust): implement RelayIo open_chat/save_transcript on base ea73811c4 (#273) — 019815bcd
- fix(gateway-rust): drop unsupported chat.open/session evidence, fmt chat_projection (#273) — 1005ed6b9
- Reconcile coverage ledger and enforce supervised handoff authority — 223e4b977
- Reconcile native coverage ledger to live source inventory — f5ed82e3c
- feat(gateway-rust): enforce supervised team handoff authority — c02023330
- feat: nest projects in folders with optional repository — ef86d5c15

## [v0.2.8](https://github.com/Widev-e-U/Jait/releases/tag/v0.2.8) — 2026-12-18

- Add opt-in Windows resource worker with a tray stop switch — 960a19725
- Track loop progress automatically from project files in both gateways — f59f95589
- Initialize steering state in translated compaction fixtures — 15addfb08
- Refresh Rust API inventory from the merged checkout — ee68668a7
- Initialize steering state in compaction recovery fixture — f5b2659bc
- Align device routing test with manual chat notifications — 60d62b47b
- Integrate pending local gateway and client changes — d44ee8e8f
- Use merged room activity summaries and preserve frozen validation caches — ed1d579ec
- Reborrow invocation counters in Code Mode tests — 96afce7f8
- Preserve pending gateway, Code Mode, client and verification work — 89b045215
- Integrate staged Auto provider selection, Wear OS, gateway and contract changes — 6983f8a82
- Pass completed dependency summaries to native plan workers — f3bf69b4f
- Require explicit text scope and checks for saved plan agents — 59ca857ca
- Run approved text plans with owned saved agents — dbe22f9d9
- Verify plan JSON artifacts through scoped file handles — 021cf2712
- Honor native plan worker models and execute check-only tasks — c403aa128
- Refresh route inventory references for the plan changes — 14a27ea44
- Draft owner-scoped plans with native graph validation — 1be0d59da
- Use reviewed plan read permissions in the composed gateway — 8ebfb43aa
- Expose approved plan apply and cleanup with the client response contract — af6d53c5e
- Start approved plan runs through the scoped Rust tool registry — 140995cad
- Fence workflow integration while plan attempts can still run — fb0f422f6
- Release model history borrows before installing a checkpoint — a44eadd88
- Save native chat summaries against durable prompt boundaries — d12a78895
- Expose plan run cancellation and resumption through scoped tools — 920725221
- Fit native chat requests to the model context window — a3521b205
- Replay saved native chat checkpoints with journal validation — f238780ad
- Route legacy browser inspection through the same navigation checks — e55ac047e
- Check the exposed Rust parity tools in the binary catalog — cc77a2010
- Expose floor plan status through the scoped Rust dispatcher — 9c169a62a
- Connect Preview lifecycle tools to the authorized Rust service — 419f65cc8
- Exercise imported chat checkpoints through the Rust binary — afbc1162e
- Expose scoped Floor plan lookup to Rust chat tools — fd8246902
- Read the Floor plan graph with the bundled query command — 0c31d77bd
- Route Home Assistant through the Rust tool authorizer — f69328235
- Share Rust plan inspection between the API and tool dispatcher — 255d64a34
- Reconcile Rust gateway parity work with live main — 53f67d117
- docs(gateway-rust): record tool contracts and preview verification — 7efd45405
- fix(gateway-rust): continue saved-settings chat tool rounds — 70dc6ffc7
- fix(gateway-rust): continue saved-settings chat tool rounds — 84cfe1687
- Reconcile current Rust route candidates and the GitHub installation client — 4bbebf492
- Preserve valid chat history checkpoints during Rust projection — 556ee5a1d
- docs(gateway-rust): refresh live API inventory and mappings — 0606e6289
- Preserve valid chat history checkpoints during Rust projection — 1c72d0592
- docs(gateway-rust): refresh live API inventory and mappings — 3af5f99ce
- docs(gateway-rust): refresh the API inventory for current main — 5ead4b644
- Route direct Home Assistant tools through the native chat authorizer — 8937fa9bd
- Wire Home Assistant into authenticated Rust chat turns — 8969d3b5f
- test(gateway): wait for Muse device credentials — f3f464deb
- Preserve array handling in gateway payload parsing — f408dd994
- refactor(gateway,web): generalize duplicated small helpers into shared modules — fd5a9e8a4
- Wire floorplan and plan tools into the authenticated chat dispatcher — d0c2f833d
- Reconcile team chat, transport and contract tests with merged gateway — 661696bd6
- Share MCP alias resolution across the route and registry — 22889d282
- Validate plan integers without discarded defaults and distinguish null polling actions — 7305a8448
- Refresh persona timer and agent settings client source references — beaf81216
- Port guarded floorplan tools, plan creation, MCP naming and work tracking helpers — 2649d5d87
- Support Home Assistant conversation requests and extend tool metadata contracts — 0b2f5f372
- test(gateway-rust): reconcile parity and API inventory with main — 072b7fc40
- Match /api/auth/register HTTP 200 status in binary_parity_routes — 054587f64
- Fix Send futures, port binding, invited_reply projection, and test auth helpers — 938e1fa72
- Implement per-user consent tool approvals, wire new routes/services, and fix handoff steer order — ba1ec2d4c
- Implement Teams passkey route and Teams Microsoft calendar authorization — e33fa68bc
- Implement native browser profiles routes and private live-view viewer tokens — 3a2681644
- Use distinct model call IDs when retrying agent delivery across thread runs — 007e9f171
- Apply the shared notification rule to periodic agent decisions and update tasks — 4af18dc53
- Exercise a supervised team assignment through the restarted gateway binary — c38a60cec
- Deliver explicit agent notifications once and replay owned chat replies across reconnects — debd25812
- Supervise saved agent self-checks and enforce profile scope through chat and provider execution — 805817a47
- Route paired provider accounts by owner and node and recheck bindings on tool access — 098dc9af1
- Route paired provider accounts by owner and node and recheck bindings on tool access — c8be5d2d5
- Bind paired startup and late cleanup to the original connection — aeda74a7e
- Keep persona self-check threads supervised across team deliveries — f21929f06
- fix(loops): reconcile issue #273 fixes with live main — bb65ee090
- Bind paired startup and late cleanup to the original connection — d645f29d8
- Include ACP steering in feedback retry contract traces and drop unused import — 657e44ff3
- Bind paired thread startup and resume to revocable provider sessions — 2d95d185e
- Keep saved-agent direct chat context one-to-one — e1a94c721
- Keep saved-agent direct chat context one-to-one — 60ff2037f
- Update Rust voice transcript contract fixtures — 4f8b73063
- Include current team goal milestones in Rust agent context — 68bcfa162
- Update consent contract fixtures for workflow hooks — 709482488
- Preserve an existing frozen contract cache alongside live builds — 5093cc424
- Include team-room deletion in Rust route contract — 3aa01490a
- Name the composed MCP route dependencies — babf20098
- Route paired provider MCP to scoped Outlook attachments — ee03e7634
- Check paired MCP revocation around live authority lookup — e04206965
- Retire restored contracts for removed architecture route — 4301b6a46
- Validate paired MCP authority at the gateway boundary — d939d254e
- Add revocable scoped MCP leases for paired providers — 40d24e8af
- Clarify the paired provider MCP authentication contract — 4cd6b2299
- Map the composed paired provider startup gap — 4c40d61a0
- Confine paired desktop attachment reads on Windows — 6a807fbeb
- Support authorized Outlook draft attachments from paired projects — 7b6f0f42c
- Confine paired desktop attachment reads on Windows — 65e69d0c1
- Keep Outlook draft validation compatible with strict Clippy — ee5d6a1fc
- Keep Outlook draft validation compatible with strict Clippy — 1a5b8e34c
- Add scoped chunk reads to the paired desktop bridge — 9ce49d3e4
- Match HTML parsing events in email body validation — b766ba633
- Serialize Gmail and IMAP drafts as MIME messages — 129a3f818
- Preserve Outlook draft tool results and mailbox refresh — cd44663e5
- Record composed coverage for Git inventory — 559e8c6c0
- Support read-only Git inventory on older paired devices — dce50bed1
- Match TypeScript email body formatting with differential coverage — 8c178c0b0
- Port native Outlook inbox rule tools — c4db3303c
- Port native Outlook attachment listing and scoped saving — 4f5bea68b
- Require approval for high-risk native Outlook draft tools — 12d9bcb16
- Wire native email tools and port mailbox draft and Outlook operations — 60088d11b
- Exclude Rust unit test fixtures from mounted route inventory — 75293839a
- fix(evidence): restore chat.session/chat.open entries now supported on main — bc196f55b
- fix(loops): zod issue format, milestone persistence, and cancellation parity — dfc4dfedc
- test(rust): add missing ConsentRoutes fields in consent contract test — ab4457b36
- test(rust): fix stale McpToolContext construction in contract tests — 0969b87c8
- test(voice): align transcript effect expectation with relay publish — 805ee91e3
- test(voice): align transcript effect expectation with relay publish — 05a9e9109
- test(contract): cover AcpOwnerEvent::Steering in ACP retry trace (#273) — c5098eebd
- Fix stale schema column count in inventory test — 01c4029d5
- fix(gateway-rust): implement RelayIo open_chat/save_transcript on base ea73811c4 (#273) — 019815bcd
- fix(gateway-rust): drop unsupported chat.open/session evidence, fmt chat_projection (#273) — 1005ed6b9
- Reconcile coverage ledger and enforce supervised handoff authority — 223e4b977
- Reconcile native coverage ledger to live source inventory — f5ed82e3c
- feat(gateway-rust): enforce supervised team handoff authority — c02023330
- feat: nest projects in folders with optional repository — ef86d5c15

## [v0.2.7](https://github.com/Widev-e-U/Jait/releases/tag/v0.2.7) — 2026-12-17

- Cover manual chat alerts and the saved-agent summary fallback — 34b87a3c
- Verify reply navigation through notification history — 40208de0
- Restore chat alerts and audible Android question and approval notifications — d3946ba0

## [v0.2.6](https://github.com/Widev-e-U/Jait/releases/tag/v0.2.6) — 2026-12-16

- test: align voice approval, thread and panel tests with main and record Code Mode inventory — fd46b245d
- feat(gateway): support isolated MCP Code Mode across Jait providers — dac2d25eb
- Show Approve forever as muted text on the left of consent actions — 966fa1101
- chore(contracts): refresh pending gateway inventory without new verified claims — 2e4e463b9
- feat: separate chat supervision from threads and save scoped outgoing approvals — cb29376f2
- feat(gateway-rust): synchronize Matrix reactions and redactions through Ruma — 5d4fe417c
- Fix agent self-check recovery and mobile controls, refresh usage reports and update gateway contracts — 57cc0263e
- test(gateway-rust): measure API mappings against one completed Cargo run — 8332a24a5
- test(gateway-rust): exercise managed Chromium through a private gateway — 38a467d6c
- test(gateway-rust): check ACP terminal replay and record live browser turns — ebe69af98
- fix(gateway-rust): set the private Chromium startup page through container policy — be9c3e638
- fix(web): balance mobile header and composer spacing and transcription controls — 6ef0379c5
- feat(gateway-rust): launch private browser profile setup in managed containers — 3867a65cd
- fix(usage): handle Codex connection failures and preserve saved usage — 72ba3eb0d
- feat(chat): persist compaction checkpoints across turns and restarts — f1858f35b
- fix(agents): fall back to the assigned model for System One self-checks — 2b2ebb557
- Serve legacy-device Git inventory via fixed read-only commands — d295438d6
- Record binary test evidence for persona self-check and teams calendar authorization — 41a9a4e19
- Route private browser profile live view through the viewer proxy and revoke relayed sockets when the grant ends — cc5b7364f
- Use service-specific emoji artwork in messenger and clamp the reaction bar to the viewport — 0e3169cc8
- Remove the team activity header from chat and simplify loop goal placement — 92dff226c
- Notify agents in chat when their 30-minute self-check fails and check every agent each tick — d7fbb2147

## [v0.2.5](https://github.com/Widev-e-U/Jait/releases/tag/v0.2.5) — 2026-12-14

- Exercise voice Assist with a live chat and approval callback — e08758811
- Apply Rust formatting to gateway changes — 1a2dab7e3
- Show team activity in chat rows, refine loop progress and handoffs, and extend Rust gateway services and consent — ffeb93015
- Update tool approvals, agent panels, composer, prompts and voice assistance — a055a7e27
- Expand source review contracts and downgrade stale coverage claims — a14918a2b
- Keep milestone segments visible while measuring current work — 3745194c6
- Enforce context-filtered MCP dispatch and individual ACP terminal consent — 0ea2a4088
- Match serialized Rust loop measurements and checkpoint field order to the shared schema — 0570085f8
- Integrate deployed browser profiles, calendar, notifications, team updates and gateway changes — 6514a3330
- Track per-user tool approval routes and settings requests in Rust API inventory — 4a6e6b7af
- Use the gateway nullable object schema for loop measurements — ecda11675
- Show responsive loop progress, measured work and reviewable finish conditions in chat — ffbc71bd8
- Track browser profile routes, Teams passkey and calendar authorization in Rust parity inventory — 98fab1029
- Explain and test scoped Git inventory refusal on legacy devices — 30241cf8b
- Exercise ACP rejection and approval through the isolated Rust browser smoke — 16f7a0572
- Allow explicit operator ACP configuration in isolated manual Rust smoke runs — 817ab3a6d
- Verify streamed tool approval and terminal events in the Rust browser smoke test — 7163fa286
- Track persona self-check startup and timer in the gateway API inventory — 0426f4091
- Include local gateway, agent recovery, and web updates — 3658c9084
- Report exact source review case drift — e0d9731af
- perf(release): use faster Windows installer compression — 358fe1a77
- Apply saved theme before startup paint — 6657d3a38

## [v0.2.4](https://github.com/Widev-e-U/Jait/releases/tag/v0.2.4) — 2026-12-14

- perf(release): use faster Windows installer compression — 358fe1a77
- Apply saved theme before startup paint — 6657d3a38

## [v0.2.3](https://github.com/Widev-e-U/Jait/releases/tag/v0.2.3) — 2026-12-13

- Allow explicit sub-package versions for releases — b795b5fcf

Publishes the shared package required by the gateway so the signed Android update can reach phones.

## [v0.2.2](https://github.com/Widev-e-U/Jait/releases/tag/v0.2.2) — 2026-12-13

- feat: refine chat notifications and update gateway integrations — d9684d9ec
- Capture v0.2.1 interfaces from committed source — 1babc54aa
- Include indexed provider usage in the message schema test — 48b9aa5e6
- Verify the shared provider loading indicator in the composer — 8bffda9c2
- Update Rust question contract fixtures for private resume state — c45c8eb4c
- Fix Android header insets and update provider controls and Rust gateway contracts — dbbd0cc55
- Serve deferred thread context flow in the Rust gateway — 30c135f82
- Use model-specific ACP reasoning options, scroll long chat rails independently and ignore local coverage snapshots — 5327937a9
- Update voice sessions, provider selection, Android startup and mobile loading states — 9dcd9173a
- Index provider usage, retry failed provider loads and defer bulky transcript details — 3c30a8b48
- test(deploy): expect all native contract failures to be reported — b22200b05
- fix(android): prevent crashes during WebView startup — 0c2afd0b5
- docs(gateway-rust): reconcile native coverage ledger to 505-path inventory — ea73811c4
- fix(gateway-rust): await supervised handoff runtime-mode stamp — 987f9f027
- feat(gateway-rust): voice chat.open/session handling with inventory evidence — b568bc14e
- feat(gateway-rust): enforce supervised team-handoff authority — e44ce7373
- refactor(gateway-rust): remove dead code flagged by strict clippy — 500b5530e
- fix(gateway-rust): match Fastify bodyless GET/HEAD/TRACE body parsing — 306bdecdb
- test(chat): allow additional sub-agent context in render check — 5d4dca0df
- fix(providers): bound auth probes and show provider rechecks — 9d001aed7
- fix(chat): reopen agent chats that were moved into projects — 8e41af362
- fix(gateway): keep completed follow-up turns settled — 8e6456914
- Enforce exact tool scope in Rust consent executor — 73e1fb913
- Finish agent-chat opening spinner follow-ups — 5e41ac0d3
- Restore checkpointed work onto merged main — 2ca300cd1
- Fix merged chat loop-runtime wiring in chat.rs — 6b81698a6
- fix(user-questions): room owner decides room-linked answers, fail-closed (#271) — e6a82a114
- Allow approved team messages from agent direct chats — 40668363d
- fix(user-questions): let room owner answer member-asked questions (#271) — 4d69c1128
- fix(gateway-rust): gate Unix skill filesystem imports — f3a73379e
- feat(gateway-rust): provision the Windows skill store securely — 4110b40a2
- Preserve stored tool and consent scope on native team handoffs — 8c94f9879
- Recover transient native provider stream failures — 627393a20
- Enforce ownership in native team delivery and milestone checks — 77f85dc28
- fix(gateway-rust): resolve the Windows user profile during startup — bd2e7d327
- fix(gateway-rust): repair the Unix path guard test fixture — 6acab8f62
- fix(gateway-rust): enforce database ownership on Windows — 2e9851e9b
- test(gateway-rust): follow SQLite schema size in adapter checks — 69acaef5b
- Retry transient native HTTP provider failures — e8153eee7
- Anchor Windows project file tools to directory handles — 9e099d61f
- Keep reviewed scanner staging private on Windows — 1f66741ed
- Fix Rust gateway steering Clippy findings — 8d92d4011
- Apply native HTTP chat steering at model boundaries — e961f92c8
- Keep ACP steering open through follow-up prompts — 8ac212fc2
- Route active ACP steering through owned Rust chat turns — 177d66935
- Carry the thread resume and milestone authority regressions — 51a8bbc93
- Add the Windows ConPTY backend for OpenCode login — 935389b2b
- Keep security scanner process deadlines portable — c614e9064
- Use the owning checkout for preview test sockets — cb9078995
- Compile host software snapshots only where descriptor checks are supported — 1fe92eb6d
- Add the Windows ConPTY backend for OpenCode login — 656a234d2
- Keep security scanner process deadlines portable — cb21cc13a
- Use the owning checkout for preview test sockets — e2af56054
- Compile host software snapshots only where descriptor checks are supported — 5b57271bc
- Restore the frozen Rust gateway suite fixes on the portability branch — 58d03a4d1
- Allow simultaneous requests on the Rust ACP connection — 7aa6a44e4
- Cover detached ACP question cancellation and project moves — e0c9179fd
- Resume detached Rust ACP questions on the owning chat — 10ca0db35
- Use portable gateway hostname lookup and align Linux loop guard gating — e42127acc
- Restore Rust formatting and clear loop finish lint — da7bc0f5e
- Use portable gateway hostname lookup and align Linux loop guard gating — f6f5ce945
- Show safe OpenAI-compatible credential errors in Rust chat — 48dab2008
- Scope ACP question access to the active chat turn — 028a6a417
- Compose the native gateway for Linux desktop hosting — 059e94309
- Use the room owner in the approval route test — 100fde7c8
- Resume team work when assigned milestones remain open — fa48de9d2
- Show the linked work thread status on chat messages — ad969f658
- Release the gateway database lock when the last owner drops — f88aaab2f
- Mount scoped MCP question tools in Rust gateway — 6e6fb35a9
- Serve compact chat and thread transcripts in the Rust gateway — ced217a92
- Keep accepted terminal continuations under queue backpressure — 611582bf7
- test(rust): cover terminal continuation after a busy chat — 7897127e3
- Resume idle Rust chats after owned background commands exit — c732fa02a
- Drain Rust background command receipts before gateway shutdown — 105dc78d3
- Apply Rust formatting to parity baseline — 5407f6870
- Keep hidden Rust chat turn streams in their own history rows — a73ef3f1c
- Restore saved terminal receipts to Rust loop context — b8186afdc
- Persist Rust chat terminal settlement receipts — a3beb2d4e
- Include tracked terminal references in Rust loop turns — cc68bcab4
- Wake saved Rust chat loops when terminal watchers close — 374be8707
- Dispatch saved Rust chat loop continuations — 808198d25
- Preserve explicit native provider on system notifications — 9638b5289
- Account for completed Rust loop turns by session — dee779f3d
- Review Rust loop continuations with the configured decision provider — 0b51c2f9e
- Refresh the source API inventory from the live reference — e14a100c8
- Track yielded commands in the Rust terminal host — 3611bdc6a
- refactor(web): team-room question card uses shared submit/cancel helpers (#271) — 195826353
- test(team): cover team-room Q&A outcomes, snapshot and passive post (#271) — 759889a59
- feat(gateway-rust): persist loop continuation decisions and execution waits — 32f479885
- feat(team): surface user.ask approvals in the team room — ec2a41b82
- fix(gateway-rust): carry hidden chat continuation notifications — 31b55befb
- Keep route and WebSocket inventory checks aligned with the reference — bbd2b7187
- Keep channel database work off the async runtime and exercise floorplan updates — 5351c635e
- fix(gateway): preserve scalar types when pruning tool schemas past the depth cap — 41ec89c39
- fix: resolve strict clippy lints and refresh coverage docs — 596952fb7
- Port project.assign_repository to the reference detect-or-create contract — de66dc2b1
- docs: record native terminal.exit test evidence — 813d057ca
- docs: correct gateway-rust coverage audit numbers — da46d1c19
- gateway-rust: wait on blocking questions and notify goal-loop turns — 8d1f03f2c
- gateway-rust: record turn end on the chat loop (reference chat-loops.ts:455-500) — 1f2d16e31
- parity: port loop turn budget and steering instructions — 9d48e99cf
- Add native floorplan routes to Rust gateway — 7f37a0e91
- fix(contracts): declare fake-timers for Vitest contract fixtures — ffc1b01c4
- fix(gateway-rust): restore architecture route module deleted by rustfmt — 7c1ff697f
- fix(contracts): keep total coverage binding across a measurement toolchain change — 9c7bcd8b8
- fix(contracts): keep total coverage binding across a measurement toolchain change — 77306a21b
- parity: retire the architecture route, service and diagram tool — 90766623e
- fix(contracts): read the coverage gate's expected toolchain from the installed packages — 8c2a3e59f
- fix(contracts): read the coverage gate's expected toolchain from the installed packages — ac4bc1347
- docs: record project tool policy mismatch against reference — af424b11a
- docs: add tool surface parity gap register — e09a8b3be
- tools: sync loop and messenger declarations with reference metadata — 856eabeb9
- chore(gateway-rust): record requested local checkpoint cleanup — 1c08f5f9a
- chore(gateway-rust): record remaining gated claim checkpoint — 303beb110
- wip(gateway-rust): preserve migration reconciliation and harness work — 06ae140f2
- chore(gateway-rust): checkpoint pending migration acceptance work — 687f21ee6
- fix(gateway-rust): repair current prompt and OAuth parity drift — 31076dec3
- fix(gateway-rust): align notification and title reference contracts — c469d60b7

## [v0.2.1](https://github.com/Widev-e-U/Jait/releases/tag/v0.2.1) — 2026-12-13

- Include indexed provider usage in the message schema test — 48b9aa5e6
- Verify the shared provider loading indicator in the composer — 8bffda9c2
- Update Rust question contract fixtures for private resume state — c45c8eb4c
- Fix Android header insets and update provider controls and Rust gateway contracts — dbbd0cc55
- Serve deferred thread context flow in the Rust gateway — 30c135f82
- Use model-specific ACP reasoning options, scroll long chat rails independently and ignore local coverage snapshots — 5327937a9
- Update voice sessions, provider selection, Android startup and mobile loading states — 9dcd9173a
- Index provider usage, retry failed provider loads and defer bulky transcript details — 3c30a8b48
- test(deploy): expect all native contract failures to be reported — b22200b05
- fix(android): prevent crashes during WebView startup — 0c2afd0b5
- docs(gateway-rust): reconcile native coverage ledger to 505-path inventory — ea73811c4
- fix(gateway-rust): await supervised handoff runtime-mode stamp — 987f9f027
- feat(gateway-rust): voice chat.open/session handling with inventory evidence — b568bc14e
- feat(gateway-rust): enforce supervised team-handoff authority — e44ce7373
- refactor(gateway-rust): remove dead code flagged by strict clippy — 500b5530e
- fix(gateway-rust): match Fastify bodyless GET/HEAD/TRACE body parsing — 306bdecdb
- test(chat): allow additional sub-agent context in render check — 5d4dca0df
- fix(providers): bound auth probes and show provider rechecks — 9d001aed7
- fix(chat): reopen agent chats that were moved into projects — 8e41af362
- fix(gateway): keep completed follow-up turns settled — 8e6456914
- Enforce exact tool scope in Rust consent executor — 73e1fb913
- Finish agent-chat opening spinner follow-ups — 5e41ac0d3
- Restore checkpointed work onto merged main — 2ca300cd1
- Fix merged chat loop-runtime wiring in chat.rs — 6b81698a6
- fix(user-questions): room owner decides room-linked answers, fail-closed (#271) — e6a82a114
- Allow approved team messages from agent direct chats — 40668363d
- fix(user-questions): let room owner answer member-asked questions (#271) — 4d69c1128
- fix(gateway-rust): gate Unix skill filesystem imports — f3a73379e
- feat(gateway-rust): provision the Windows skill store securely — 4110b40a2
- Preserve stored tool and consent scope on native team handoffs — 8c94f9879
- Recover transient native provider stream failures — 627393a20
- Enforce ownership in native team delivery and milestone checks — 77f85dc28
- fix(gateway-rust): resolve the Windows user profile during startup — bd2e7d327
- fix(gateway-rust): repair the Unix path guard test fixture — 6acab8f62
- fix(gateway-rust): enforce database ownership on Windows — 2e9851e9b
- test(gateway-rust): follow SQLite schema size in adapter checks — 69acaef5b
- Retry transient native HTTP provider failures — e8153eee7
- Anchor Windows project file tools to directory handles — 9e099d61f
- Keep reviewed scanner staging private on Windows — 1f66741ed
- Fix Rust gateway steering Clippy findings — 8d92d4011
- Apply native HTTP chat steering at model boundaries — e961f92c8
- Keep ACP steering open through follow-up prompts — 8ac212fc2
- Route active ACP steering through owned Rust chat turns — 177d66935
- Carry the thread resume and milestone authority regressions — 51a8bbc93
- Add the Windows ConPTY backend for OpenCode login — 935389b2b
- Keep security scanner process deadlines portable — c614e9064
- Use the owning checkout for preview test sockets — cb9078995
- Compile host software snapshots only where descriptor checks are supported — 1fe92eb6d
- Add the Windows ConPTY backend for OpenCode login — 656a234d2
- Keep security scanner process deadlines portable — cb21cc13a
- Use the owning checkout for preview test sockets — e2af56054
- Compile host software snapshots only where descriptor checks are supported — 5b57271bc
- Restore the frozen Rust gateway suite fixes on the portability branch — 58d03a4d1
- Allow simultaneous requests on the Rust ACP connection — 7aa6a44e4
- Cover detached ACP question cancellation and project moves — e0c9179fd
- Resume detached Rust ACP questions on the owning chat — 10ca0db35
- Use portable gateway hostname lookup and align Linux loop guard gating — e42127acc
- Restore Rust formatting and clear loop finish lint — da7bc0f5e
- Use portable gateway hostname lookup and align Linux loop guard gating — f6f5ce945
- Show safe OpenAI-compatible credential errors in Rust chat — 48dab2008
- Scope ACP question access to the active chat turn — 028a6a417
- Compose the native gateway for Linux desktop hosting — 059e94309
- Use the room owner in the approval route test — 100fde7c8
- Resume team work when assigned milestones remain open — fa48de9d2
- Show the linked work thread status on chat messages — ad969f658
- Release the gateway database lock when the last owner drops — f88aaab2f
- Mount scoped MCP question tools in Rust gateway — 6e6fb35a9
- Serve compact chat and thread transcripts in the Rust gateway — ced217a92
- Keep accepted terminal continuations under queue backpressure — 611582bf7
- test(rust): cover terminal continuation after a busy chat — 7897127e3
- Resume idle Rust chats after owned background commands exit — c732fa02a
- Drain Rust background command receipts before gateway shutdown — 105dc78d3
- Apply Rust formatting to parity baseline — 5407f6870
- Keep hidden Rust chat turn streams in their own history rows — a73ef3f1c
- Restore saved terminal receipts to Rust loop context — b8186afdc
- Persist Rust chat terminal settlement receipts — a3beb2d4e
- Include tracked terminal references in Rust loop turns — cc68bcab4
- Wake saved Rust chat loops when terminal watchers close — 374be8707
- Dispatch saved Rust chat loop continuations — 808198d25
- Preserve explicit native provider on system notifications — 9638b5289
- Account for completed Rust loop turns by session — dee779f3d
- Review Rust loop continuations with the configured decision provider — 0b51c2f9e
- Refresh the source API inventory from the live reference — e14a100c8
- Track yielded commands in the Rust terminal host — 3611bdc6a
- refactor(web): team-room question card uses shared submit/cancel helpers (#271) — 195826353
- test(team): cover team-room Q&A outcomes, snapshot and passive post (#271) — 759889a59
- feat(gateway-rust): persist loop continuation decisions and execution waits — 32f479885
- feat(team): surface user.ask approvals in the team room — ec2a41b82
- fix(gateway-rust): carry hidden chat continuation notifications — 31b55befb
- Keep route and WebSocket inventory checks aligned with the reference — bbd2b7187
- Keep channel database work off the async runtime and exercise floorplan updates — 5351c635e
- fix(gateway): preserve scalar types when pruning tool schemas past the depth cap — 41ec89c39
- fix: resolve strict clippy lints and refresh coverage docs — 596952fb7
- Port project.assign_repository to the reference detect-or-create contract — de66dc2b1
- docs: record native terminal.exit test evidence — 813d057ca
- docs: correct gateway-rust coverage audit numbers — da46d1c19
- gateway-rust: wait on blocking questions and notify goal-loop turns — 8d1f03f2c
- gateway-rust: record turn end on the chat loop (reference chat-loops.ts:455-500) — 1f2d16e31
- parity: port loop turn budget and steering instructions — 9d48e99cf
- Add native floorplan routes to Rust gateway — 7f37a0e91
- fix(contracts): declare fake-timers for Vitest contract fixtures — ffc1b01c4
- fix(gateway-rust): restore architecture route module deleted by rustfmt — 7c1ff697f
- fix(contracts): keep total coverage binding across a measurement toolchain change — 9c7bcd8b8
- fix(contracts): keep total coverage binding across a measurement toolchain change — 77306a21b
- parity: retire the architecture route, service and diagram tool — 90766623e
- fix(contracts): read the coverage gate's expected toolchain from the installed packages — 8c2a3e59f
- fix(contracts): read the coverage gate's expected toolchain from the installed packages — ac4bc1347
- docs: record project tool policy mismatch against reference — af424b11a
- docs: add tool surface parity gap register — e09a8b3be
- tools: sync loop and messenger declarations with reference metadata — 856eabeb9
- chore(gateway-rust): record requested local checkpoint cleanup — 1c08f5f9a
- chore(gateway-rust): record remaining gated claim checkpoint — 303beb110
- wip(gateway-rust): preserve migration reconciliation and harness work — 06ae140f2
- chore(gateway-rust): checkpoint pending migration acceptance work — 687f21ee6
- fix(gateway-rust): repair current prompt and OAuth parity drift — 31076dec3
- fix(gateway-rust): align notification and title reference contracts — c469d60b7

## [v0.2.0](https://github.com/Widev-e-U/Jait/releases/tag/v0.2.0) — 2026-12-13

- test(deploy): expect all native contract failures to be reported — b22200b05
- fix(android): prevent crashes during WebView startup — 0c2afd0b5
- test(chat): allow additional sub-agent context in render check — 5d4dca0df
- fix(providers): bound auth probes and show provider rechecks — 9d001aed7
- fix(chat): reopen agent chats that were moved into projects — 8e41af362
- fix(gateway): keep completed follow-up turns settled — 8e6456914
- Enforce exact tool scope in Rust consent executor — 73e1fb913
- Finish agent-chat opening spinner follow-ups — 5e41ac0d3
- Restore checkpointed work onto merged main — 2ca300cd1
- Fix merged chat loop-runtime wiring in chat.rs — 6b81698a6
- fix(user-questions): room owner decides room-linked answers, fail-closed (#271) — e6a82a114
- Allow approved team messages from agent direct chats — 40668363d
- fix(user-questions): let room owner answer member-asked questions (#271) — 4d69c1128
- fix(gateway-rust): gate Unix skill filesystem imports — f3a73379e
- feat(gateway-rust): provision the Windows skill store securely — 4110b40a2
- Preserve stored tool and consent scope on native team handoffs — 8c94f9879
- Recover transient native provider stream failures — 627393a20
- Enforce ownership in native team delivery and milestone checks — 77f85dc28
- fix(gateway-rust): resolve the Windows user profile during startup — bd2e7d327
- fix(gateway-rust): repair the Unix path guard test fixture — 6acab8f62
- fix(gateway-rust): enforce database ownership on Windows — 2e9851e9b
- test(gateway-rust): follow SQLite schema size in adapter checks — 69acaef5b
- Retry transient native HTTP provider failures — e8153eee7
- Anchor Windows project file tools to directory handles — 9e099d61f
- Keep reviewed scanner staging private on Windows — 1f66741ed
- Fix Rust gateway steering Clippy findings — 8d92d4011
- Apply native HTTP chat steering at model boundaries — e961f92c8
- Keep ACP steering open through follow-up prompts — 8ac212fc2
- Route active ACP steering through owned Rust chat turns — 177d66935
- Carry the thread resume and milestone authority regressions — 51a8bbc93
- Add the Windows ConPTY backend for OpenCode login — 935389b2b
- Keep security scanner process deadlines portable — c614e9064
- Use the owning checkout for preview test sockets — cb9078995
- Compile host software snapshots only where descriptor checks are supported — 1fe92eb6d
- Add the Windows ConPTY backend for OpenCode login — 656a234d2
- Keep security scanner process deadlines portable — cb21cc13a
- Use the owning checkout for preview test sockets — e2af56054
- Compile host software snapshots only where descriptor checks are supported — 5b57271bc
- Restore the frozen Rust gateway suite fixes on the portability branch — 58d03a4d1
- Allow simultaneous requests on the Rust ACP connection — 7aa6a44e4
- Cover detached ACP question cancellation and project moves — e0c9179fd
- Resume detached Rust ACP questions on the owning chat — 10ca0db35
- Use portable gateway hostname lookup and align Linux loop guard gating — e42127acc
- Restore Rust formatting and clear loop finish lint — da7bc0f5e
- Use portable gateway hostname lookup and align Linux loop guard gating — f6f5ce945
- Show safe OpenAI-compatible credential errors in Rust chat — 48dab2008
- Scope ACP question access to the active chat turn — 028a6a417
- Compose the native gateway for Linux desktop hosting — 059e94309
- Use the room owner in the approval route test — 100fde7c8
- Resume team work when assigned milestones remain open — fa48de9d2
- Show the linked work thread status on chat messages — ad969f658
- Release the gateway database lock when the last owner drops — f88aaab2f
- Mount scoped MCP question tools in Rust gateway — 6e6fb35a9
- Serve compact chat and thread transcripts in the Rust gateway — ced217a92
- Keep accepted terminal continuations under queue backpressure — 611582bf7
- test(rust): cover terminal continuation after a busy chat — 7897127e3
- Resume idle Rust chats after owned background commands exit — c732fa02a
- Drain Rust background command receipts before gateway shutdown — 105dc78d3
- Apply Rust formatting to parity baseline — 5407f6870
- Keep hidden Rust chat turn streams in their own history rows — a73ef3f1c
- Restore saved terminal receipts to Rust loop context — b8186afdc
- Persist Rust chat terminal settlement receipts — a3beb2d4e
- Include tracked terminal references in Rust loop turns — cc68bcab4
- Wake saved Rust chat loops when terminal watchers close — 374be8707
- Dispatch saved Rust chat loop continuations — 808198d25
- Preserve explicit native provider on system notifications — 9638b5289
- Account for completed Rust loop turns by session — dee779f3d
- Review Rust loop continuations with the configured decision provider — 0b51c2f9e
- Refresh the source API inventory from the live reference — e14a100c8
- Track yielded commands in the Rust terminal host — 3611bdc6a
- refactor(web): team-room question card uses shared submit/cancel helpers (#271) — 195826353
- test(team): cover team-room Q&A outcomes, snapshot and passive post (#271) — 759889a59
- feat(gateway-rust): persist loop continuation decisions and execution waits — 32f479885
- feat(team): surface user.ask approvals in the team room — ec2a41b82
- fix(gateway-rust): carry hidden chat continuation notifications — 31b55befb
- Keep route and WebSocket inventory checks aligned with the reference — bbd2b7187
- Keep channel database work off the async runtime and exercise floorplan updates — 5351c635e
- fix(gateway): preserve scalar types when pruning tool schemas past the depth cap — 41ec89c39
- fix: resolve strict clippy lints and refresh coverage docs — 596952fb7
- Port project.assign_repository to the reference detect-or-create contract — de66dc2b1
- docs: record native terminal.exit test evidence — 813d057ca
- docs: correct gateway-rust coverage audit numbers — da46d1c19
- gateway-rust: wait on blocking questions and notify goal-loop turns — 8d1f03f2c
- gateway-rust: record turn end on the chat loop (reference chat-loops.ts:455-500) — 1f2d16e31
- parity: port loop turn budget and steering instructions — 9d48e99cf
- Add native floorplan routes to Rust gateway — 7f37a0e91
- fix(contracts): declare fake-timers for Vitest contract fixtures — ffc1b01c4
- fix(gateway-rust): restore architecture route module deleted by rustfmt — 7c1ff697f
- fix(contracts): keep total coverage binding across a measurement toolchain change — 9c7bcd8b8
- fix(contracts): keep total coverage binding across a measurement toolchain change — 77306a21b
- parity: retire the architecture route, service and diagram tool — 90766623e
- fix(contracts): read the coverage gate's expected toolchain from the installed packages — 8c2a3e59f
- fix(contracts): read the coverage gate's expected toolchain from the installed packages — ac4bc1347
- docs: record project tool policy mismatch against reference — af424b11a
- docs: add tool surface parity gap register — e09a8b3be
- tools: sync loop and messenger declarations with reference metadata — 856eabeb9
- chore(gateway-rust): record requested local checkpoint cleanup — 1c08f5f9a
- chore(gateway-rust): record remaining gated claim checkpoint — 303beb110
- wip(gateway-rust): preserve migration reconciliation and harness work — 06ae140f2
- chore(gateway-rust): checkpoint pending migration acceptance work — 687f21ee6
- fix(gateway-rust): repair current prompt and OAuth parity drift — 31076dec3
- fix(gateway-rust): align notification and title reference contracts — c469d60b7

Android startup now keeps the WebView compatibility screen available if Android cannot initialize its WebView. The splash screen also dismisses without modifying listeners during a page-load event.

## [v0.1.999](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.999) — 2026-12-11

- tools: sync loop and messenger declarations with reference metadata — e82e0afc7
- team_chat: match reference tool declaration exactly — c78ea6bdd
- test(gateway): make the ACP launcher and web tool fixtures environment independent — d753fad7f
- style(contracts): apply rustfmt to the contract test crate — 2fd5fdc8b
- fix(contracts): include the newer user_settings columns in the migration corpus — 9aaa60731
- fix(contracts): recognise the notification prompt by its subject phrase — 8a8ff0ec1
- fix(ci): resolve the coverage provider's scoped istanbul instrumenter — 030627327

Rebuilt pipeline release so fresh desktop and Android installers are published; no application code changes since v0.1.998.

## [v0.1.998](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.998) — 2026-12-11

- fix(ci): sign-check Android APKs with the installed build-tools version — 93a576fa8
- chore: drop stray terminal artifact committed under the chat source tree — f599d15c7
- feat: land pending team chat, floor plan, and terminal work — 0e7191d11
- Add floor plans to every project, replacing the architecture page — a19f11468
- gateway-rust: correct stale coverage tallies and preflight claim in README — 6f6eb637d

## [v0.1.997](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.997) — 2026-12-11

- fix(release): drop --minWorkers, which vitest 5 rejects — 19a8a1c67
- feat(web): resizable side panels, panel-width persistence, and queue steering polish — 5c3649314
- Verify owner stream snapshot and live continuation — ef32ba0ad
- fix(gateway-rust): stop terminal surfaces before scheduler shutdown — de0e7e2ce
- feat: interactive provider login terminal, retries, and thread tooling — a6fc7ac53
- Make chat message rail markers closer and longer — 37140893d
- fix(gateway-rust): align binary tests with Node ask-mode and goal behaviour — 40ee92458
- docs(gateway-rust): correct scheduler terminal note and ledger status in README — e30c03a87
- docs(gateway-rust): reconcile native-coverage ledger to 462 reference paths — 7c4b88fa7
- feat(gateway-rust): share session terminals with MCP and scheduler — 7537381de
- style(gateway-rust): rustfmt chat cancel frame and thread router contract — 2fe7b13a7
- feat(gateway-rust): share session terminals and mirror execute shape — 82e30d7ed
- feat(gateway-rust): wire saved-loop checks through settings chat gate — 76338a52a
- fix(gateway-rust): use enumerate in record_interrupted_tools — fb2e78d0e
- test(gateway-rust): drop dead session.closed inventory candidate — cb564cf04
- feat: messenger-style threads/persona UI, gateway steering and loop work, wear updates — e474460d3
- feat(gateway-rust): run saved loop checks through the consent gate — ae682e1f0
- test(gateway-rust): map messenger WS bridge frames to black-box tests — aef786792
- fix(gateway-rust): model execution-session recovery starts and regenerate API inventory — 7166887e4
- fix(gateway-rust): review executionSessionsFor mounts and drifted client counts in inventory tooling — 9092475c7
- feat(gateway-rust): native DELETE /api/team-rooms/{id} with queued-delivery refusal — c6841af17
- fix(gateway-rust): make team-room writes fail closed instead of swallowing errors — 89a25fbe2
- fix(gateway-rust): make team-room delete transactional and fail-closed — 775fcfe05
- feat: agent active threads, durable thread recovery, execution sessions, meeting and wear updates — a5318544f
- fix(web): preserve #max/#xhigh reasoning effort in selector and settings — 7e6b452bb
- fix(gateway): carry reasoning effort from #variant through Messages, threads, and sub-agents — 87e067977
- fix(web): preserve #max/#xhigh reasoning effort in selector and settings — cc0105879
- feat: direct-chat agent notifications, solo-talk team guards, team-chat drag/delete, liveliness fixes — 587cc96b5
- Current gateway, UI and provider work; JavaScript local-deploy controller — 0382a1426
- fix(gateway): continue unfinished turns and surface halted agent deliveries — 17a6047b7
- fix(gateway): continue unfinished turns and surface halted agent deliveries — a7235d1aa
- Remove duplicate provider registry import after merge — 852ed5377
- Isolate notification summaries in persona session tests — 9da2f4916
- Verify parent chat icon spacing around the expand button — 484a847bd
- Save open web, mobile, and gateway changes — 03f5d37ca
- fix(gateway-rust): enforce source-complete migration audits — ad962c355
- feat(gateway-rust): port Messenger sender artwork metadata — 62301b428
- refactor(gateway-rust): revalidate captured commands after admission — 794721c1b
- refactor(gateway-rust): admit host effects through tool consent — feaa79d47
- fix(gateway-rust): persist saved loop milestone checkpoints — 57d0bd4d8
- fix(gateway-rust): dispatch saved loop checkpoints through monitored chat tools — 38a78264f
- fix(gateway-rust): bind loop reviews to saved verification — 7e9cd794f
- fix(gateway-rust): pin the workspace for protected-file capture — d01dd2213
- fix(gateway-rust): validate and bind monitored loop checkpoints — 0b92ddf0c
- docs(gateway-rust): record checked loop control evidence — 02b9aec1a
- fix(gateway-rust): preserve owner state across loop controls — 80cabaa13
- feat(gateway-rust): load installed skills for composed chat turns — 242d4fba5
- docs(gateway-rust): record protected test file capture evidence — 910d8b9ff
- feat(gateway-rust): capture protected files for checked goals — 4f032c98f
- docs(gateway-rust): record loop check configuration parity evidence — f9ef42350
- docs(gateway-rust): refresh public auth method inventory evidence — ce4bed29d
- fix(gateway-rust): normalize saved loop check configuration — d569e13fd
- fix(gateway-rust): serve cached metadata in provider listings — 0e9b6c93f
- test(gateway-rust): cover public auth method endpoints — f44e32596
- feat(gateway-rust): handle Messenger attachments in assistant tools — c877b32ad
- fix(gateway-rust): enforce owner and project binding for loop checks — 3c0e1fb20
- test(gateway-rust): cover global plan worker slots and owner halt — da2ebef7a
- docs(gateway-rust): record composed chat goal loop gaps — 8f50d64d0
- docs(gateway-rust): reconcile Messenger WebSocket evidence — 66795c993
- fix(gateway-rust): enforce plan worker concurrency limits — 233987152
- feat(gateway-rust): open Messenger conversations from assistant tools — 997e47f23
- fix(gateway-rust): authorize mobile workflow consent for its owner — 2cb05a12f
- fix(gateway-rust): preserve halted plan runs with ready tasks — c78209055
- fix(gateway-rust): report plan dependency cycle paths — 1b544c987
- test(gateway-rust): stabilize lock and tool catalogue checks — 975882445
- fix(gateway-rust): match reference plan topological order — 3c373495c
- fix(gateway-rust): honor priority and plan order in task dispatch — 7b45bcd8e
- test(contract): align browser controls with the reference — ef480ccb5
- Fix Messenger assistant search by display name — 968e572a4
- test(gateway-rust): cover abrupt plan worker recovery — 732f5eadb
- feat(gateway-rust): wire owner-scoped Messenger assistant reads — 96e199bed
- docs(gateway-rust): record Messenger room metadata verification — f91b0c39f
- fix(gateway-rust): preserve Matrix room metadata across syncs — 0a0e39326
- docs(gateway-rust): classify test-only reference candidates — 738ca3732
- fix(gateway-rust): fetch presence for the selected Matrix peer — a12aafa00
- test(gateway-rust): keep preview fixture socket paths short — 6dcbbac03
- fix(gateway-rust): preserve executable fixtures in frozen validation — 7743788cc
- test(gateway-rust): include thread schema in workflow consent fixture — e5ceede6c
- docs(gateway-rust): record frozen Messenger sync presence verification — 9973f30a0
- fix(gateway-rust): project Messenger sync presence and cached edits — f7c05d7c8
- Align chat and screen-share tests with gateway runtime behavior — 0df4cec0e
- Fence workflow consent by live ownership and repair gateway regressions — 1b6218e1d
- Record composed Messenger bridge label verification — c7cab86a0
- Project Matrix bridge labels in standalone Messenger snapshots — 7c086f46d
- fix(gateway-rust): recover scheduler before retaining database ownership — 8f3a42e2a
- Project Matrix typing in the standalone Messenger gateway — 126846e21
- test(gateway-rust): align preview and provider fixtures with runtime requests — dc26606b0
- fix(gateway-rust): preserve previews when replying to Matrix edits — 24499a006
- Update Rust schema and provider route inventory tests — 910aae2c1
- Track Matrix sync readiness in the Rust Messenger gateway — a54b5d225
- feat(gateway-rust): compose paired provider operations — 845fababb
- Preserve UTF-16 Matrix reply preview boundaries — 4abed15ba
- Match Matrix relation visibility in Rust Messenger timelines — 694b121b7
- Match Matrix reply previews in Rust Messenger responses — 6da318ba5
- Preserve Matrix thread roots in Rust Messenger responses — 0479e4533
- Scope Rust remote provider event subscriptions to sessions — 27ca0093c
- Authorize Rust session execution device selection — c9ab29768
- Lock Messenger image dependencies in gateway contract harness — aa559a3cc
- Match Matrix formatted messages in Rust Messenger responses — 3ad260557
- Include Matrix sender profiles in Rust Messenger responses — d1e88f03a
- Match Matrix room previews in the Rust gateway — 448f4c9d4
- Accept gateway stop-session requests in desktop provider bridge — d5f5e5547
- Record live Meeting Notes and Workspace parity evidence — 53d4b5ab2
- Queue Teams bridge invitations in the Rust gateway — 20eebeb85
- fix(gateway-rust): preserve pending Messenger invitations — fd6129792
- fix(gateway-rust): send plaintext Messenger attachments — 06272c1bf
- Authorize browser-bound Rust provider events — 557017dc3
- Send Matrix membership commands from the Rust gateway — 0c5e874f0
- Match Matrix read markers and unread counts in Rust — ab511b72c
- fix(gateway-rust): persist supervised mode on turn admission — ca3f7dda9
- Sync Matrix hidden room account data in Rust — 830ec37f1
- Match Matrix direct-room commands in the Rust gateway — 8222f63b1
- Persist provider todo updates in Rust chat — 37a3f9d31
- Record Meeting Notes composed regression and strict checks — 86da66362
- Record Matrix history and workspace contract verification — cfa2da8c4
- Paginate Messenger room history through Matrix — 03917c403
- Record inbox search and archived inventory verification — eabe4ad03
- Keep Messenger inbox search on the Matrix connection — 2cccfb720
- Record Meeting Notes inventory and workspace frame candidates — b1034d6bc
- Record direct Messenger WebSocket contract evidence — 7a85ff393
- Verify Messenger browser RPC ownership through WebSocket — 45fd41467
- Record Messenger snapshot verification and command gaps — bac34c5c0
- Match the Messenger snapshot envelope and selected timeline — 45acd57c4
- Record Messenger composition and meeting note inventory findings — 2796aca9b
- Record Messenger search verification and remaining snapshot gaps — a1823e5c9
- Match the direct Messenger search response contract — 56ad98b46
- Cover the Messenger search response contract in TypeScript — 5862908cc
- Record Matrix replacement verification — 0aed6e5f8
- Preserve Matrix Messenger edits across sync and redaction — c30445391
- Track Messenger client response parity gaps — 76653eead
- Record Messenger redaction parity evidence — ad59fda66
- Preserve Rust Messenger redactions across sync and send — cb22f1ff1
- docs(gateway): record Teams avatar parity verification — 20ba395ec
- fix(gateway-rust): compose Teams Messenger room avatars — f220ccf8a
- docs(gateway): record encrypted Messenger media verification — d21a67162
- fix(gateway-rust): handle encrypted Messenger notification media — 60f8f709d
- Track terminal commands from ACP turn tools — 12e322dd7
- docs(gateway): record bounded Messenger artwork evidence — 18b401db1
- Render Messenger notification artwork as bounded JPEG in Rust — de8899583
- Record composed Messenger sender avatar evidence — 9c3a1edcd
- Resolve Messenger notification sender avatars in Rust — 2d62327c9
- Record notification access evidence and native inventory fixture dispositions — 317f243f0
- Require visible joined rooms for Rust Messenger notification images — 0cd3f8903
- Scope Rust ACP gateway MCP credentials to active turns — 0646cc40c
- Select Messenger room notification avatars in Rust — 5077816c7
- Record isolated meeting note route evidence — a799cde3b
- Record composed voice workspace parity evidence — 2702b134a
- Support workspace context on the Rust voice socket — 576a1eb5b
- Wire resumable session questions into Rust MCP tools — 2ae48d653
- Cover configured Whisper requests through the Rust binary — 0ceddb36d
- Cover composed voice wake request behavior — 7baea6cfb
- Match reference wake rate-limit eviction — f8c79bb52
- test(gateway-rust): wait for WebSocket authentication before control requests — d85d0f124
- Include the Rust build queue in the deployment workflow assertion — 974f1345b
- Match bounded voice wake request parsing — 28f45e376
- Update state batching and mobile navigation test fixtures — 51c6fd8b8
- Verify reference wake request and Unicode boundaries — 852bbe629
- Integrate the Tauri desktop header with page sidebars — 18313c8f4
- Document four client-only gateway route contracts — 8f461d0a2
- Record composed meeting and voice route verification — b2c394adc
- Record gateway chat usage and WebSocket verification — 4038257f7
- Track inbound voice WebSocket handlers in gateway inventory — fa4fb275f
- Verify Rust OIDC discovery and RS256 sign-in support — c7fea3578
- fix(gateway-rust): recheck chat persona before provider preparation — 9b5e8602b
- docs: map sign-in, chat usage and meeting parity evidence — 850115587
- Validate optional OIDC token response fields — ecc8a4a35
- Record sign-in parity and current coverage audit evidence — 095d674d1
- Match sign-in method route guards across gateways — 4dee2dd6c
- fix(gateway-rust): preserve persona identity in chat queue claims — 84029649e
- fix(contract): lock gateway passkey and OIDC dependencies — 684713739
- feat(gateway-rust): support configured OpenID Connect sign-in — af627cf43
- fix(gateway-rust): validate chat personas before provider preparation — 8823f8539
- fix(gateway-rust): remove redundant chat trace iterator conversion — 64563a80e
- feat(gateway-rust): support passkey enrollment and sign-in — 6c136f99a
- fix(gateway-rust): guard persona chat admission and queue replay — 83050a86b
- docs(gateway-rust): refresh API source inventory — 3ccacee97
- feat(gateway-rust): remove owned passkeys with password confirmation — eab51040e
- test(gateway-rust): stabilize migration and runtime fixtures — e00732ebf
- Mount Rust sign-in method discovery and account summaries — 7022ff1d2
- fix(gateway-rust): secure session cookies for HTTPS auth origins — 449e31e2c
- docs(gateway-rust): record sign-in storage and transport gaps — 24469a2b4
- docs(gateway-rust): record disposition for session.closed candidate — d7c30aa61
- chore(gateway-rust): refresh sign-in migration source digest — 6ddd23695
- feat(gateway-rust): list owner-scoped agent chats — 7e9e30046
- docs(gateway-rust): record post-integration source reconciliation — b74ae20eb
- style(gateway-rust): restore formatting after main integration — e0061f112
- Preserve sidebar provider icon alignment — 452302fce
- docs(gateway-rust): reconcile committed sign-in and agent chat routes — 971542f1b
- docs(gateway-rust): record artifact gate verification — 94204e336
- Integrate pending Jait app and gateway updates — d9f645eb8
- feat(gateway-rust): verify plan artifact gates — bcff61bc0
- docs(gateway-rust): track plan verifier gaps and serial suite — cfa79bea2
- docs(gateway-rust): record workflow consent delivery evidence — 9429159b3
- fix(gateway-rust): deliver workflow consent and attention to owners — caf0f9f96
- docs(gateway-rust): record command gate and auth inventory evidence — 702ecdcf5
- fix(gateway-rust): accept nested plan command gates — 01931863e
- docs(gateway-rust): record verified workflow consent increments — 6dccf2bc0
- fix(gateway-rust): show workflow approvals in their originating chat — 0a298fc10
- fix(gateway-rust): require consent for plan verification commands — 28d3b9812
- docs(gateway-rust): correct workflow verification evidence — 51640ab13
- fix(gateway-rust): authorize workflow consent by run owner — 199d97212
- Match plan-run worker admission to the reference HTTP contract — fd0f282f9
- Snapshot meeting settings for each gateway job run — 600c7d9ef
- Require transcript evidence for named meeting speakers — acde8b4a4
- Match session deletion WebSocket events to the reference — 2fb530f46
- Persist GPT Live transcripts in the Rust gateway — 0af6feacb
- Persist runtime preference on native session creation — 6ec00b3f8
- Include Ask context in ACP question turns — e502c457d
- Restrict native question branches to Ask tools — ced3fc198
- Replay copied branch transcript in Rust chat turns — 706a8cd99
- Freeze live Rust chat progress when forking — 3ba545427
- Match session fork routing and owner events — 58bd1a0b9
- Offer Continue after a local chat tool timeout — c10bf84d0
- fix(gateway-rust): let local chats continue after the round cap — d45e2f6bd
- Summarize ACP completions with the owner Jait backend — 6ef936437
- Record live notification summary contract evidence — b757ef922
- Match goal-loop completion notification guards in Rust — eb5f17042
- Align translated Claude Code usage refresh contract — a2ea5a98c
- Summarize Rust API chat completion notifications — 90f8729ed
- Match native chat completion notification titles — 640eafb7a
- test(contract): align translated completion notifications with Jait main — af44701da
- fix(gateway-rust): match exact job run visibility and errors — 39e349015
- fix(gateway-rust): retain paired assistant checkpoints across turn start — 33f71bb15
- Track live Messenger bridge hooks in the reference fixture — 1f98a16e0
- Persist paired assistant checkpoints in the Rust gateway — 12c6aa5a4
- Record paired provider todo activity — c9290aea8
- Honor paired provider completion acknowledgements — 61654d558
- Prevent overlapping provider turns from paired steering — bfbc36249
- Require a provider binding for paired thread turns — 73f84b8ff
- Stop paired thread workers during owner emergency halt — 32e90ffe0
- Persist paired provider failures in the Rust gateway — 55dae24f9
- Persist paired thread follow-up before dispatch — 09249f004
- Persist paired provider completion events — 1d8200b5b
- Relay remote thread interruption to the paired provider — 1c3dbaa91
- Guard Rust thread routing for owned remote repositories — a01f258a4
- Document test-only gateway inventory candidates — 29151b921
- Fence Rust thread execution with stored handoff authority — c9c8cf71e
- Align remote provider startup deadline and reasoning effort — bf9079e4d
- Accept remote provider stop requests in the desktop bridge — 2ca60e947
- Persist remote provider activity for running Rust threads — e37f695dd
- Stop recovered remote thread sessions on their original node — bcbae72c1
- Stop persisted remote thread sessions through the Rust gateway — a0953eef5
- Align Rust paired-node chat send with provider session contract — 88b2e86b6
- Persist Rust thread completion notifications — b1eddde72
- Deliver Rust session attention to mobile devices — 0e1e32780
- fix(gateway-rust): preserve Cargo binary paths through the Rust queue — 8a46bb63e
- Normalize native terminal syntax across gateway entry points — c707c0d30
- Create source-review scratch directory for internal contracts — 593be2854
- Preserve scoped Rust chat runtime preferences — 78962abd1
- Record incomplete Rust chat runtime mode parity — cd947e117
- Wire native calendar tools into Rust gateway runtimes — 956784e40
- Track incomplete runtime mode switch in consent inventory — ab90bfc8d
- Apply Rust tool search policy to runtime discovery — 06e6b68f0
- Preserve ACP event ordering and compose tools.list — c937683ad
- Stabilize Rust gateway startup and composed route coverage — 5831c940d
- fix(gateway-rust): preserve ACP command history on chat reload — 96318304d
- fix(gateway-rust): validate ACP session approval actions — a32eb76fe
- Resume Rust session trajectory after the client cursor — 3b2775736
- Require an explicit boolean for pending ACP consent — 300596aca
- Route browser ACP decisions through composed Rust consent — 31f40464f
- Fix Rust gateway startup with composed trajectory routes — 8dcb25348
- feat(gateway-rust): compose catalog and link agent tools — 9883f8bb0
- docs(gateway-rust): clarify browser and file-tool evidence — caf56a76b
- feat(gateway-rust): execute scoped file stat in production — 349b6ca96
- test(gateway-rust): verify file patch through the composed binary — 4e80ddf12
- docs(gateway-rust): include agent tools in the parity inventory — 64c16cb1d
- test(e2e): wait for the account menu instead of the removed View mode tablist — 4aded8261
- fix(gateway-rust): use run_blocking in channels_host and align preview_reopen and binary_repos with native mounts — 2c1b7cdb5
- feat(gateway-rust): compose native Microsoft Teams channel and webhook listener — cf9aa9b1c
- docs(gateway-rust): regenerate route source inventory — cf5001309
- fix(gateway-rust): restore session streaming and terminal client contracts — 64c5e9f8c
- test(gateway-rust): align repository assertions with composed routes — 9b612bfa1
- fix(gateway-rust): support scheduler provider discovery on current-thread runtimes — 5b0e0a685
- style(gateway-rust): apply rustfmt to composed gateway — 7423b89bf
- fix(gateway-rust): simplify sandbox expiry cleanup condition — fa08471e7
- fix(gateway-rust): clear ACP isolation lint and format failures — fe5cc514f
- fix(gateway-rust): clear ACP isolation lint and format failures — 5fcaa5b31
- fix(gateway-rust): classify Outlook attachment reader in inventory — 48f18d4da
- workflow 01a231c3-5c3a-7fae-9d5f-8b91f1df1112: write-b — 377601063
- wip: earlier attempt of slow-a — 209d7f707
- workflow 01a231ae-b172-75fa-9820-e1ceb3a61246: write-b — 4096c092c
- wip: earlier attempt of slow-a — d612fba85
- workflow 01a2313e-6cab-77d0-8564-f4f562c86566: write-b — f3d17f1f7
- workflow 01a2313e-6cab-77d0-8564-f4f562c86566: write-a — 4023b271e
- fix(android): retain sender avatars across messenger notifications — 70dbb0a18
- chore: commit pending orchestration, catalogue and inventory changes — 4b4214a59
- fix(gateway): preserve chat-scoped Codex MCP bindings — 44e1b9ca4
- fix(gateway-rust): mirror Bun's URL parse errors for the Jait MCP server ref — 88f434f39
- fix(web): coalesce repeated question waits into one card — 196945037
- test(web): pin mention avatar structure and per-member identity in team chat (#264) — 73331a0c5
- feat(web): show agent avatar beside recognized @mention names in team chat (#264) — 7aa85fee2
- test(web): pin mention avatar structure and per-member identity in team chat (#264) — d82ada6a8
- feat(web): show agent avatar beside recognized @mention names in team chat (#264) — 450d244a5
- fix(gateway): resolve an existing base when creating delivery worktrees (#260) — 0784489b9
- fix(web): preserve agent identity fallback for completion notifications — 839672091
- fix(e2e): write team-avatar screenshots into the project .jait/shots — 4c6f7afea
- fix(gateway): invert advertised OpenAI tool names from the registry, not a heuristic — ff1f63a17
- feat(notifications): carry answering agent identity into completion notifications (ticket 2) — fbbc25882
- fix(gateway): share one tool dependency set so the executing registry matches the advertised one — 9f19d3b7d
- fix(gateway): permit discovery and owned thread approvals — 4dd779a8c
- fix(gateway): recover stale native thread sessions and persist send failures — f4408865b
- test(e2e): cover editor panel, terminal cards, and subscription usage — b44da8d3d
- feat(gateway): serve project images, project-local artifacts, and subscription usage — d9b604e80
- feat(web): add editor image viewer and fix panel restore — f25e6555e
- feat(web): ship team chat avatars and collapsible goals — ce466ba85
- feat(web): composite team avatar with per-member working state (#240) — 599fd74ac
- fix(gateway): preserve DeepSeek reasoning and unblock interrupted team work — d2c069e16
- fix(gateway): gate Telegram behind OpenClaw extension — f27b7d99a
- fix(gateway): reset moved chats to Jait when provider is unavailable — 9f9ff98ad
- feat(gateway): clear spent one-off schedules away instead of leaving them — d0484af5d
- feat(gateway): make the messenger channel a self-managing Jait assistant — 09d2c2ef9
- feat(gateway): show the messenger's typing indicator while a turn runs — 645728ffb
- feat(gateway): show tool calls in the chat while the agent works — 9577c9393
- fix(gateway): actually apply auto-approve to channel tool calls — c55497338
- feat(gateway): let the channel agent decide about tools by default — 5064706f5
- perf(gateway): keep a cold CLI probe from stalling the /model picker — b5aeb8086
- fix(gateway): stop swallowing /model default as a reset — 3ea78e8ff
- perf(gateway): stop re-probing providers on every /model step — 57558de64
- feat(gateway): let channels answer through Claude Code and Codex — 050158cb9
- feat(gateway): pick a provider before a model in the channel /model dialog — 4661dc35c
- feat(gateway): make Telegram a built-in, scan-to-link connector — 6b7e71046
- feat(gateway): let notifications fan out to extra delivery sinks — 4919f2cf8
- feat(web): add a Connectors tab to settings — 803cb4b70
- feat(gateway): clear spent one-off schedules away instead of leaving them — bf6b19790
- feat(gateway): make the messenger channel a self-managing Jait assistant — c489782ba
- feat(gateway): show the messenger's typing indicator while a turn runs — 610b5ef33
- feat(gateway): show tool calls in the chat while the agent works — f157a9388
- fix(gateway): actually apply auto-approve to channel tool calls — 65f68e651
- feat(gateway): let the channel agent decide about tools by default — 763741a68
- perf(gateway): keep a cold CLI probe from stalling the /model picker — fffb9ba77
- fix(gateway): stop swallowing /model default as a reset — a77116c18
- perf(gateway): stop re-probing providers on every /model step — 6ca4dc7a0
- feat(gateway): let channels answer through Claude Code and Codex — f7c24484c
- feat(gateway): pick a provider before a model in the channel /model dialog — 354f31da1
- feat(gateway): make Telegram a built-in, scan-to-link connector — 2a88938b0
- feat(gateway): let notifications fan out to extra delivery sinks — 7080a1dd3
- feat(web): add a Connectors tab to settings — 7c8499341
- fix(gateway): reject prose phrases as device codes in auth output parser — 2849449f0

Resizable side panels with remembered widths, model favourites, and queue steers that read as steering rather than queued work.

## [v0.1.996](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.996) — 2026-12-10

- test(deploy): expect the Rust build queue validation — 202ec079
- test(web): align assertions with current navigation and requests — bb32f91a
- test(web): verify sidebar selection by accessible state — 8efd115c
- refactor(web): simplify sidebar borders and surfaces — a75b0005
- feat(gateway-rust): port Messenger bridge delivery status — d7d9945c
- fix(gateway-rust): preserve Messenger receipt scope — c3247100
- feat(gateway-rust): port mobile push notification metadata — 21247b3d
- perf(gateway-rust): reuse reference transpilation across isolated calls — 14ea7003
- perf(gateway-rust): finish cooperative process cleanup promptly — 609b6c85
- perf(gateway-rust): filter focused parallel regression cases — 7081e04f
- perf(gateway-rust): bound failed-suite log tail reads — 9853ab25
- perf(gateway-rust): honor contract compiler job requests — fdc68a3a
- perf(gateway-rust): allow focused parallel contract suites — fc5ee56a
- perf(gateway-rust): share constrained build memory safeguards — 201392fd
- perf(gateway-rust): schedule slow contract suites earlier — 6dbeacc4
- perf(gateway-rust): let metadata checks bypass test execution waits — 88abc3ba
- Serialize jait_gateway compiles across Rust runners and gates — 98fd6140
- Reconcile Rust API inventory with live route mounts — 453529ed
- Persist Rust attention notification receipts — ddc2d367
- Include notification deliveries in Rust WebSocket snapshots — b247e30c
- fix(gateway-rust): map project collection dispatch candidates — dfdd91e4
- feat(gateway-rust): handle mobile receipts and standalone root — 1c8d4d6a
- fix(gateway-rust): inventory scoped preview mounts and Android clients — 6d7de128
- feat(gateway-rust): report owner chat usage history — 8d9c351d
- feat(gateway-rust): manage and match meeting voice profiles — 76fe1f7a
- feat(gateway-rust): enroll owner voices from dictation — 4f0b36ad
- Persist meeting dictation voice labels in the Rust gateway — 976ac5dd
- Keep the selected project chat on reload — 081f233a
- feat(gateway-rust): list meeting summary models from the saved endpoint — edfb8bd2
- Match the voice transcription success response — b5ad9a18
- Inventory the mounted meeting recording routes — ec0e6537
- Integrate Wyoming route verification and refresh its API locations — 848c74b1
- Use the configured Wyoming endpoint for voice health checks — 19f48f43
- Integrate desktop and contract compatibility fixes from v0.1.995 staging — 4a743ae8
- Integrate pending Jait working tree changes — cf86c7b8
- fix(gateway-rust): validate STT provider before transport availability — 4f10f522
- Route owner chat dictation to saved Parakeet in Rust — d9bcb5b9
- Match Codex reset-credit Unicode request validation — 6408dbb2
- Capture managed preview console messages and page errors — a2557ad7
- Capture approved managed preview network events — 6225ff0a

## [v0.1.995](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.995) — 2026-12-08

- Retain the managed preview Chromium attachment across actions — d325e386
- Map owned preview URL refresh to composed evidence — 200e33c7
- Bound oversized idle Chromium pipe frames — 2f16e25d
- Bind detailed API inventory to committed client sources — 39fe2504
- Record managed Chromium idle pipe contract evidence — 1b5070f6
- Drain managed Chromium pipe events between requests — 113cbf4b
- Record HTTP preview fallback contract evidence — aa9decca
- Return reference inspection fields for HTTP-only previews — e402576e
- Record managed preview inspection contract evidence — 40956188
- Inspect managed preview DOM through the owned browser lease — a5ab0c18
- Record preview capture and committed coverage audit evidence — 46382ecc
- Capture managed preview screenshots through the owned browser lease — becab49a
- Refresh the API inventory for the preview parity changes — 1eef42cc
- Record composed preview parity evidence and remaining gaps — cc855994
- Coalesce overlapping preview restarts — 4f34e224
- Revoke DevTools access on preview control handoff — b16248e7
- Cancel pending snapshot reopens when a preview stops — 512de0ea
- Handle browser history and cancelled control requests in confined previews — 12c0b925
- Wait for the managed browser main document on reload — 0843e1d1
- Route same-origin preview navigation through the confined browser — 826b4977
- Navigate confined preview browsers before publishing the viewer — fe0fd949
- docs(gateway-rust): refresh API inventory source references — 98016348
- feat(gateway-rust): refresh managed preview browser URLs — 8d3d1379
- feat(gateway-rust): compose isolated managed preview viewers — b24a2bfb
- fix(gateway-rust): issue same-origin noVNC viewer grants — 22c89678
- feat(gateway-rust): route managed preview RFB over live-view sockets — 68e63abb
- feat(gateway-rust): bind preview image builds to the local Docker engine — e6e6a5d0
- Bridge private RFB through the isolated preview lease — 44a5470a
- Bind isolated managed previews to their admitted generation — 792cc403
- Verify and supervise isolated managed preview leases — 8e719d0b
- Add the isolated preview Docker CDP transport — 12f1a004
- feat(gateway-rust): prepare an isolated managed preview entrypoint — 5ec024fe
- Validate HTTP authority at the managed preview origin relay — d2fa6bf4
- Track the authorized readiness peer for each preview generation — 4205b19c
- Pin managed preview origin relay to one loopback socket — 405f3a38
- Check current local chat authority for managed preview leases — eee02b4b
- Keep gateway upgrade tests aligned with the migration inventory — 211e800e
- Revoke preview URL samplers when their browser lease ends — d0c66ff5
- fix(gateway): check preview refresh subscriber authority — b361039e
- Sample preview URLs from the authorized browser lease — 6004da44
- Bind preview CDP discovery to the active Docker lease — 248413b4
- Add isolated local Docker runner for preview browser leases — 1c919ebd
- Separate preview browser leases from sandbox project authority — 63a08599
- Refresh Rust gateway API inventories for live CLI requests — 94f2d00b
- Preserve usage summary refresh metadata and node ownership — d88bc04e
- Replace saved Codex quota windows on complete refresh — 6c8e49c4
- Match provider usage cache and summary contracts in Rust — 229fbd94
- Match standalone preview reopen session behavior — ff6ba3d7
- Reject stale preview browser navigation results — 7bfc897f
- Refresh cron tool source-review contracts — 02927330
- Add an owned Rust preview browser lease — 09113ad5
- Replay the owned preview on WebSocket reconnect — 544c4841
- Restore strict Rust gateway Clippy checks — 543fdfcb
- Document the preview browser refresh parity gap — 146fbd2f
- Restore the Rust gateway formatting gate — c0678a09
- Refresh route source references after HTTP binary coverage — c61f52c1
- Verify assigned Todo work and startup through the Rust binary — 22afed63
- Verify client skill proposal review and CLI cancellation routes — c2e2f4b2
- Refresh the gateway API source inventory — e2443765
- Run the native Messenger bridge status probe — 3d60fde5
- Refresh native Messenger clients when owner state changes — a4b09c2e
- Notify Messenger owners of native Teams reauthentication changes — fd19bcd3
- Broadcast native messaging channel status changes — 3b44a239
- Map node permission acknowledgement to binary evidence — df532150
- fix(gateway-rust): notify owners when provider login completes — 1298ad1b
- Broadcast Rust plan run changes to the owning user — c3b5d3f0
- Record delivered ACP permission decisions on Rust threads — 7727a357
- Report owner-scoped Rust persona thread runtime — e01a02b0
- Validate Rust persona profile writes and reporting lines — 7e507cf2
- Port Rust persona profile change notifications — 6e909af0
- Port Rust persona chat session opening — 1801b350
- feat(gateway-rust): port scheduled job execution review — 08d46677

## [v0.1.994](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.994) — 2026-12-08

- feat(android): show recording timer and stop in the notification shade — 743fdb9b

Android meeting recordings now show elapsed time and a Stop button in the collapsed notification.

## [v0.1.993](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.993) — 2026-12-07

- Align loop test with current milestone instructions — 83b14f46
- Add headless npm node pairing for Linux and Windows — b1c64ee5
- Count chats waiting for the user, centre badge digits and strengthen the message rail — 24df0f42
- Open the active project in the sidebar so the restored chat shows after reload — 94bad610
- Overlay user message actions on the send status and show team avatars for sidebar team chats — 6fc328d1
- Resume Rust session trajectory after the client cursor — 6e5f748b
- Require an explicit boolean for pending ACP consent — d792d7f3
- Route browser ACP decisions through composed Rust consent — 773766f1
- Fix Rust gateway startup with composed trajectory routes — fc5bddfb
- Integrate agent chats and pending gateway updates — f574153b
- Fix missing model value passed to Todo work dialog — 99769d67
- Standardize Jait UI and include current workspace updates — 62b50bab
- test: await mobile settings before checking tab scrolling — d8f4c2f2
- test: cover lazy terminal rendering and current chat startup — 722be208
- fix: keep chat responsive during startup and stream replay — f7d604d8
- feat(gateway-rust): compose messenger HTTP/WS/services, Teams webhook, and WhatsApp connector (100%) — b857ca62
- feat(gateway-rust): compose preview browser, live-view, devtools WS relays, and maintenance execution (96.02%) — 0a2d4dbb
- feat(gateway-rust): compose network SSH/deploy and multi-task plan DAG/resume (93.42%) — 3aee7ec7
- test(gateway-rust): verify screen capture and record HTTP contracts — 4de5538b
- feat(gateway-rust): compose native screen-share control — 3f3dbba0
- feat(gateway-rust): compose plugin execution, stacked PRs, commit flow, and thread PRs (92.34%) — 9110439e
- feat(gateway-rust): compose provider accounts, Codex reset credit, PR conflict resolution, and update apply (91.58%) — b899de98
- fix(gateway-rust): distinguish URL prefixes from API endpoints — 112f3c3a
- test(gateway-rust): update chat event sink fixtures — 6515cf76
- feat(gateway-rust): compose provider update checks and skill tool installation — 9e609366
- feat(gateway-rust): compose job, session change, and plan routes — 655a0dd8
- feat(gateway-rust): compose boot services and owner-scoped session WS frames (88.74%) — 24b59a24
- test(gateway-rust): record composed GitHub pull request write coverage and sync main route counts — b1fe7a0c
- feat(gateway-rust): compose consent-scoped GitHub pull request writes — 37c9800d
- feat: add Codex usage reset credits, destination links, provider isolation, and chat/UI fixes — ec3c8e7d
- feat(gateway-rust): update provider CLIs on their owning device — dbc16eab
- test(gateway-rust): align paired-node inventory assertions with composed evidence — 45254e26
- feat(gateway-rust): reach 86.85% verified coverage (email IMAP/SMTP, channels auto-start, git worktrees, voice wake_idle, WS remote ops) — ffad0eaf
- feat(gateway-rust): wire background email inbox refresh and verify through binary — 2d317125
- feat(gateway-rust): native ACP provider login and logout — e90f9958
- feat(gateway-rust): native ACP provider auth status — b0fb0b8d
- fix(gateway-rust): pause halted plan runs and harden composed router tests — d870965f
- fix(gateway-rust): honor cached email inbox reads — 7d2baa39
- fix(gateway-rust): match provider-managed login and logout responses — 1d246a08
- fix(gateway-rust): restore formatting and strict lint gates — 8544b391
- feat(gateway-rust): report ACP agent-managed auth status — 237b3c81
- fix(gateway-rust): restore Telegram setup QR and verify native polling — 0ca6b6c6
- feat(gateway-rust): serve built-in provider auth status — f9cb04d6
- test(gateway-rust): expect owner-scoped deletion on persisted workbench runs — 35831aa1
- feat(gateway-rust): wire plan-run apply/cleanup, agent halt, session plans, and background sweeps — df189f4c
- feat(gateway-rust): wire webhook triggers and native security workbench checks — 11509b39
- feat(gateway-rust): mount local preview lifecycle and dev-proxy forwarding — 8c8cf63d
- fix(gateway-rust): handle owner-scoped terminal secret prompts — 17b96737
- feat(gateway-rust): emit owned project filesystem changes — 2bacd508
- feat(gateway-rust): serve the Telegram setup guide — f6c3a841
- feat(gateway-rust): schedule native database retention — 63276ee6
- feat(gateway-rust): read owned GitHub pull requests without a checkout — a7f292f0
- feat(gateway-rust): serve stored workbench results — b41773cb
- feat(gateway-rust): compose local GitHub App settings — fcc378da
- feat(gateway-rust): inspect plan-run integration branches — a2e54b35
- test(gateway-rust): record recurring thread recovery evidence — 9a2a2d3b
- feat(gateway-rust): compose plugin records and screen-share signaling — 5624b98b
- feat(gateway-rust): generate repository strategy drafts — e816b340
- test(gateway-rust): exercise recurring local thread recovery — f3f1f768
- feat(gateway-rust): instantiate built-in plan templates — 3e0a0c45
- feat(gateway-rust): verify Ollama Cloud credentials before saving — 05e6b854
- fix(gateway-rust): exclude provider payloads from socket inventory — 86d0728e
- chore(gateway-rust): refresh source inventory — da1cdc51
- test(gateway-rust): record mail discovery and voice readiness evidence — ea84fa14
- feat(gateway-rust): serve the built-in plan template catalog — cb8ac39d
- fix(gateway-rust): preserve saved plan-run view metadata — 903a2a5e
- test(gateway-rust): cover email OAuth callback and image policy — 1b4fce39
- test(gateway-rust): record email settings and node credential evidence — a630586a

## [v0.1.992](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.992) — 2026-12-06

- fix(ci): resolve PR #268 migration, contract, Rust, and Playwright smoke failures — 18e77bdf
- chore(contract): refresh agent delivery interface inventory — eb4df9d3
- fix(agents): surface delivery activity and route attributed replies — 4cfbf431
- docs: document saved-agent delivery concurrency (#253) — d77fb9d0
- chore(contract): refresh interface manifest — 893f0557
- docs(tools): clarify MCP credential setup and reload — 607fc99c
- fix(web): refine chat alignment and notification layout — 46515852
- fix(chat): apply Full Access to active and queued turns — 22d5f24e
- fix(mail): require line breaks in composed messages — e9937d55
- feat: add private secret file writes and update chat controls — f96f5dbd

## [v0.1.991](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.991) — 2026-12-03

- fix(messenger): reserve room for the mobile recording meter — efc29620
- feat: improve GPT Live, dictation, and chat interactions — db3e9105
- fix(chat): make message navigation markers easier to see — 87fbee10
- feat(gateway-rust): deliver scoped session and surface events — c2e00676
- fix(gateway-rust): inventory reads const-bound client frames; refresh stale voice tooling expectations — ffcac47e
- fix(gateway-rust): order-independent consent bridge test; scope inventory template unions; session-wait evidence — 5ecc97f1
- feat(gateway-rust): serve GPT Live relay at /ws/voice-assistant and session-wait host — 4c5cb829
- feat(gateway-rust): chat terminal.run in session terminals and chat completion notifications — 238d4247
- feat(gateway-rust): replay buffered terminal output on terminal.subscribe — bc9b6126

## [v0.1.990](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.990) — 2026-12-02

- test(web): align tool header expectations with display labels — d2cb2c10
- feat: refine voice controls, chat layout, and desktop updates — df0e6874
- feat(gateway-rust): wire WS surface registry, scheduler events, and binary tests — b83cfc65
- fix(scripts): handle PATH entries and OSErrors in artifact retention — 31482673
- feat(web): expand OpenUI components and interactive replies — 23698bb1
- feat: equalize Antigravity ACP provider, stabilize session selection, and advance Rust gateway parity — 8d6a0d48
- fix(gateway-rust): match the MCP server identity on initialize — 62a9c6b1
- fix(gateway-rust): report the gateway release in update checks — 9eac5782
- test(gateway-rust): check external prompt section structure — c33029b0
- fix(gateway-rust): preserve imported loop checks in owner view — f02caab6
- fix(gateway-rust): preserve imported goal verification checks — c8f2dda0
- test(gateway-rust): cover composed chat lifecycle events — 0941fd60
- test(contract): refresh chat loop and project event translations — 5fca32f6
- test(gateway-rust): map composed browser state and node update frames — 621805db
- fix(gateway-rust): resolve paired roots in project collections — 4136a707
- chore(gateway-rust): inventory new workflow endpoints and services — 28a13dff
- feat(workflows): close the orchestration gaps — 7a9b1acc
- fix(gateway-rust): resolve paired project root status — d8dfa873
- fix(gateway-rust): report paired repository connectivity — 82b27a05
- test(gateway-rust): record paired-node WebSocket coverage — f38d3fdf
- feat(gateway-rust): connect filesystem nodes to configured primaries — 44921c14
- test(contract): handle Bun statx filesystem diagnostics — e2ebaf9c
- feat(gateway-rust): dispatch paired filesystem reads — 93588837
- feat(gateway-rust): list owner-scoped paired filesystems — 66412c9b
- feat(gateway-rust): accept paired filesystem registration — 01276580
- feat(gateway-rust): compose consent-scoped pull request reads — 5c489edf
- test(gateway-rust): audit mounted router parity — a639c506
- fix(gateway-rust): serve the web client WebSocket at root — 9bfe3c6e
- test(gateway-rust): inventory Teams connector webhook — 58ce2666
- test(gateway-rust): audit background connector lifecycles — 1ee9ff46
- test(gateway-rust): inventory WebSocket upgrade paths — cf447946
- test(gateway-rust): audit client WebSocket inventory — 13f2b569
- docs(gateway-rust): record tested project activity parity — 2a191280
- feat: loop milestone updates, loop checks, chat attachment tools, artifact retention and UI fixes — fae00b05
- test(contract): recapture coverage evidence for workflow orchestration — d38444ad
- feat(gateway-rust): deliver project activity to current members — 9703257d
- fix(gateway-rust): recover eligible native threads after restart — fe18a013
- fix(gateway-rust): match the sandbox background yield message — 5bec2842
- fix(contract): mock announceYield in the sandbox background source-review driver — 8775cf1e
- fix(workflows): keep standalone plan task threads in dependency order — 7071920d
- fix(gateway-rust): record interrupted threads on restart — b10702a3
- docs(gateway-rust): refresh inventory service source references — 3fcf4a0e
- fix(gateway-rust): return the thread runtime status contract — 350f1df4
- fix(workflows): halt plan runs before shutdown tears down gate terminals — c1503664
- fix(gateway-rust): persist ACP metadata in thread activity — f19b9d39
- docs(workflows): document per-task Jait models and ignored-write scope failures — a43fd1f6
- fix(workflows): fail the scope gate on writes git ignores — 33a62905
- fix(gateway-rust): persist ACP plans in thread activity — e9c5cf16
- fix(gateway-rust): persist todo updates in thread activity — d5ebe910
- fix(gateway-rust): persist ACP usage in thread activity — 88555ee0
- fix(gateway-rust): persist failed thread turn activity — 3d4ead8d
- fix(gateway-rust): persist thread turn completion activity — 000dca99
- fix(gateway-rust): persist ACP thread approval activity — 36785834
- fix(gateway-rust): persist ACP thread tool activity — 9b73071f
- fix(gateway-rust): persist committed thread tool activity — 26c82473
- fix(gateway-rust): broadcast committed thread assistant replies — 680f4868
- fix(gateway-rust): broadcast committed thread user activity — f615e5d2
- feat(orchestration): let a plan task name its Jait worker model — f3e5aa9c
- fix(gateway-rust): honor manager thread provider and display metadata — 5fd01cd8
- fix(gateway-rust): settle queued chat state atomically — efa331fd
- fix(gateway-rust): persist thread admission atomically — 82c61f6b
- feat(gateway-rust): hydrate owned UI state on subscribe — 95f78927
- fix(contract): sync the gateway dependency lock — 49efa97c
- feat(gateway-rust): persist inbound browser state and wake chat queues — bd699c96
- feat(gateway-rust): dispatch paired node update requests — 52467dd5
- docs(gateway-rust): reconcile paired-node inventory and UI state direction — f760b35e
- fix(gateway-rust): preserve thread stop events and list update nodes — 5415338b
- fix(gateway-rust): reconcile API inventory and node frame direction — da4b8e43
- feat(gateway-rust): register paired WebSocket nodes — 25ce5668
- fix(gateway-rust): disconnect revoked paired nodes — 1d0ed26a
- fix(gateway-rust): match update response and whitespace handling — ea94fe82
- fix(gateway-rust): match update version and changelog semantics — 04020761
- feat(gateway-rust): resume interrupted text-only plan runs — b1d8c31d
- feat(gateway-rust): dispatch approved text-only plan tasks — 0350a42f
- fix(gateway-rust): recover and cancel saved plan runs — 37a82110
- feat(gateway-rust): run durable meeting recording jobs — b9c2b71c
- feat(gateway-rust): port plan run history and meeting setup — 24f1c18d
- fix(chat): group background terminal results — f3061387

## [v0.1.989](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.989) — 2026-11-28

- fix(recorder): align controls and sync the Android timer — c5480baa

## [v0.1.988](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.988) — 2026-11-28

- fix(web): include the meeting audio worklet in production builds — f05a0c17
- test(gateway-rust): check expanded meeting job action routes — 4e2e6179
- test: verify recorder scrolling and inventory meeting API routes — a2225101
- feat: stream meeting transcripts and save to Obsidian on stop — f47d0283
- test(gateway-rust): preserve expanded API inventory and skills evidence — 571895c7
- fix(gateway-rust): expand literal loop actions in API inventory — 218ffbad
- fix(gateway-rust): match provider account rename contract — d1c9c991
- chore(gateway-rust): refresh API inventory references — cb47f8c3

## [v0.1.987](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.987) — 2026-11-28

- test(gateway-rust): check expanded meeting job action routes — 4e2e6179
- test: verify recorder scrolling and inventory meeting API routes — a2225101
- feat: stream meeting transcripts and save to Obsidian on stop — f47d0283
- test(gateway-rust): preserve expanded API inventory and skills evidence — 571895c7
- fix(gateway-rust): expand literal loop actions in API inventory — 218ffbad
- fix(gateway-rust): match provider account rename contract — d1c9c991
- chore(gateway-rust): refresh API inventory references — cb47f8c3

## [v0.1.986](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.986) — 2026-11-28

- fix(web): default mobile device names to dome — 9b85688b
- feat: record meetings and save notes to Obsidian — 9f840e0e
- fix(gateway-rust): retain Messenger thread replies — 9dc98026
- fix(gateway-rust): match Messenger sender presence projections — 676dd28c
- chore(contract): recapture interface manifest — 27c1ebc4
- test(gateway-rust): bind node capabilities and version to connection identity — 20da4d6f
- feat(web): collapsible chat fork branches in the session sidebar — 35e6dc7a
- feat(messenger): Teams sign-in email prefill and sender-id message grouping — c46a7302
- feat(gateway): add plan.create tool that drafts plans for owner approval — 8a65e9c8
- chore(gateway-rust): refresh API inventory — 587157c4
- fix(gateway-rust): reset node metadata on client replacement — ee7f0823
- feat: add chat forks for loops and first-run device naming — d0b69c0c
- test(gateway-rust): check that unavailable providers stay hidden — 615b0040
- fix(messenger): carry sender avatars through notifications — 70e49a26
- fix(desktop): harden the guest IPC bridge — 140e0122
- fix(android): retain sender avatars across messenger notifications — 4cf678b5
- feat(gateway-rust): supervise automatic scheduled jobs — c4c3ac54

## [v0.1.985](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.985) — 2026-11-28

- feat: record meetings and save notes to Obsidian — 9f840e0e
- fix(gateway-rust): retain Messenger thread replies — 9dc98026
- fix(gateway-rust): match Messenger sender presence projections — 676dd28c
- chore(contract): recapture interface manifest — 27c1ebc4
- test(gateway-rust): bind node capabilities and version to connection identity — 20da4d6f
- feat(web): collapsible chat fork branches in the session sidebar — 35e6dc7a
- feat(messenger): Teams sign-in email prefill and sender-id message grouping — c46a7302
- feat(gateway): add plan.create tool that drafts plans for owner approval — 8a65e9c8
- chore(gateway-rust): refresh API inventory — 587157c4
- fix(gateway-rust): reset node metadata on client replacement — ee7f0823

## [v0.1.984](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.984) — 2026-11-27

- feat: add chat forks for loops and first-run device naming — d0b69c0c
- test(gateway-rust): check that unavailable providers stay hidden — 615b0040
- fix(messenger): carry sender avatars through notifications — 70e49a26
- fix(desktop): harden the guest IPC bridge — 140e0122
- fix(android): retain sender avatars across messenger notifications — 4cf678b5
- feat(gateway-rust): supervise automatic scheduled jobs — c4c3ac54

## [v0.1.983](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.983) — 2026-11-26

- fix(android): retain sender avatars across messenger notifications — 70dbb0a1
- chore: capture pending application changes — a1cb94c2
- docs(gateway-rust): refresh inventory source locations — 21dfede1
- test(gateway-rust): align session fixtures with schema — edf57f15
- fix(gateway-rust): keep first-entry queue ID reservation semantics — 939d35e7
- fix(gateway-rust): preserve persona identity when claiming queued chat — de7853f3
- fix(gateway-rust): restore project projection differential contracts — 0a7d7f4d
- fix(gateway-rust): count terminal output diagnostics in UTF-16 units — 9afaf2e5

## [v0.1.982](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.982) — 2026-11-26

- chore: capture pending application changes — a1cb94c2
- docs(gateway-rust): refresh inventory source locations — 21dfede1
- test(gateway-rust): align session fixtures with schema — edf57f15
- fix(gateway-rust): keep first-entry queue ID reservation semantics — 939d35e7
- fix(gateway-rust): preserve persona identity when claiming queued chat — de7853f3
- fix(gateway-rust): restore project projection differential contracts — 0a7d7f4d
- fix(gateway-rust): count terminal output diagnostics in UTF-16 units — 9afaf2e5

## [v0.1.981](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.981) — 2026-11-26

- fix(web): enlarge Messenger emoji picker and toolbar icons — 38e44c84
- test(gateway-rust): cover anonymous update requests — 817056b2
- fix: improve mobile composer, prompts, and permissions — 68f42194
- fix(gateway-rust): match project search path tie ordering — 87e65921
- fix(gateway-rust): preserve Codex collaboration state and interrupted results — d3f78357
- test(messenger): bridged offline presence is hidden — 03ec886e
- fix(messenger): hide fake offline presence for bridged contacts — da044164
- fix(mobile): crop notification avatars to a circle — 4e757ff8
- chore: commit pending orchestration, catalogue and inventory changes — 33c0ca55
- fix(gateway-rust): preserve session sharing records and clear sharing on moves — a98a327e
- fix(messenger): bottom-left image reactions and avatar notification icon — 0237f08d
- test(gateway-rust): compare active mobile sessions — 02459bbc
- fix(gateway-rust): list owner mobile sessions — 56d14604
- test(gateway-rust): reject missing reminder sessions — 41ee74ce
- test(gateway-rust): cover update route authentication — e10261c2
- fix(gateway-rust): report update activation availability — d850eaad
- fix(gateway-rust): share node state with environment snapshot — 82c98568
- feat(gateway-rust): share provider catalogue with jobs — b1b89bf6
- feat(gateway-rust): mark ACP specialist turns that completed — 37992cc2
- fix(gateway-rust): route terminal tools to the project's bound node — 3cdcc349
- fix(gateway-rust): audit each bulk consent approval before the next — 88892b64
- fix(gateway-rust): add the openUI prompt section from the TypeScript reference — fc1a565b
- fix(gateway-rust): report usage totals only when every round has them — e1f4ac48
- feat(gateway-rust): persist and serve the user's navigation order — 169d4747
- fix(gateway-rust): accept messenger attachment commands and keep them off the browser RPC — 0d99bfc3
- fix(gateway-rust): always re-ask consent for elevated terminal runs — bc780b68
- fix(gateway-rust): refresh chat mode tool sets from the TypeScript reference — 9c7c6998
- fix(gateway-rust): match browser policy aliases to the TypeScript reference — 1fe50b95
- chore(deps): update workspace dependencies — f70177e4
- test(contract): update storage schema expectations — e80b02dc
- feat(gateway-rust): discover models through native provider routes — caff5957
- test(orchestration): cover persistence and restart recovery — bd5a3abe
- fix(messenger): improve timeline positioning and image loading — 654bf05f
- feat(web): improve Catalogue navigation and show installed skills — f52370fd
- test: update project row selector — cff103a6
- feat: update chat and messenger workflows — 6df90128
- feat(gateway-rust): serve provider connection probes natively, test chat-session routes — c8b2ecc8
- feat: update messenger and gateway integrations — 64a8e8c5
- fix(release): preserve gateway runtime when bundling AppImage — 48fd2ff3
- fix(release): disable stripping during Linux AppImage bundling — 4b1c9ac9
- feat(messenger): preview attachments in Android and browser notifications — 8483b692
- fix: improve chat workflows and remote execution — 414e95b3
- fix(gateway-rust): allow project members to select projects — 7e26950d
- fix(gateway-rust): include shared sessions in project views — 36168e69
- docs(gateway-rust): refresh API inventory — 9be13c6a
- feat(gateway-rust): stream shared chat sessions — 7c57cd32
- feat(gateway-rust): allow shared session message reads — 1c152f9b
- feat(gateway-rust): allow shared session detail reads — 00ec1dcf
- feat(gateway-rust): add project membership management — 3c3969f2
- fix(gateway): use the gateway origin for internal chat turns — d573a233
- feat: update chat experience and gateway tooling — ed54fbb8
- fix(chat): preserve gutters and steering default — f214dcb3
- fix(web): avoid duplicate saved chat messages — 7b22f447
- fix(test): align registry and session schema tests — 48e0370f
- feat: improve project chat sharing and session routing — 60228a7a
- fix(contract): pass TurnSelection to the routes evidence ChatFactory double — 26dea230
- feat(chat): steer is the default streaming send action, Alt+Enter queues — 7ef4dade
- chore(contract): recapture interface manifest after ACP settle and delivery-state changes — 3273bc42
- fix(workflow): settle ACP workers only after their agent process group is gone — 640bf14c
- feat(team): show sent/received/read delivery state on the user's team chat messages — 5a27db9e
- feat: messenger linked bodies, session selector show-more, preview and agent-loop fixes, gateway-rust fail-closed mounts — 05df9ebb
- feat: one sent/received/read delivery indicator across chat and messenger list, with typing in the chat list — 1b1964f2
- test(gateway-rust): map verified composed-application tests for browser screenshot and preview files — 2385a510
- chore(gateway-rust): read Node routes and client request paths with the AST — 0b4841f4
- chore(gateway-rust): review background services from the Node source with the AST — 9155ecad
- chore(gateway-rust): read Node WebSocket frame candidates with the TypeScript AST — e542b4ec
- feat(gateway-rust): apply the web response style to prompts and ACP turns — e8f21fcc
- fix(gateway): expire idle ACP sessions for every provider, not just codex — 49c685a6
- feat(gateway-rust): send ACP model and effort choices and fail refused ones — a6e9a8f4
- feat(gateway-rust): queue chat sends and send-now through the binary — 8ce13743
- feat(gateway-rust): honor the web chat options the binary can apply — 65234f9d
- feat(gateway-rust): run scheduled job triggers through the consent executor — 3372b3c0
- test(gateway): cover ACP session stops on real child processes — a1a83f4c
- test(gateway): give the plan-run worktree setup a longer hook timeout — e758be6d
- test(gateway): correct fixture types in the orchestration tests — ffe7532c
- chore(contract): recapture interface manifest after the plan lease — bda38e4d
- feat(web): show Git-observed scope evidence under plan attempts — cfd754f0
- test(gateway): add a live-model check that halts a real request — 428bfaa3
- test(gateway): stop an in-flight model request when the gateway closes — 5dfb1aad
- fix(gateway): keep one owner of plan state per database — adcf18ba
- feat(gateway): re-verify a stale writer against the integration head before it merges — af41f574
- fix(gateway-rust): wake queued chat turns when a device change or capacity lease releases — 4a538cf2
- test(gateway): recover an attempt left running by a restart when the gateway boots — 464e3eaa
- test(gateway): add a live-model plan run that writes and integrates a file — 32297c1c
- test(gateway): check dependency handoff and non-coding artifact gates — 1a10cf74
- docs(gateway-rust): record the missing queued chat message path — 151df801
- test(gateway-rust): map eleven WebSocket frames that binary tests read and check — c59739f3
- test(gateway-rust): drive consent approve-all and repo proposal routes through the binary — fa41c09e
- feat(gateway-rust): inventory voice-assistant, screen-share relay and client WebSocket frames — 62de62e2
- feat(gateway-rust): inventory WebSocket frames sent outside ws.ts — 4ac98f32
- test(gateway-rust): map built-in provider models and reset through the binary — 6aa01638
- feat(gateway-rust): broadcast thread.status and make stop cancel the native turn — 2fba9141
- fix(gateway-rust): run chat file tools through PathGuard and create missing files — a975b636
- chore(contract): recapture interface manifest after the worker fix — 19629d9c
- fix(orchestration): fail a workflow attempt whose model request returns no answer — 4f01c952
- chore(contract): recapture interface manifest at HEAD — 1cdaf552
- feat(gateway-rust): test thread send, steer, approve, stop and interrupt through the binary — 8f4770c0
- feat(gateway-rust): serve commit-message generation through the composed binary — d70e3e9a
- feat(gateway-rust): test local git routes through the composed binary — 83de8533
- feat(gateway-rust): generate session titles through the composed runtime — 6de8f85d
- docs(workflow): correct the manifest drift note for committed HEAD — 3684a4b9
- feat(gateway-rust): serve WebSocket node grants from the composed runtime — 1fd49a6c
- docs(workflow): correct the interface manifest drift note — 15ce8e04
- feat(web): answer worker prompts from the plan run panel — 24367b15
- fix(gateway): let a plan run's owner answer its worker consent prompts — 90a6a8a4
- feat(web): add a plan-run panel to the plan dialog — 700a1d2f
- feat(gateway): bind ACP coding agents as plan-run workers — a989d126
- feat(gateway-rust): mount WebSocket consent decisions and map 42 more reviewed binary tests — bcd6d74b
- build(gateway-rust): keep gate builds inside a small terminal cgroup — b3e8acc4
- feat(gateway): let plans protect paths from workers and show each task's resources — e43bb358
- test(gateway): run one plan twice and keep both runs' history — 1b992350
- feat(gateway): add plan.run chat tools and make workflow stops reach commands and approvals — 62d31b39
- test(gateway): run command gates through the real consent executor — 0f3e768a
- test(gateway): show task dependencies, workers and cancel over the plan-run HTTP routes — 24ab9253
- test(gateway): assert dependency edges in the end-to-end plan run view — b3f93539
- test(gateway): check writer tool exposure through the real worker — 159fc50b
- feat(gateway): run plan tasks in isolated worktrees with command gates and integration — 1acd8f73
- fix(gateway): make browser back/forward skip redirect hops and no-op entries like Chrome — 2e39ce6f
- perf(gateway): drop redundant click round trips and report per-step bench overhead — 13ab5372
- fix(gateway): stop browser sessions falling back to the DuckDuckGo start tab — 7c6f1784
- perf(gateway): cut browser tool overhead and add steering benchmark — f56c4b1f
- fix(gateway): stop usage-limit warning notifications for provider subscriptions — 907898dd
- fix(messenger): resolve direct room display names — 92976c83
- fix(web): create project chats from sidebar action — 7a2d50d9

## [v0.1.980](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.980) — 2026-11-26

- fix: improve mobile composer, prompts, and permissions — 68f42194
- fix(gateway-rust): match project search path tie ordering — 87e65921
- fix(gateway-rust): preserve Codex collaboration state and interrupted results — d3f78357
- test(messenger): bridged offline presence is hidden — 03ec886e
- fix(messenger): hide fake offline presence for bridged contacts — da044164
- fix(mobile): crop notification avatars to a circle — 4e757ff8
- chore: commit pending orchestration, catalogue and inventory changes — 33c0ca55
- fix(gateway-rust): preserve session sharing records and clear sharing on moves — a98a327e
- fix(messenger): bottom-left image reactions and avatar notification icon — 0237f08d
- test(gateway-rust): compare active mobile sessions — 02459bbc
- fix(gateway-rust): list owner mobile sessions — 56d14604
- test(gateway-rust): reject missing reminder sessions — 41ee74ce
- test(gateway-rust): cover update route authentication — e10261c2
- fix(gateway-rust): report update activation availability — d850eaad
- fix(gateway-rust): share node state with environment snapshot — 82c98568
- feat(gateway-rust): share provider catalogue with jobs — b1b89bf6
- feat(gateway-rust): mark ACP specialist turns that completed — 37992cc2
- fix(gateway-rust): route terminal tools to the project's bound node — 3cdcc349
- fix(gateway-rust): audit each bulk consent approval before the next — 88892b64
- fix(gateway-rust): add the openUI prompt section from the TypeScript reference — fc1a565b
- fix(gateway-rust): report usage totals only when every round has them — e1f4ac48
- feat(gateway-rust): persist and serve the user's navigation order — 169d4747
- fix(gateway-rust): accept messenger attachment commands and keep them off the browser RPC — 0d99bfc3
- fix(gateway-rust): always re-ask consent for elevated terminal runs — bc780b68
- fix(gateway-rust): refresh chat mode tool sets from the TypeScript reference — 9c7c6998
- fix(gateway-rust): match browser policy aliases to the TypeScript reference — 1fe50b95
- chore(deps): update workspace dependencies — f70177e4
- test(contract): update storage schema expectations — e80b02dc
- feat(gateway-rust): discover models through native provider routes — caff5957
- test(orchestration): cover persistence and restart recovery — bd5a3abe
- fix(messenger): improve timeline positioning and image loading — 654bf05f
- feat(web): improve Catalogue navigation and show installed skills — f52370fd
- test: update project row selector — cff103a6
- feat: update chat and messenger workflows — 6df90128
- feat(gateway-rust): serve provider connection probes natively, test chat-session routes — c8b2ecc8
- feat: update messenger and gateway integrations — 64a8e8c5
- fix(release): preserve gateway runtime when bundling AppImage — 48fd2ff3
- fix(release): disable stripping during Linux AppImage bundling — 4b1c9ac9
- feat(messenger): preview attachments in Android and browser notifications — 8483b692
- fix: improve chat workflows and remote execution — 414e95b3
- fix(gateway-rust): allow project members to select projects — 7e26950d
- fix(gateway-rust): include shared sessions in project views — 36168e69
- docs(gateway-rust): refresh API inventory — 9be13c6a
- feat(gateway-rust): stream shared chat sessions — 7c57cd32
- feat(gateway-rust): allow shared session message reads — 1c152f9b
- feat(gateway-rust): allow shared session detail reads — 00ec1dcf
- feat(gateway-rust): add project membership management — 3c3969f2
- fix(gateway): use the gateway origin for internal chat turns — d573a233
- feat: update chat experience and gateway tooling — ed54fbb8
- fix(chat): preserve gutters and steering default — f214dcb3
- fix(web): avoid duplicate saved chat messages — 7b22f447
- fix(test): align registry and session schema tests — 48e0370f
- feat: improve project chat sharing and session routing — 60228a7a
- fix(contract): pass TurnSelection to the routes evidence ChatFactory double — 26dea230
- feat(chat): steer is the default streaming send action, Alt+Enter queues — 7ef4dade
- chore(contract): recapture interface manifest after ACP settle and delivery-state changes — 3273bc42
- fix(workflow): settle ACP workers only after their agent process group is gone — 640bf14c
- feat(team): show sent/received/read delivery state on the user's team chat messages — 5a27db9e
- feat: messenger linked bodies, session selector show-more, preview and agent-loop fixes, gateway-rust fail-closed mounts — 05df9ebb
- feat: one sent/received/read delivery indicator across chat and messenger list, with typing in the chat list — 1b1964f2
- test(gateway-rust): map verified composed-application tests for browser screenshot and preview files — 2385a510
- chore(gateway-rust): read Node routes and client request paths with the AST — 0b4841f4
- chore(gateway-rust): review background services from the Node source with the AST — 9155ecad
- chore(gateway-rust): read Node WebSocket frame candidates with the TypeScript AST — e542b4ec
- feat(gateway-rust): apply the web response style to prompts and ACP turns — e8f21fcc
- fix(gateway): expire idle ACP sessions for every provider, not just codex — 49c685a6
- feat(gateway-rust): send ACP model and effort choices and fail refused ones — a6e9a8f4
- feat(gateway-rust): queue chat sends and send-now through the binary — 8ce13743
- feat(gateway-rust): honor the web chat options the binary can apply — 65234f9d
- feat(gateway-rust): run scheduled job triggers through the consent executor — 3372b3c0
- test(gateway): cover ACP session stops on real child processes — a1a83f4c
- test(gateway): give the plan-run worktree setup a longer hook timeout — e758be6d
- test(gateway): correct fixture types in the orchestration tests — ffe7532c
- chore(contract): recapture interface manifest after the plan lease — bda38e4d
- feat(web): show Git-observed scope evidence under plan attempts — cfd754f0
- test(gateway): add a live-model check that halts a real request — 428bfaa3
- test(gateway): stop an in-flight model request when the gateway closes — 5dfb1aad
- fix(gateway): keep one owner of plan state per database — adcf18ba
- feat(gateway): re-verify a stale writer against the integration head before it merges — af41f574
- fix(gateway-rust): wake queued chat turns when a device change or capacity lease releases — 4a538cf2
- test(gateway): recover an attempt left running by a restart when the gateway boots — 464e3eaa
- test(gateway): add a live-model plan run that writes and integrates a file — 32297c1c
- test(gateway): check dependency handoff and non-coding artifact gates — 1a10cf74
- docs(gateway-rust): record the missing queued chat message path — 151df801
- test(gateway-rust): map eleven WebSocket frames that binary tests read and check — c59739f3
- test(gateway-rust): drive consent approve-all and repo proposal routes through the binary — fa41c09e
- feat(gateway-rust): inventory voice-assistant, screen-share relay and client WebSocket frames — 62de62e2
- feat(gateway-rust): inventory WebSocket frames sent outside ws.ts — 4ac98f32
- test(gateway-rust): map built-in provider models and reset through the binary — 6aa01638
- feat(gateway-rust): broadcast thread.status and make stop cancel the native turn — 2fba9141
- fix(gateway-rust): run chat file tools through PathGuard and create missing files — a975b636
- chore(contract): recapture interface manifest after the worker fix — 19629d9c
- fix(orchestration): fail a workflow attempt whose model request returns no answer — 4f01c952
- chore(contract): recapture interface manifest at HEAD — 1cdaf552
- feat(gateway-rust): test thread send, steer, approve, stop and interrupt through the binary — 8f4770c0
- feat(gateway-rust): serve commit-message generation through the composed binary — d70e3e9a
- feat(gateway-rust): test local git routes through the composed binary — 83de8533
- feat(gateway-rust): generate session titles through the composed runtime — 6de8f85d
- docs(workflow): correct the manifest drift note for committed HEAD — 3684a4b9
- feat(gateway-rust): serve WebSocket node grants from the composed runtime — 1fd49a6c
- docs(workflow): correct the interface manifest drift note — 15ce8e04
- feat(web): answer worker prompts from the plan run panel — 24367b15
- fix(gateway): let a plan run's owner answer its worker consent prompts — 90a6a8a4
- feat(web): add a plan-run panel to the plan dialog — 700a1d2f
- feat(gateway): bind ACP coding agents as plan-run workers — a989d126
- feat(gateway-rust): mount WebSocket consent decisions and map 42 more reviewed binary tests — bcd6d74b
- build(gateway-rust): keep gate builds inside a small terminal cgroup — b3e8acc4
- feat(gateway): let plans protect paths from workers and show each task's resources — e43bb358
- test(gateway): run one plan twice and keep both runs' history — 1b992350
- feat(gateway): add plan.run chat tools and make workflow stops reach commands and approvals — 62d31b39
- test(gateway): run command gates through the real consent executor — 0f3e768a
- test(gateway): show task dependencies, workers and cancel over the plan-run HTTP routes — 24ab9253
- test(gateway): assert dependency edges in the end-to-end plan run view — b3f93539
- test(gateway): check writer tool exposure through the real worker — 159fc50b
- feat(gateway): run plan tasks in isolated worktrees with command gates and integration — 1acd8f73
- fix(gateway): make browser back/forward skip redirect hops and no-op entries like Chrome — 2e39ce6f
- perf(gateway): drop redundant click round trips and report per-step bench overhead — 13ab5372
- fix(gateway): stop browser sessions falling back to the DuckDuckGo start tab — 7c6f1784
- perf(gateway): cut browser tool overhead and add steering benchmark — f56c4b1f
- fix(gateway): stop usage-limit warning notifications for provider subscriptions — 907898dd
- fix(messenger): resolve direct room display names — 92976c83
- fix(web): create project chats from sidebar action — 7a2d50d9

## [v0.1.979](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.979) — 2026-11-25

- test(messenger): bridged offline presence is hidden — 03ec886e
- fix(messenger): hide fake offline presence for bridged contacts — da044164
- fix(mobile): crop notification avatars to a circle — 4e757ff8
- chore: commit pending orchestration, catalogue and inventory changes — 33c0ca55
- fix(gateway-rust): preserve session sharing records and clear sharing on moves — a98a327e
- fix(messenger): bottom-left image reactions and avatar notification icon — 0237f08d
- test(gateway-rust): compare active mobile sessions — 02459bbc
- fix(gateway-rust): list owner mobile sessions — 56d14604
- test(gateway-rust): reject missing reminder sessions — 41ee74ce
- test(gateway-rust): cover update route authentication — e10261c2
- fix(gateway-rust): report update activation availability — d850eaad
- fix(gateway-rust): share node state with environment snapshot — 82c98568
- feat(gateway-rust): share provider catalogue with jobs — b1b89bf6
- feat(gateway-rust): mark ACP specialist turns that completed — 37992cc2
- fix(gateway-rust): route terminal tools to the project's bound node — 3cdcc349
- fix(gateway-rust): audit each bulk consent approval before the next — 88892b64
- fix(gateway-rust): add the openUI prompt section from the TypeScript reference — fc1a565b
- fix(gateway-rust): report usage totals only when every round has them — e1f4ac48
- feat(gateway-rust): persist and serve the user's navigation order — 169d4747
- fix(gateway-rust): accept messenger attachment commands and keep them off the browser RPC — 0d99bfc3
- fix(gateway-rust): always re-ask consent for elevated terminal runs — bc780b68
- fix(gateway-rust): refresh chat mode tool sets from the TypeScript reference — 9c7c6998
- fix(gateway-rust): match browser policy aliases to the TypeScript reference — 1fe50b95
- chore(deps): update workspace dependencies — f70177e4
- test(contract): update storage schema expectations — e80b02dc
- feat(gateway-rust): discover models through native provider routes — caff5957
- test(orchestration): cover persistence and restart recovery — bd5a3abe
- fix(messenger): improve timeline positioning and image loading — 654bf05f
- feat(web): improve Catalogue navigation and show installed skills — f52370fd
- test: update project row selector — cff103a6
- feat: update chat and messenger workflows — 6df90128
- feat(gateway-rust): serve provider connection probes natively, test chat-session routes — c8b2ecc8
- feat: update messenger and gateway integrations — 64a8e8c5
- fix(release): preserve gateway runtime when bundling AppImage — 48fd2ff3
- fix(release): disable stripping during Linux AppImage bundling — 4b1c9ac9
- feat(messenger): preview attachments in Android and browser notifications — 8483b692
- fix: improve chat workflows and remote execution — 414e95b3
- fix(gateway-rust): allow project members to select projects — 7e26950d
- fix(gateway-rust): include shared sessions in project views — 36168e69
- docs(gateway-rust): refresh API inventory — 9be13c6a
- feat(gateway-rust): stream shared chat sessions — 7c57cd32
- feat(gateway-rust): allow shared session message reads — 1c152f9b
- feat(gateway-rust): allow shared session detail reads — 00ec1dcf
- feat(gateway-rust): add project membership management — 3c3969f2
- fix(gateway): use the gateway origin for internal chat turns — d573a233
- feat: update chat experience and gateway tooling — ed54fbb8
- fix(chat): preserve gutters and steering default — f214dcb3
- fix(web): avoid duplicate saved chat messages — 7b22f447
- fix(test): align registry and session schema tests — 48e0370f
- feat: improve project chat sharing and session routing — 60228a7a
- fix(contract): pass TurnSelection to the routes evidence ChatFactory double — 26dea230
- feat(chat): steer is the default streaming send action, Alt+Enter queues — 7ef4dade
- chore(contract): recapture interface manifest after ACP settle and delivery-state changes — 3273bc42
- fix(workflow): settle ACP workers only after their agent process group is gone — 640bf14c
- feat(team): show sent/received/read delivery state on the user's team chat messages — 5a27db9e
- feat: messenger linked bodies, session selector show-more, preview and agent-loop fixes, gateway-rust fail-closed mounts — 05df9ebb
- feat: one sent/received/read delivery indicator across chat and messenger list, with typing in the chat list — 1b1964f2
- test(gateway-rust): map verified composed-application tests for browser screenshot and preview files — 2385a510
- chore(gateway-rust): read Node routes and client request paths with the AST — 0b4841f4
- chore(gateway-rust): review background services from the Node source with the AST — 9155ecad
- chore(gateway-rust): read Node WebSocket frame candidates with the TypeScript AST — e542b4ec
- feat(gateway-rust): apply the web response style to prompts and ACP turns — e8f21fcc
- fix(gateway): expire idle ACP sessions for every provider, not just codex — 49c685a6
- feat(gateway-rust): send ACP model and effort choices and fail refused ones — a6e9a8f4
- feat(gateway-rust): queue chat sends and send-now through the binary — 8ce13743
- feat(gateway-rust): honor the web chat options the binary can apply — 65234f9d
- feat(gateway-rust): run scheduled job triggers through the consent executor — 3372b3c0
- test(gateway): cover ACP session stops on real child processes — a1a83f4c
- test(gateway): give the plan-run worktree setup a longer hook timeout — e758be6d
- test(gateway): correct fixture types in the orchestration tests — ffe7532c
- chore(contract): recapture interface manifest after the plan lease — bda38e4d
- feat(web): show Git-observed scope evidence under plan attempts — cfd754f0
- test(gateway): add a live-model check that halts a real request — 428bfaa3
- test(gateway): stop an in-flight model request when the gateway closes — 5dfb1aad
- fix(gateway): keep one owner of plan state per database — adcf18ba
- feat(gateway): re-verify a stale writer against the integration head before it merges — af41f574
- fix(gateway-rust): wake queued chat turns when a device change or capacity lease releases — 4a538cf2
- test(gateway): recover an attempt left running by a restart when the gateway boots — 464e3eaa
- test(gateway): add a live-model plan run that writes and integrates a file — 32297c1c
- test(gateway): check dependency handoff and non-coding artifact gates — 1a10cf74
- docs(gateway-rust): record the missing queued chat message path — 151df801
- test(gateway-rust): map eleven WebSocket frames that binary tests read and check — c59739f3
- test(gateway-rust): drive consent approve-all and repo proposal routes through the binary — fa41c09e
- feat(gateway-rust): inventory voice-assistant, screen-share relay and client WebSocket frames — 62de62e2
- feat(gateway-rust): inventory WebSocket frames sent outside ws.ts — 4ac98f32
- test(gateway-rust): map built-in provider models and reset through the binary — 6aa01638
- feat(gateway-rust): broadcast thread.status and make stop cancel the native turn — 2fba9141
- fix(gateway-rust): run chat file tools through PathGuard and create missing files — a975b636
- chore(contract): recapture interface manifest after the worker fix — 19629d9c
- fix(orchestration): fail a workflow attempt whose model request returns no answer — 4f01c952
- chore(contract): recapture interface manifest at HEAD — 1cdaf552
- feat(gateway-rust): test thread send, steer, approve, stop and interrupt through the binary — 8f4770c0
- feat(gateway-rust): serve commit-message generation through the composed binary — d70e3e9a
- feat(gateway-rust): test local git routes through the composed binary — 83de8533
- feat(gateway-rust): generate session titles through the composed runtime — 6de8f85d
- docs(workflow): correct the manifest drift note for committed HEAD — 3684a4b9
- feat(gateway-rust): serve WebSocket node grants from the composed runtime — 1fd49a6c
- docs(workflow): correct the interface manifest drift note — 15ce8e04
- feat(web): answer worker prompts from the plan run panel — 24367b15
- fix(gateway): let a plan run's owner answer its worker consent prompts — 90a6a8a4
- feat(web): add a plan-run panel to the plan dialog — 700a1d2f
- feat(gateway): bind ACP coding agents as plan-run workers — a989d126
- feat(gateway-rust): mount WebSocket consent decisions and map 42 more reviewed binary tests — bcd6d74b
- build(gateway-rust): keep gate builds inside a small terminal cgroup — b3e8acc4
- feat(gateway): let plans protect paths from workers and show each task's resources — e43bb358
- test(gateway): run one plan twice and keep both runs' history — 1b992350
- feat(gateway): add plan.run chat tools and make workflow stops reach commands and approvals — 62d31b39
- test(gateway): run command gates through the real consent executor — 0f3e768a
- test(gateway): show task dependencies, workers and cancel over the plan-run HTTP routes — 24ab9253
- test(gateway): assert dependency edges in the end-to-end plan run view — b3f93539
- test(gateway): check writer tool exposure through the real worker — 159fc50b
- feat(gateway): run plan tasks in isolated worktrees with command gates and integration — 1acd8f73
- fix(gateway): make browser back/forward skip redirect hops and no-op entries like Chrome — 2e39ce6f
- perf(gateway): drop redundant click round trips and report per-step bench overhead — 13ab5372
- fix(gateway): stop browser sessions falling back to the DuckDuckGo start tab — 7c6f1784
- perf(gateway): cut browser tool overhead and add steering benchmark — f56c4b1f
- fix(gateway): stop usage-limit warning notifications for provider subscriptions — 907898dd
- fix(messenger): resolve direct room display names — 92976c83
- fix(web): create project chats from sidebar action — 7a2d50d9

Bridged contacts (Teams, WhatsApp) no longer show a misleading grey offline dot.

## [v0.1.978](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.978) — 2026-11-25

- fix(mobile): crop notification avatars to a circle — 4e757ff8
- chore: commit pending orchestration, catalogue and inventory changes — 33c0ca55
- fix(gateway-rust): preserve session sharing records and clear sharing on moves — a98a327e
- fix(messenger): bottom-left image reactions and avatar notification icon — 0237f08d
- test(gateway-rust): compare active mobile sessions — 02459bbc
- fix(gateway-rust): list owner mobile sessions — 56d14604
- test(gateway-rust): reject missing reminder sessions — 41ee74ce
- test(gateway-rust): cover update route authentication — e10261c2
- fix(gateway-rust): report update activation availability — d850eaad
- fix(gateway-rust): share node state with environment snapshot — 82c98568
- feat(gateway-rust): share provider catalogue with jobs — b1b89bf6
- feat(gateway-rust): mark ACP specialist turns that completed — 37992cc2
- fix(gateway-rust): route terminal tools to the project's bound node — 3cdcc349
- fix(gateway-rust): audit each bulk consent approval before the next — 88892b64
- fix(gateway-rust): add the openUI prompt section from the TypeScript reference — fc1a565b
- fix(gateway-rust): report usage totals only when every round has them — e1f4ac48
- feat(gateway-rust): persist and serve the user's navigation order — 169d4747
- fix(gateway-rust): accept messenger attachment commands and keep them off the browser RPC — 0d99bfc3
- fix(gateway-rust): always re-ask consent for elevated terminal runs — bc780b68
- fix(gateway-rust): refresh chat mode tool sets from the TypeScript reference — 9c7c6998
- fix(gateway-rust): match browser policy aliases to the TypeScript reference — 1fe50b95
- chore(deps): update workspace dependencies — f70177e4
- test(contract): update storage schema expectations — e80b02dc
- feat(gateway-rust): discover models through native provider routes — caff5957
- test(orchestration): cover persistence and restart recovery — bd5a3abe
- fix(messenger): improve timeline positioning and image loading — 654bf05f
- feat(web): improve Catalogue navigation and show installed skills — f52370fd
- test: update project row selector — cff103a6
- feat: update chat and messenger workflows — 6df90128
- feat(gateway-rust): serve provider connection probes natively, test chat-session routes — c8b2ecc8
- feat: update messenger and gateway integrations — 64a8e8c5
- fix(release): preserve gateway runtime when bundling AppImage — 48fd2ff3
- fix(release): disable stripping during Linux AppImage bundling — 4b1c9ac9
- feat(messenger): preview attachments in Android and browser notifications — 8483b692
- fix: improve chat workflows and remote execution — 414e95b3
- fix(gateway-rust): allow project members to select projects — 7e26950d
- fix(gateway-rust): include shared sessions in project views — 36168e69
- docs(gateway-rust): refresh API inventory — 9be13c6a
- feat(gateway-rust): stream shared chat sessions — 7c57cd32
- feat(gateway-rust): allow shared session message reads — 1c152f9b
- feat(gateway-rust): allow shared session detail reads — 00ec1dcf
- feat(gateway-rust): add project membership management — 3c3969f2
- fix(gateway): use the gateway origin for internal chat turns — d573a233
- feat: update chat experience and gateway tooling — ed54fbb8
- fix(chat): preserve gutters and steering default — f214dcb3
- fix(web): avoid duplicate saved chat messages — 7b22f447
- fix(test): align registry and session schema tests — 48e0370f
- feat: improve project chat sharing and session routing — 60228a7a
- fix(contract): pass TurnSelection to the routes evidence ChatFactory double — 26dea230
- feat(chat): steer is the default streaming send action, Alt+Enter queues — 7ef4dade
- chore(contract): recapture interface manifest after ACP settle and delivery-state changes — 3273bc42
- fix(workflow): settle ACP workers only after their agent process group is gone — 640bf14c
- feat(team): show sent/received/read delivery state on the user's team chat messages — 5a27db9e
- feat: messenger linked bodies, session selector show-more, preview and agent-loop fixes, gateway-rust fail-closed mounts — 05df9ebb
- feat: one sent/received/read delivery indicator across chat and messenger list, with typing in the chat list — 1b1964f2
- test(gateway-rust): map verified composed-application tests for browser screenshot and preview files — 2385a510
- chore(gateway-rust): read Node routes and client request paths with the AST — 0b4841f4
- chore(gateway-rust): review background services from the Node source with the AST — 9155ecad
- chore(gateway-rust): read Node WebSocket frame candidates with the TypeScript AST — e542b4ec
- feat(gateway-rust): apply the web response style to prompts and ACP turns — e8f21fcc
- fix(gateway): expire idle ACP sessions for every provider, not just codex — 49c685a6
- feat(gateway-rust): send ACP model and effort choices and fail refused ones — a6e9a8f4
- feat(gateway-rust): queue chat sends and send-now through the binary — 8ce13743
- feat(gateway-rust): honor the web chat options the binary can apply — 65234f9d
- feat(gateway-rust): run scheduled job triggers through the consent executor — 3372b3c0
- test(gateway): cover ACP session stops on real child processes — a1a83f4c
- test(gateway): give the plan-run worktree setup a longer hook timeout — e758be6d
- test(gateway): correct fixture types in the orchestration tests — ffe7532c
- chore(contract): recapture interface manifest after the plan lease — bda38e4d
- feat(web): show Git-observed scope evidence under plan attempts — cfd754f0
- test(gateway): add a live-model check that halts a real request — 428bfaa3
- test(gateway): stop an in-flight model request when the gateway closes — 5dfb1aad
- fix(gateway): keep one owner of plan state per database — adcf18ba
- feat(gateway): re-verify a stale writer against the integration head before it merges — af41f574
- fix(gateway-rust): wake queued chat turns when a device change or capacity lease releases — 4a538cf2
- test(gateway): recover an attempt left running by a restart when the gateway boots — 464e3eaa
- test(gateway): add a live-model plan run that writes and integrates a file — 32297c1c
- test(gateway): check dependency handoff and non-coding artifact gates — 1a10cf74
- docs(gateway-rust): record the missing queued chat message path — 151df801
- test(gateway-rust): map eleven WebSocket frames that binary tests read and check — c59739f3
- test(gateway-rust): drive consent approve-all and repo proposal routes through the binary — fa41c09e
- feat(gateway-rust): inventory voice-assistant, screen-share relay and client WebSocket frames — 62de62e2
- feat(gateway-rust): inventory WebSocket frames sent outside ws.ts — 4ac98f32
- test(gateway-rust): map built-in provider models and reset through the binary — 6aa01638
- feat(gateway-rust): broadcast thread.status and make stop cancel the native turn — 2fba9141
- fix(gateway-rust): run chat file tools through PathGuard and create missing files — a975b636
- chore(contract): recapture interface manifest after the worker fix — 19629d9c
- fix(orchestration): fail a workflow attempt whose model request returns no answer — 4f01c952
- chore(contract): recapture interface manifest at HEAD — 1cdaf552
- feat(gateway-rust): test thread send, steer, approve, stop and interrupt through the binary — 8f4770c0
- feat(gateway-rust): serve commit-message generation through the composed binary — d70e3e9a
- feat(gateway-rust): test local git routes through the composed binary — 83de8533
- feat(gateway-rust): generate session titles through the composed runtime — 6de8f85d
- docs(workflow): correct the manifest drift note for committed HEAD — 3684a4b9
- feat(gateway-rust): serve WebSocket node grants from the composed runtime — 1fd49a6c
- docs(workflow): correct the interface manifest drift note — 15ce8e04
- feat(web): answer worker prompts from the plan run panel — 24367b15
- fix(gateway): let a plan run's owner answer its worker consent prompts — 90a6a8a4
- feat(web): add a plan-run panel to the plan dialog — 700a1d2f
- feat(gateway): bind ACP coding agents as plan-run workers — a989d126
- feat(gateway-rust): mount WebSocket consent decisions and map 42 more reviewed binary tests — bcd6d74b
- build(gateway-rust): keep gate builds inside a small terminal cgroup — b3e8acc4
- feat(gateway): let plans protect paths from workers and show each task's resources — e43bb358
- test(gateway): run one plan twice and keep both runs' history — 1b992350
- feat(gateway): add plan.run chat tools and make workflow stops reach commands and approvals — 62d31b39
- test(gateway): run command gates through the real consent executor — 0f3e768a
- test(gateway): show task dependencies, workers and cancel over the plan-run HTTP routes — 24ab9253
- test(gateway): assert dependency edges in the end-to-end plan run view — b3f93539
- test(gateway): check writer tool exposure through the real worker — 159fc50b
- feat(gateway): run plan tasks in isolated worktrees with command gates and integration — 1acd8f73
- fix(gateway): make browser back/forward skip redirect hops and no-op entries like Chrome — 2e39ce6f
- perf(gateway): drop redundant click round trips and report per-step bench overhead — 13ab5372
- fix(gateway): stop browser sessions falling back to the DuckDuckGo start tab — 7c6f1784
- perf(gateway): cut browser tool overhead and add steering benchmark — f56c4b1f
- fix(gateway): stop usage-limit warning notifications for provider subscriptions — 907898dd
- fix(messenger): resolve direct room display names — 92976c83
- fix(web): create project chats from sidebar action — 7a2d50d9

Messenger notification profile pictures are round again.

## [v0.1.977](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.977) — 2026-11-25

- chore: commit pending orchestration, catalogue and inventory changes — 4b4214a5
- fix(messenger): bottom-left image reactions and avatar notification icon — 0237f08d
- test(gateway-rust): compare active mobile sessions — 02459bbc
- fix(gateway-rust): list owner mobile sessions — 56d14604
- test(gateway-rust): reject missing reminder sessions — 41ee74ce
- test(gateway-rust): cover update route authentication — e10261c2
- fix(gateway-rust): report update activation availability — d850eaad
- fix(gateway-rust): share node state with environment snapshot — 82c98568
- feat(gateway-rust): share provider catalogue with jobs — b1b89bf6
- feat(gateway-rust): mark ACP specialist turns that completed — 37992cc2
- fix(gateway-rust): route terminal tools to the project's bound node — 3cdcc349
- fix(gateway-rust): audit each bulk consent approval before the next — 88892b64
- fix(gateway-rust): add the openUI prompt section from the TypeScript reference — fc1a565b
- fix(gateway-rust): report usage totals only when every round has them — e1f4ac48
- feat(gateway-rust): persist and serve the user's navigation order — 169d4747
- fix(gateway-rust): accept messenger attachment commands and keep them off the browser RPC — 0d99bfc3
- fix(gateway-rust): always re-ask consent for elevated terminal runs — bc780b68
- fix(gateway-rust): refresh chat mode tool sets from the TypeScript reference — 9c7c6998
- fix(gateway-rust): match browser policy aliases to the TypeScript reference — 1fe50b95
- chore(deps): update workspace dependencies — f70177e4
- test(contract): update storage schema expectations — e80b02dc
- feat(gateway-rust): discover models through native provider routes — caff5957
- test(orchestration): cover persistence and restart recovery — bd5a3abe
- fix(messenger): improve timeline positioning and image loading — 654bf05f
- feat(web): improve Catalogue navigation and show installed skills — f52370fd
- test: update project row selector — cff103a6
- feat: update chat and messenger workflows — 6df90128
- feat(gateway-rust): serve provider connection probes natively, test chat-session routes — c8b2ecc8
- feat: update messenger and gateway integrations — 64a8e8c5
- fix(release): preserve gateway runtime when bundling AppImage — 48fd2ff3
- fix(release): disable stripping during Linux AppImage bundling — 4b1c9ac9
- feat(messenger): preview attachments in Android and browser notifications — 8483b692
- fix: improve chat workflows and remote execution — 414e95b3
- fix(gateway-rust): allow project members to select projects — 7e26950d
- fix(gateway-rust): include shared sessions in project views — 36168e69
- docs(gateway-rust): refresh API inventory — 9be13c6a
- feat(gateway-rust): stream shared chat sessions — 7c57cd32
- feat(gateway-rust): allow shared session message reads — 1c152f9b
- feat(gateway-rust): allow shared session detail reads — 00ec1dcf
- feat(gateway-rust): add project membership management — 3c3969f2
- fix(gateway): use the gateway origin for internal chat turns — d573a233
- feat: update chat experience and gateway tooling — ed54fbb8
- fix(chat): preserve gutters and steering default — f214dcb3
- fix(web): avoid duplicate saved chat messages — 7b22f447
- fix(test): align registry and session schema tests — 48e0370f
- feat: improve project chat sharing and session routing — 60228a7a
- fix(contract): pass TurnSelection to the routes evidence ChatFactory double — 26dea230
- feat(chat): steer is the default streaming send action, Alt+Enter queues — 7ef4dade
- chore(contract): recapture interface manifest after ACP settle and delivery-state changes — 3273bc42
- fix(workflow): settle ACP workers only after their agent process group is gone — 640bf14c
- feat(team): show sent/received/read delivery state on the user's team chat messages — 5a27db9e
- feat: messenger linked bodies, session selector show-more, preview and agent-loop fixes, gateway-rust fail-closed mounts — 05df9ebb
- feat: one sent/received/read delivery indicator across chat and messenger list, with typing in the chat list — 1b1964f2
- test(gateway-rust): map verified composed-application tests for browser screenshot and preview files — 2385a510
- chore(gateway-rust): read Node routes and client request paths with the AST — 0b4841f4
- chore(gateway-rust): review background services from the Node source with the AST — 9155ecad
- chore(gateway-rust): read Node WebSocket frame candidates with the TypeScript AST — e542b4ec
- feat(gateway-rust): apply the web response style to prompts and ACP turns — e8f21fcc
- fix(gateway): expire idle ACP sessions for every provider, not just codex — 49c685a6
- feat(gateway-rust): send ACP model and effort choices and fail refused ones — a6e9a8f4
- feat(gateway-rust): queue chat sends and send-now through the binary — 8ce13743
- feat(gateway-rust): honor the web chat options the binary can apply — 65234f9d
- feat(gateway-rust): run scheduled job triggers through the consent executor — 3372b3c0
- test(gateway): cover ACP session stops on real child processes — a1a83f4c
- test(gateway): give the plan-run worktree setup a longer hook timeout — e758be6d
- test(gateway): correct fixture types in the orchestration tests — ffe7532c
- chore(contract): recapture interface manifest after the plan lease — bda38e4d
- feat(web): show Git-observed scope evidence under plan attempts — cfd754f0
- test(gateway): add a live-model check that halts a real request — 428bfaa3
- test(gateway): stop an in-flight model request when the gateway closes — 5dfb1aad
- fix(gateway): keep one owner of plan state per database — adcf18ba
- feat(gateway): re-verify a stale writer against the integration head before it merges — af41f574
- fix(gateway-rust): wake queued chat turns when a device change or capacity lease releases — 4a538cf2
- test(gateway): recover an attempt left running by a restart when the gateway boots — 464e3eaa
- test(gateway): add a live-model plan run that writes and integrates a file — 32297c1c
- test(gateway): check dependency handoff and non-coding artifact gates — 1a10cf74
- docs(gateway-rust): record the missing queued chat message path — 151df801
- test(gateway-rust): map eleven WebSocket frames that binary tests read and check — c59739f3
- test(gateway-rust): drive consent approve-all and repo proposal routes through the binary — fa41c09e
- feat(gateway-rust): inventory voice-assistant, screen-share relay and client WebSocket frames — 62de62e2
- feat(gateway-rust): inventory WebSocket frames sent outside ws.ts — 4ac98f32
- test(gateway-rust): map built-in provider models and reset through the binary — 6aa01638
- feat(gateway-rust): broadcast thread.status and make stop cancel the native turn — 2fba9141
- fix(gateway-rust): run chat file tools through PathGuard and create missing files — a975b636
- chore(contract): recapture interface manifest after the worker fix — 19629d9c
- fix(orchestration): fail a workflow attempt whose model request returns no answer — 4f01c952
- chore(contract): recapture interface manifest at HEAD — 1cdaf552
- feat(gateway-rust): test thread send, steer, approve, stop and interrupt through the binary — 8f4770c0
- feat(gateway-rust): serve commit-message generation through the composed binary — d70e3e9a
- feat(gateway-rust): test local git routes through the composed binary — 83de8533
- feat(gateway-rust): generate session titles through the composed runtime — 6de8f85d
- docs(workflow): correct the manifest drift note for committed HEAD — 3684a4b9
- feat(gateway-rust): serve WebSocket node grants from the composed runtime — 1fd49a6c
- docs(workflow): correct the interface manifest drift note — 15ce8e04
- feat(web): answer worker prompts from the plan run panel — 24367b15
- fix(gateway): let a plan run's owner answer its worker consent prompts — 90a6a8a4
- feat(web): add a plan-run panel to the plan dialog — 700a1d2f
- feat(gateway): bind ACP coding agents as plan-run workers — a989d126
- feat(gateway-rust): mount WebSocket consent decisions and map 42 more reviewed binary tests — bcd6d74b
- build(gateway-rust): keep gate builds inside a small terminal cgroup — b3e8acc4
- feat(gateway): let plans protect paths from workers and show each task's resources — e43bb358
- test(gateway): run one plan twice and keep both runs' history — 1b992350
- feat(gateway): add plan.run chat tools and make workflow stops reach commands and approvals — 62d31b39
- test(gateway): run command gates through the real consent executor — 0f3e768a
- test(gateway): show task dependencies, workers and cancel over the plan-run HTTP routes — 24ab9253
- test(gateway): assert dependency edges in the end-to-end plan run view — b3f93539
- test(gateway): check writer tool exposure through the real worker — 159fc50b
- feat(gateway): run plan tasks in isolated worktrees with command gates and integration — 1acd8f73
- fix(gateway): make browser back/forward skip redirect hops and no-op entries like Chrome — 2e39ce6f
- perf(gateway): drop redundant click round trips and report per-step bench overhead — 13ab5372
- fix(gateway): stop browser sessions falling back to the DuckDuckGo start tab — 7c6f1784
- perf(gateway): cut browser tool overhead and add steering benchmark — f56c4b1f
- fix(gateway): stop usage-limit warning notifications for provider subscriptions — 907898dd
- fix(messenger): resolve direct room display names — 92976c83
- fix(web): create project chats from sidebar action — 7a2d50d9

Messenger image reactions move to the bottom-left and the avatar notification icon is fixed.

## [v0.1.976](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.976) — 2026-11-25

- test: update project row selector — cff103a6
- feat: update chat and messenger workflows — 6df90128
- feat(gateway-rust): serve provider connection probes natively, test chat-session routes — c8b2ecc8
- feat: update messenger and gateway integrations — 64a8e8c5
- fix(release): preserve gateway runtime when bundling AppImage — 48fd2ff3
- fix(release): disable stripping during Linux AppImage bundling — 4b1c9ac9
- feat(messenger): preview attachments in Android and browser notifications — 8483b692
- fix: improve chat workflows and remote execution — 414e95b3
- fix(gateway-rust): allow project members to select projects — 7e26950d
- fix(gateway-rust): include shared sessions in project views — 36168e69
- docs(gateway-rust): refresh API inventory — 9be13c6a
- feat(gateway-rust): stream shared chat sessions — 7c57cd32
- feat(gateway-rust): allow shared session message reads — 1c152f9b
- feat(gateway-rust): allow shared session detail reads — 00ec1dcf
- feat(gateway-rust): add project membership management — 3c3969f2
- fix(gateway): use the gateway origin for internal chat turns — d573a233
- feat: update chat experience and gateway tooling — ed54fbb8
- fix(chat): preserve gutters and steering default — f214dcb3
- fix(web): avoid duplicate saved chat messages — 7b22f447
- fix(test): align registry and session schema tests — 48e0370f
- feat: improve project chat sharing and session routing — 60228a7a
- fix(contract): pass TurnSelection to the routes evidence ChatFactory double — 26dea230
- feat(chat): steer is the default streaming send action, Alt+Enter queues — 7ef4dade
- chore(contract): recapture interface manifest after ACP settle and delivery-state changes — 3273bc42
- fix(workflow): settle ACP workers only after their agent process group is gone — 640bf14c
- feat(team): show sent/received/read delivery state on the user's team chat messages — 5a27db9e
- feat: messenger linked bodies, session selector show-more, preview and agent-loop fixes, gateway-rust fail-closed mounts — 05df9ebb
- feat: one sent/received/read delivery indicator across chat and messenger list, with typing in the chat list — 1b1964f2
- test(gateway-rust): map verified composed-application tests for browser screenshot and preview files — 2385a510
- chore(gateway-rust): read Node routes and client request paths with the AST — 0b4841f4
- chore(gateway-rust): review background services from the Node source with the AST — 9155ecad
- chore(gateway-rust): read Node WebSocket frame candidates with the TypeScript AST — e542b4ec
- feat(gateway-rust): apply the web response style to prompts and ACP turns — e8f21fcc
- fix(gateway): expire idle ACP sessions for every provider, not just codex — 49c685a6
- feat(gateway-rust): send ACP model and effort choices and fail refused ones — a6e9a8f4
- feat(gateway-rust): queue chat sends and send-now through the binary — 8ce13743
- feat(gateway-rust): honor the web chat options the binary can apply — 65234f9d
- feat(gateway-rust): run scheduled job triggers through the consent executor — 3372b3c0
- test(gateway): cover ACP session stops on real child processes — a1a83f4c
- test(gateway): give the plan-run worktree setup a longer hook timeout — e758be6d
- test(gateway): correct fixture types in the orchestration tests — ffe7532c
- chore(contract): recapture interface manifest after the plan lease — bda38e4d
- feat(web): show Git-observed scope evidence under plan attempts — cfd754f0
- test(gateway): add a live-model check that halts a real request — 428bfaa3
- test(gateway): stop an in-flight model request when the gateway closes — 5dfb1aad
- fix(gateway): keep one owner of plan state per database — adcf18ba
- feat(gateway): re-verify a stale writer against the integration head before it merges — af41f574
- fix(gateway-rust): wake queued chat turns when a device change or capacity lease releases — 4a538cf2
- test(gateway): recover an attempt left running by a restart when the gateway boots — 464e3eaa
- test(gateway): add a live-model plan run that writes and integrates a file — 32297c1c
- test(gateway): check dependency handoff and non-coding artifact gates — 1a10cf74
- docs(gateway-rust): record the missing queued chat message path — 151df801
- test(gateway-rust): map eleven WebSocket frames that binary tests read and check — c59739f3
- test(gateway-rust): drive consent approve-all and repo proposal routes through the binary — fa41c09e
- feat(gateway-rust): inventory voice-assistant, screen-share relay and client WebSocket frames — 62de62e2
- feat(gateway-rust): inventory WebSocket frames sent outside ws.ts — 4ac98f32
- test(gateway-rust): map built-in provider models and reset through the binary — 6aa01638
- feat(gateway-rust): broadcast thread.status and make stop cancel the native turn — 2fba9141
- fix(gateway-rust): run chat file tools through PathGuard and create missing files — a975b636
- chore(contract): recapture interface manifest after the worker fix — 19629d9c
- fix(orchestration): fail a workflow attempt whose model request returns no answer — 4f01c952
- chore(contract): recapture interface manifest at HEAD — 1cdaf552
- feat(gateway-rust): test thread send, steer, approve, stop and interrupt through the binary — 8f4770c0
- feat(gateway-rust): serve commit-message generation through the composed binary — d70e3e9a
- feat(gateway-rust): test local git routes through the composed binary — 83de8533
- feat(gateway-rust): generate session titles through the composed runtime — 6de8f85d
- docs(workflow): correct the manifest drift note for committed HEAD — 3684a4b9
- feat(gateway-rust): serve WebSocket node grants from the composed runtime — 1fd49a6c
- docs(workflow): correct the interface manifest drift note — 15ce8e04
- feat(web): answer worker prompts from the plan run panel — 24367b15
- fix(gateway): let a plan run's owner answer its worker consent prompts — 90a6a8a4
- feat(web): add a plan-run panel to the plan dialog — 700a1d2f
- feat(gateway): bind ACP coding agents as plan-run workers — a989d126
- feat(gateway-rust): mount WebSocket consent decisions and map 42 more reviewed binary tests — bcd6d74b
- build(gateway-rust): keep gate builds inside a small terminal cgroup — b3e8acc4
- feat(gateway): let plans protect paths from workers and show each task's resources — e43bb358
- test(gateway): run one plan twice and keep both runs' history — 1b992350
- feat(gateway): add plan.run chat tools and make workflow stops reach commands and approvals — 62d31b39
- test(gateway): run command gates through the real consent executor — 0f3e768a
- test(gateway): show task dependencies, workers and cancel over the plan-run HTTP routes — 24ab9253
- test(gateway): assert dependency edges in the end-to-end plan run view — b3f93539
- test(gateway): check writer tool exposure through the real worker — 159fc50b
- feat(gateway): run plan tasks in isolated worktrees with command gates and integration — 1acd8f73
- fix(gateway): make browser back/forward skip redirect hops and no-op entries like Chrome — 2e39ce6f
- perf(gateway): drop redundant click round trips and report per-step bench overhead — 13ab5372
- fix(gateway): stop browser sessions falling back to the DuckDuckGo start tab — 7c6f1784
- perf(gateway): cut browser tool overhead and add steering benchmark — f56c4b1f
- fix(gateway): stop usage-limit warning notifications for provider subscriptions — 907898dd
- fix(messenger): resolve direct room display names — 92976c83
- fix(web): create project chats from sidebar action — 7a2d50d9

## [v0.1.975](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.975) — 2026-11-24

- feat(messenger): preview attachments in Android and browser notifications — 8483b692
- fix: improve chat workflows and remote execution — 414e95b3
- fix(gateway-rust): allow project members to select projects — 7e26950d
- fix(gateway-rust): include shared sessions in project views — 36168e69
- docs(gateway-rust): refresh API inventory — 9be13c6a
- feat(gateway-rust): stream shared chat sessions — 7c57cd32
- feat(gateway-rust): allow shared session message reads — 1c152f9b
- feat(gateway-rust): allow shared session detail reads — 00ec1dcf
- feat(gateway-rust): add project membership management — 3c3969f2
- fix(gateway): use the gateway origin for internal chat turns — d573a233
- feat: update chat experience and gateway tooling — ed54fbb8
- fix(chat): preserve gutters and steering default — f214dcb3
- fix(web): avoid duplicate saved chat messages — 7b22f447
- fix(test): align registry and session schema tests — 48e0370f
- feat: improve project chat sharing and session routing — 60228a7a
- fix(contract): pass TurnSelection to the routes evidence ChatFactory double — 26dea230
- feat(chat): steer is the default streaming send action, Alt+Enter queues — 7ef4dade
- chore(contract): recapture interface manifest after ACP settle and delivery-state changes — 3273bc42
- fix(workflow): settle ACP workers only after their agent process group is gone — 640bf14c
- feat(team): show sent/received/read delivery state on the user's team chat messages — 5a27db9e
- feat: messenger linked bodies, session selector show-more, preview and agent-loop fixes, gateway-rust fail-closed mounts — 05df9ebb
- feat: one sent/received/read delivery indicator across chat and messenger list, with typing in the chat list — 1b1964f2
- test(gateway-rust): map verified composed-application tests for browser screenshot and preview files — 2385a510
- chore(gateway-rust): read Node routes and client request paths with the AST — 0b4841f4
- chore(gateway-rust): review background services from the Node source with the AST — 9155ecad
- chore(gateway-rust): read Node WebSocket frame candidates with the TypeScript AST — e542b4ec
- feat(gateway-rust): apply the web response style to prompts and ACP turns — e8f21fcc
- fix(gateway): expire idle ACP sessions for every provider, not just codex — 49c685a6
- feat(gateway-rust): send ACP model and effort choices and fail refused ones — a6e9a8f4
- feat(gateway-rust): queue chat sends and send-now through the binary — 8ce13743
- feat(gateway-rust): honor the web chat options the binary can apply — 65234f9d
- feat(gateway-rust): run scheduled job triggers through the consent executor — 3372b3c0
- test(gateway): cover ACP session stops on real child processes — a1a83f4c
- test(gateway): give the plan-run worktree setup a longer hook timeout — e758be6d
- test(gateway): correct fixture types in the orchestration tests — ffe7532c
- chore(contract): recapture interface manifest after the plan lease — bda38e4d
- feat(web): show Git-observed scope evidence under plan attempts — cfd754f0
- test(gateway): add a live-model check that halts a real request — 428bfaa3
- test(gateway): stop an in-flight model request when the gateway closes — 5dfb1aad
- fix(gateway): keep one owner of plan state per database — adcf18ba
- feat(gateway): re-verify a stale writer against the integration head before it merges — af41f574
- fix(gateway-rust): wake queued chat turns when a device change or capacity lease releases — 4a538cf2
- test(gateway): recover an attempt left running by a restart when the gateway boots — 464e3eaa
- test(gateway): add a live-model plan run that writes and integrates a file — 32297c1c
- test(gateway): check dependency handoff and non-coding artifact gates — 1a10cf74
- docs(gateway-rust): record the missing queued chat message path — 151df801
- test(gateway-rust): map eleven WebSocket frames that binary tests read and check — c59739f3
- test(gateway-rust): drive consent approve-all and repo proposal routes through the binary — fa41c09e
- feat(gateway-rust): inventory voice-assistant, screen-share relay and client WebSocket frames — 62de62e2
- feat(gateway-rust): inventory WebSocket frames sent outside ws.ts — 4ac98f32
- test(gateway-rust): map built-in provider models and reset through the binary — 6aa01638
- feat(gateway-rust): broadcast thread.status and make stop cancel the native turn — 2fba9141
- fix(gateway-rust): run chat file tools through PathGuard and create missing files — a975b636
- chore(contract): recapture interface manifest after the worker fix — 19629d9c
- fix(orchestration): fail a workflow attempt whose model request returns no answer — 4f01c952
- chore(contract): recapture interface manifest at HEAD — 1cdaf552
- feat(gateway-rust): test thread send, steer, approve, stop and interrupt through the binary — 8f4770c0
- feat(gateway-rust): serve commit-message generation through the composed binary — d70e3e9a
- feat(gateway-rust): test local git routes through the composed binary — 83de8533
- feat(gateway-rust): generate session titles through the composed runtime — 6de8f85d
- docs(workflow): correct the manifest drift note for committed HEAD — 3684a4b9
- feat(gateway-rust): serve WebSocket node grants from the composed runtime — 1fd49a6c
- docs(workflow): correct the interface manifest drift note — 15ce8e04
- feat(web): answer worker prompts from the plan run panel — 24367b15
- fix(gateway): let a plan run's owner answer its worker consent prompts — 90a6a8a4
- feat(web): add a plan-run panel to the plan dialog — 700a1d2f
- feat(gateway): bind ACP coding agents as plan-run workers — a989d126
- feat(gateway-rust): mount WebSocket consent decisions and map 42 more reviewed binary tests — bcd6d74b
- build(gateway-rust): keep gate builds inside a small terminal cgroup — b3e8acc4
- feat(gateway): let plans protect paths from workers and show each task's resources — e43bb358
- test(gateway): run one plan twice and keep both runs' history — 1b992350
- feat(gateway): add plan.run chat tools and make workflow stops reach commands and approvals — 62d31b39
- test(gateway): run command gates through the real consent executor — 0f3e768a
- test(gateway): show task dependencies, workers and cancel over the plan-run HTTP routes — 24ab9253
- test(gateway): assert dependency edges in the end-to-end plan run view — b3f93539
- test(gateway): check writer tool exposure through the real worker — 159fc50b
- feat(gateway): run plan tasks in isolated worktrees with command gates and integration — 1acd8f73
- fix(gateway): make browser back/forward skip redirect hops and no-op entries like Chrome — 2e39ce6f
- perf(gateway): drop redundant click round trips and report per-step bench overhead — 13ab5372
- fix(gateway): stop browser sessions falling back to the DuckDuckGo start tab — 7c6f1784
- perf(gateway): cut browser tool overhead and add steering benchmark — f56c4b1f
- fix(gateway): stop usage-limit warning notifications for provider subscriptions — 907898dd
- fix(messenger): resolve direct room display names — 92976c83
- fix(web): create project chats from sidebar action — 7a2d50d9

## [v0.1.974](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.974) — 2026-11-24

- fix: improve chat workflows and remote execution — 414e95b3
- fix(gateway-rust): allow project members to select projects — 7e26950d
- fix(gateway-rust): include shared sessions in project views — 36168e69
- docs(gateway-rust): refresh API inventory — 9be13c6a
- feat(gateway-rust): stream shared chat sessions — 7c57cd32
- feat(gateway-rust): allow shared session message reads — 1c152f9b
- feat(gateway-rust): allow shared session detail reads — 00ec1dcf
- feat(gateway-rust): add project membership management — 3c3969f2
- fix(gateway): use the gateway origin for internal chat turns — d573a233
- feat: update chat experience and gateway tooling — ed54fbb8
- fix(chat): preserve gutters and steering default — f214dcb3
- fix(web): avoid duplicate saved chat messages — 7b22f447
- fix(test): align registry and session schema tests — 48e0370f
- feat: improve project chat sharing and session routing — 60228a7a
- fix(contract): pass TurnSelection to the routes evidence ChatFactory double — 26dea230
- feat(chat): steer is the default streaming send action, Alt+Enter queues — 7ef4dade
- chore(contract): recapture interface manifest after ACP settle and delivery-state changes — 3273bc42
- fix(workflow): settle ACP workers only after their agent process group is gone — 640bf14c
- feat(team): show sent/received/read delivery state on the user's team chat messages — 5a27db9e
- feat: messenger linked bodies, session selector show-more, preview and agent-loop fixes, gateway-rust fail-closed mounts — 05df9ebb
- feat: one sent/received/read delivery indicator across chat and messenger list, with typing in the chat list — 1b1964f2
- test(gateway-rust): map verified composed-application tests for browser screenshot and preview files — 2385a510
- chore(gateway-rust): read Node routes and client request paths with the AST — 0b4841f4
- chore(gateway-rust): review background services from the Node source with the AST — 9155ecad
- chore(gateway-rust): read Node WebSocket frame candidates with the TypeScript AST — e542b4ec
- feat(gateway-rust): apply the web response style to prompts and ACP turns — e8f21fcc
- fix(gateway): expire idle ACP sessions for every provider, not just codex — 49c685a6
- feat(gateway-rust): send ACP model and effort choices and fail refused ones — a6e9a8f4
- feat(gateway-rust): queue chat sends and send-now through the binary — 8ce13743
- feat(gateway-rust): honor the web chat options the binary can apply — 65234f9d
- feat(gateway-rust): run scheduled job triggers through the consent executor — 3372b3c0
- test(gateway): cover ACP session stops on real child processes — a1a83f4c
- test(gateway): give the plan-run worktree setup a longer hook timeout — e758be6d
- test(gateway): correct fixture types in the orchestration tests — ffe7532c
- chore(contract): recapture interface manifest after the plan lease — bda38e4d
- feat(web): show Git-observed scope evidence under plan attempts — cfd754f0
- test(gateway): add a live-model check that halts a real request — 428bfaa3
- test(gateway): stop an in-flight model request when the gateway closes — 5dfb1aad
- fix(gateway): keep one owner of plan state per database — adcf18ba
- feat(gateway): re-verify a stale writer against the integration head before it merges — af41f574
- fix(gateway-rust): wake queued chat turns when a device change or capacity lease releases — 4a538cf2
- test(gateway): recover an attempt left running by a restart when the gateway boots — 464e3eaa
- test(gateway): add a live-model plan run that writes and integrates a file — 32297c1c
- test(gateway): check dependency handoff and non-coding artifact gates — 1a10cf74
- docs(gateway-rust): record the missing queued chat message path — 151df801
- test(gateway-rust): map eleven WebSocket frames that binary tests read and check — c59739f3
- test(gateway-rust): drive consent approve-all and repo proposal routes through the binary — fa41c09e
- feat(gateway-rust): inventory voice-assistant, screen-share relay and client WebSocket frames — 62de62e2
- feat(gateway-rust): inventory WebSocket frames sent outside ws.ts — 4ac98f32
- test(gateway-rust): map built-in provider models and reset through the binary — 6aa01638
- feat(gateway-rust): broadcast thread.status and make stop cancel the native turn — 2fba9141
- fix(gateway-rust): run chat file tools through PathGuard and create missing files — a975b636
- chore(contract): recapture interface manifest after the worker fix — 19629d9c
- fix(orchestration): fail a workflow attempt whose model request returns no answer — 4f01c952
- chore(contract): recapture interface manifest at HEAD — 1cdaf552
- feat(gateway-rust): test thread send, steer, approve, stop and interrupt through the binary — 8f4770c0
- feat(gateway-rust): serve commit-message generation through the composed binary — d70e3e9a
- feat(gateway-rust): test local git routes through the composed binary — 83de8533
- feat(gateway-rust): generate session titles through the composed runtime — 6de8f85d
- docs(workflow): correct the manifest drift note for committed HEAD — 3684a4b9
- feat(gateway-rust): serve WebSocket node grants from the composed runtime — 1fd49a6c
- docs(workflow): correct the interface manifest drift note — 15ce8e04
- feat(web): answer worker prompts from the plan run panel — 24367b15
- fix(gateway): let a plan run's owner answer its worker consent prompts — 90a6a8a4
- feat(web): add a plan-run panel to the plan dialog — 700a1d2f
- feat(gateway): bind ACP coding agents as plan-run workers — a989d126
- feat(gateway-rust): mount WebSocket consent decisions and map 42 more reviewed binary tests — bcd6d74b
- build(gateway-rust): keep gate builds inside a small terminal cgroup — b3e8acc4
- feat(gateway): let plans protect paths from workers and show each task's resources — e43bb358
- test(gateway): run one plan twice and keep both runs' history — 1b992350
- feat(gateway): add plan.run chat tools and make workflow stops reach commands and approvals — 62d31b39
- test(gateway): run command gates through the real consent executor — 0f3e768a
- test(gateway): show task dependencies, workers and cancel over the plan-run HTTP routes — 24ab9253
- test(gateway): assert dependency edges in the end-to-end plan run view — b3f93539
- test(gateway): check writer tool exposure through the real worker — 159fc50b
- feat(gateway): run plan tasks in isolated worktrees with command gates and integration — 1acd8f73
- fix(gateway): make browser back/forward skip redirect hops and no-op entries like Chrome — 2e39ce6f
- perf(gateway): drop redundant click round trips and report per-step bench overhead — 13ab5372
- fix(gateway): stop browser sessions falling back to the DuckDuckGo start tab — 7c6f1784
- perf(gateway): cut browser tool overhead and add steering benchmark — f56c4b1f
- fix(gateway): stop usage-limit warning notifications for provider subscriptions — 907898dd
- fix(messenger): resolve direct room display names — 92976c83
- fix(web): create project chats from sidebar action — 7a2d50d9

## [v0.1.973](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.973) — 2026-11-18

- chore(contract): reconcile coverage with current source evidence — 252120b8
- test(contract): verify native ownership and rollback semantics — 646524ee
- fix(web): preserve composer caret during paste and emoji insertion — 1f260962
- fix(contract): reconcile model refresh and Chromium evidence — 2483932a
- feat: integrate gateway, orchestration, and app updates — 5c586bea
- feat(gateway-rust): count client-only API routes in the inventory — 744783cd
- feat(gateway-rust): serve composed routers through the binary with black-box tests — 1906bbed
- feat(gateway): wire plan recovery and halt into the server — aa9b4739
- feat(gateway): sub-agent executor for plan tasks — b3d637d3
- fix(gateway): run only human-approved plan tasks — dc7d5a21
- feat(gateway): plan orchestration core for dependency-ordered runs — e5c1b3ac
- fix(gateway): expose connected MCP tools to providers — edfe0248
- feat(gateway-rust): consent, tool policy and project ownership across routes — 755b3afc
- feat(gateway): browser task, chat control, and project chat tools — 5f6aa990
- test(e2e): cover notification deck, diff feedback, and messenger teams — 8d80738c
- feat(web): notification center, diff feedback, and messenger UI updates — ef43b955
- feat(mobile): chat notification dismiss receiver and image previews — 29f089e5
- chore(scripts): teams bridge tenant adapter and local deploy updates — c4361756
- chore(deps): refresh lockfile and web/mobile dependency pins — a7ab67c9
- docs: browser recording, messenger, and System One model guides — ac550be7
- fix(gateway): make Refresh models resolve the latest Claude adapter — 4adca396
- test(gateway-rust): cover mobile and terminal binary routes — 18a1ba14
- feat(gateway-rust): connect reminder project and thread data — 767108df
- fix(gateway-rust): serialize device changes with chat turns — 653369c6
- fix(gateway-rust): restore baseline build and tests — c603a4c9
- fix(gateway-rust): connect session runtime events — 6bee76f8
- test(gateway-rust): allow time for provider checks — 483d59b4
- test(gateway-rust): cover session approval ownership — ed249ee3
- test(gateway-rust): cover code graph project ownership — cb5cfecd
- fix(gateway-rust): stage option-like filenames literally — 8acc91d2
- test(gateway-rust): cover project selection ownership — 9ea1bc2f
- test(gateway-rust): cover thread halt race — 6dd47d5b
- fix(gateway-rust): block thread creation when halted — 29fee1de
- test(gateway-rust): cover control and plugin boundaries — eeaefa72
- fix(gateway-rust): enforce team thread ownership — f1f08bf4
- test(gateway-rust): exercise node credentials and update boundary — c3f27096
- fix(gateway-rust): protect architecture diagram storage — f3d88555
- test(gateway-rust): cover profile default ownership — 170bfa5a
- test(gateway-rust): audit environment snapshot mount — 74bbc05a
- test(gateway-rust): wait for session subscription acknowledgement — 526cf116
- test(gateway-rust): update voice status auth expectation — 1c8840a4
- style(gateway-rust): format binary route tests — a9b41bc8
- fix(gateway-rust): protect voice assistant status — 8e651780
- fix(gateway-rust): authenticate voice routes — 1795e59a
- fix(gateway-rust): match project list limit parsing — cd3ce6f8
- feat(gateway-rust): mount skill store in the binary, fail closed without host consent — c67993e3
- test(gateway-rust): binary evidence for network and security routes — 587b9b35
- test(gateway-rust): binary evidence for voice routes — 1dbaad6e
- test(gateway-rust): binary evidence for terminal routes — 03546567
- test(gateway-rust): binary evidence for provider routes — 951f625a
- test(gateway-rust): binary evidence for plan routes — 6ba6997b
- test(gateway-rust): binary evidence for secret routes — 11205921
- test(gateway-rust): binary evidence for calendar routes — 8aab64df
- test(gateway-rust): binary evidence for scheduled job routes — 140657b6
- test(gateway-rust): binary evidence for threads and persona agents — dc61fede
- test(gateway-rust): binary evidence for mobile devices and consent — 842f3068
- test(gateway-rust): binary evidence for filesystem, user-questions, skills, todo routes — a954a2b9
- test(gateway-rust): binary evidence for session sub-routes; scope session tool routes to caller — 50c85eeb
- test(gateway-rust): binary evidence for project filesystem routes — a7eb21d0
- test(gateway-rust): binary evidence for session move, project search, trust reset — 233ce17a
- test(gateway-rust): binary evidence for repository CRUD and strategy — a3b67c07
- fix(gateway-rust): enforce project ownership on project sessions; binary evidence for state, consent, trust — c7501c49
- test(gateway-rust): binary evidence for session and project CRUD ownership — e0f1a652
- test(gateway-rust): record binary evidence for auth, terminals, tools, reminders, mobile discovery — 1eb81370
- fix(gateway-rust): kill ACP agent descendants on shutdown — a2bf61ba
- fix(gateway-rust): approve-all consents under ownership lease — 44dcf63d
- fix(gateway-rust): decide HTTP/WS consents under ownership lease — 7866b1f8
- fix(gateway-rust): decide mobile consents atomically under ownership lease — 92a0a236
- test(gateway-rust): measure binary-tested API candidates — 77dadc37
- feat(gateway-rust): deliver pending consent snapshots — b7bb4f47
- fix(gateway-rust): surface consent bridge startup failures — ea7e4e0c
- test(gateway-rust): composed websocket auth and subscribe — 587ef4b7
- test(gateway-rust): consent routes mounted and fail closed with settings chat — c6683f35
- test(gateway-rust): composed router reachability through production router — b9ba72c8
- feat(gateway-rust): ws, consent, terminals and application updates — 67a5341d
- docs(gateway-rust): inventory background services — 7994d2f7
- docs(gateway-rust): inventory client path candidates and route status — 8214b323
- docs(gateway-rust): inventory WebSocket client messages — 0160308f
- feat(gateway-rust): honor clientMessageId on chat admission — f15588cb
- chore: commit remaining web, gateway and gateway-rust changes — 8234818a
- fix(gateway-rust): identify local filesystem node — 99d9516e
- test(gateway-rust): cover composed filesystem browsing — 1321185c
- fix(gateway-rust): report active streaming sessions — 8ab98869
- test(gateway-rust): cover architecture router validation — acc88bd1
- docs(gateway-rust): refresh route inventory — ec0bff25
- test(gateway-rust): cover git request disconnect cancellation — ff3f4af2
- test(gateway-rust): cover model cancellation and git errors — 64d2ea5c
- fix(gateway-rust): disable external diff for commit generation — 721cd240
- test(gateway-rust): cover initial git generation boundaries — e7b2cbb7
- feat(gateway-rust): generate git messages with configured model — 448e6c0d
- test(gateway-rust): stabilize and extend regressions — e446f50a
- fix(gateway-rust): avoid overstating inventory test coverage — 2b66990e
- feat(gateway-rust): scope session events and wire user questions — 83e85fdf
- fix(gateway-rust): clean up cancelled user questions — 0d779ba8
- fix(gateway-rust): retain synchronous question answers — ecb13bd5
- fix(gateway-rust): notify detached question waiters safely — 9e71d181
- fix(gateway-rust): align route validation and events — 5b8c4713
- feat(messenger): improve reply actions and message status — f186e97d
- feat(gateway-rust): native session loop pause/resume; fix inventory mount detection (307/428 native-tested) — fbc52964
- feat: update messenger integration and workspace behavior — 740a81e9
- fix(web): correct message loading and image reactions — 9fb656c0
- docs(gateway-rust): clarify inventory match labels — 361f7f19
- fix(messenger): show sender profile photos — 10de86e6
- chore: remove tracked generated artifacts — 5d41628b
- chore: stop tracking generated artifacts — 4c34b059
- style(gateway-rust): format messenger service — ef9b505a
- feat: improve todo and workspace workflows — b5c0da7b
- fix(web): preserve agent identity completion toast fallback — 38018823
- fix(gateway): make uuidv7 ids monotonic so same-millisecond delivery settlement is truthful — a15edcc2
- Add rootless e2e env bootstrap and drop the stale Vite config — 60701e0e
- feat(notifications): render originating agent identity in-app, add in-repo platform support matrix — 1324ed45
- feat(notifications): carry originating agent identity through chat-completion notifications — 8f46f517

## [v0.1.972](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.972) — 2026-11-12

- fix(web): toast close button no longer overlaps action buttons; restyle toast actions — 95c2733c
- chore: commit pending web, email, messenger and gateway work — ecde1c13
- feat(gateway): replace elevated.run with terminal.run elevated option (sudo via PTY secret prompt, UAC on Windows, per-call consent) — f43daeec
- feat(gateway-rust): native preview reopen route; regenerate API inventory (227/429 native-tested) — 1da9de00
- test(gateway-rust): black-box test for preview reopen route mounted through composed binary — 7aae11d3
- feat(gateway-rust): native browser screenshot route, auth-gated and project-scoped, with black-box test — 56a5512c
- feat(gateway-rust): native voice wake-candidate route with auth, size/rate limits and System One review; black-box test — 3a6e0d8e
- feat(gateway-rust): native preview file and owner-scoped dev/preview proxy routes with black-box tests — 3961c3f5
- docs(gateway-rust): document network git/forge consent model; inventory counts web UI fallback and literal forge test paths — 456e5c8b
- feat(gateway-rust): consent-gated GitHub forge status/auth/pr-checks routes with read-only gh allowlist and black-box test — 307b0128
- feat(gateway-rust): per-destination consent for network git fetch/pull/push with black-box test — 4c7302ef
- feat(gateway-rust): project repository assignment with ownership-change rollback and black-box tests — e6b5218b
- feat: improve mobile layouts and gateway functionality — bbc70ff4
- feat(gateway-rust): plan execute, retry-tool and project download routes with black-box tests — 373edfaf
- feat(gateway-rust): session restart-from route with black-box test — 321b7aab
- feat(gateway-rust): session approve, steer and trajectory routes with black-box test — dd2fb2b2
- feat(gateway-rust): session message context-flow and sub-agent history routes with black-box test — 1d0113f0
- test(gateway-rust): black-box repo, todo, proposal, plan and user-question routes — 1b5ed0b7
- test(gateway-rust): black-box reminder, trust level and assistant profile item routes — 7c537626
- test(gateway-rust): black-box consent, session and terminal routes through the composed binary — a6f3904f
- feat(gateway-rust): wire tool catalog into settings so /api/auth/settings/tools works in the composed binary — dc460a04
- test(gateway-rust): black-box read routes for auth, consent, calendar, email, filesystem — 85f89097
- feat(gateway-rust): native git run-stacked-action (commit, commit_push) under command authority — 1169d49c
- test(gateway-rust): template node credential test paths so inventory counts them — ca746179
- feat(gateway-rust): native node credential issue/revoke routes mounted on the composition root — 23ade2f4
- test(gateway-rust): project hierarchy/sessions/state black-box test, restore 400 parity, inventory sees mid() dispatch — 09975839
- feat(gateway-rust): native thread approve validation and provider-support conflict — 32585b39
- feat(gateway-rust): native thread steer (stop and restart on the thread session) — 567e1cbb
- feat(gateway-rust): native thread start, send and resume on the thread session — 4ab14bba
- docs(gateway-rust): generated API inventory with per-route Rust status — 2cc0e64c
- feat(gateway-rust): expose consent-gated project tools over /mcp — 838c8b65
- feat(gateway-rust): mount file.list and file.patch in chat tools with consent — 10945e1f
- chore(contract): refresh behavior inventory for changed preview and gateway-tools sources — 5c050973
- feat(messenger): filter chips row, blob cache, service logo updates — 015fcef6
- feat(browser): keep last page URL and reopen stopped chat browser on demand — 558a1942

Fix overlapping close/Open buttons in toast notifications.

## [v0.1.971](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.971) — 2026-11-12

- chore: commit pending web, email, messenger and gateway work — ecde1c13
- feat(gateway): replace elevated.run with terminal.run elevated option (sudo via PTY secret prompt, UAC on Windows, per-call consent) — f43daeec
- feat(gateway-rust): native preview reopen route; regenerate API inventory (227/429 native-tested) — 1da9de00
- test(gateway-rust): black-box test for preview reopen route mounted through composed binary — 7aae11d3
- feat(gateway-rust): native browser screenshot route, auth-gated and project-scoped, with black-box test — 56a5512c
- feat(gateway-rust): native voice wake-candidate route with auth, size/rate limits and System One review; black-box test — 3a6e0d8e
- feat(gateway-rust): native preview file and owner-scoped dev/preview proxy routes with black-box tests — 3961c3f5
- docs(gateway-rust): document network git/forge consent model; inventory counts web UI fallback and literal forge test paths — 456e5c8b
- feat(gateway-rust): consent-gated GitHub forge status/auth/pr-checks routes with read-only gh allowlist and black-box test — 307b0128
- feat(gateway-rust): per-destination consent for network git fetch/pull/push with black-box test — 4c7302ef
- feat(gateway-rust): project repository assignment with ownership-change rollback and black-box tests — e6b5218b
- feat: improve mobile layouts and gateway functionality — bbc70ff4
- feat(gateway-rust): plan execute, retry-tool and project download routes with black-box tests — 373edfaf
- feat(gateway-rust): session restart-from route with black-box test — 321b7aab
- feat(gateway-rust): session approve, steer and trajectory routes with black-box test — dd2fb2b2
- feat(gateway-rust): session message context-flow and sub-agent history routes with black-box test — 1d0113f0
- test(gateway-rust): black-box repo, todo, proposal, plan and user-question routes — 1b5ed0b7
- test(gateway-rust): black-box reminder, trust level and assistant profile item routes — 7c537626
- test(gateway-rust): black-box consent, session and terminal routes through the composed binary — a6f3904f
- feat(gateway-rust): wire tool catalog into settings so /api/auth/settings/tools works in the composed binary — dc460a04
- test(gateway-rust): black-box read routes for auth, consent, calendar, email, filesystem — 85f89097
- feat(gateway-rust): native git run-stacked-action (commit, commit_push) under command authority — 1169d49c
- test(gateway-rust): template node credential test paths so inventory counts them — ca746179
- feat(gateway-rust): native node credential issue/revoke routes mounted on the composition root — 23ade2f4
- test(gateway-rust): project hierarchy/sessions/state black-box test, restore 400 parity, inventory sees mid() dispatch — 09975839
- feat(gateway-rust): native thread approve validation and provider-support conflict — 32585b39
- feat(gateway-rust): native thread steer (stop and restart on the thread session) — 567e1cbb
- feat(gateway-rust): native thread start, send and resume on the thread session — 4ab14bba
- docs(gateway-rust): generated API inventory with per-route Rust status — 2cc0e64c
- feat(gateway-rust): expose consent-gated project tools over /mcp — 838c8b65
- feat(gateway-rust): mount file.list and file.patch in chat tools with consent — 10945e1f
- chore(contract): refresh behavior inventory for changed preview and gateway-tools sources — 5c050973
- feat(messenger): filter chips row, blob cache, service logo updates — 015fcef6
- feat(browser): keep last page URL and reopen stopped chat browser on demand — 558a1942

terminal.run now supports elevated:true (replaces elevated.run).

## [v0.1.970](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.970) — 2026-11-11

- feat: improve mobile layouts and gateway functionality — bbc70ff4
- feat(gateway-rust): plan execute, retry-tool and project download routes with black-box tests — 373edfaf
- feat(gateway-rust): session restart-from route with black-box test — 321b7aab
- feat(gateway-rust): session approve, steer and trajectory routes with black-box test — dd2fb2b2
- feat(gateway-rust): session message context-flow and sub-agent history routes with black-box test — 1d0113f0
- test(gateway-rust): black-box repo, todo, proposal, plan and user-question routes — 1b5ed0b7
- test(gateway-rust): black-box reminder, trust level and assistant profile item routes — 7c537626
- test(gateway-rust): black-box consent, session and terminal routes through the composed binary — a6f3904f
- feat(gateway-rust): wire tool catalog into settings so /api/auth/settings/tools works in the composed binary — dc460a04
- test(gateway-rust): black-box read routes for auth, consent, calendar, email, filesystem — 85f89097
- feat(gateway-rust): native git run-stacked-action (commit, commit_push) under command authority — 1169d49c
- test(gateway-rust): template node credential test paths so inventory counts them — ca746179
- feat(gateway-rust): native node credential issue/revoke routes mounted on the composition root — 23ade2f4
- test(gateway-rust): project hierarchy/sessions/state black-box test, restore 400 parity, inventory sees mid() dispatch — 09975839
- feat(gateway-rust): native thread approve validation and provider-support conflict — 32585b39
- feat(gateway-rust): native thread steer (stop and restart on the thread session) — 567e1cbb
- feat(gateway-rust): native thread start, send and resume on the thread session — 4ab14bba
- docs(gateway-rust): generated API inventory with per-route Rust status — 2cc0e64c
- feat(gateway-rust): expose consent-gated project tools over /mcp — 838c8b65
- feat(gateway-rust): mount file.list and file.patch in chat tools with consent — 10945e1f
- chore(contract): refresh behavior inventory for changed preview and gateway-tools sources — 5c050973
- feat(messenger): filter chips row, blob cache, service logo updates — 015fcef6
- feat(browser): keep last page URL and reopen stopped chat browser on demand — 558a1942

## [v0.1.969](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.969) — 2026-11-10

- feat(browser): keep last page URL and reopen stopped chat browser on demand — 558a1942

Chat browser keeps its last page after stopping and can be reopened there.

## [v0.1.968](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.968) — 2026-11-10

- test(web): match four-column project row grid in session selector — dea6a852
- feat(gateway-rust): chat route coverage and contract evidence — 811f49b0
- feat(messenger): service bar, bridge re-auth, chat-loop and UI updates — 3e37ab07
- feat(gateway-rust): thread stop and interrupt with ownership and session-state handling — 8816224f
- fix(gateway): disable Claude Code native shell so commands use jait.terminal — 15e4daca

## [v0.1.967](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.967) — 2026-11-09

- fix(web): stop long-press chat menu selecting text; render Claude terminal cards like Codex — c68bb2a7
- feat(gateway-rust): serve provider usage summary, surface-scoped project search and MCP api keys — a6791a14
- feat(gateway-rust): serve provider accounts and usage from the database — b2231000
- feat(gateway-rust): persist provider API keys in user settings — 2dd26c14
- feat(gateway-rust): serve /api/providers from the real provider registry — 9b6bde03
- feat(gateway-rust): register ACP providers in the composed app's registry — 21106884
- fix(messenger): honour Synapse rate limits when joining Teams invites — 2eae121c
- fix(messenger): join Teams bridge invites so rooms get labelled — 46e7a35e
- test(gateway-rust): align schema retry test with verified-retry contract — 2ad4130b
- style(gateway-rust): rustfmt voice and skills mounts — 7a44378c
- feat(gateway-rust): deliver consent prompts and decisions to session-bound WebSocket clients — 74d39d07
- feat(gateway-rust): operator-enabled ACP agent as a consent-routed chat provider — ee24a377
- feat(gateway-rust): consent-gated terminal.run in the settings chat — b4cdb819
- feat(gateway-rust): consent-gated file.write in the settings chat with mounted consent routes — bae8dad4
- feat(gateway-rust): mount scoped read-only file.read tool in the settings chat — 50623efc
- feat(gateway-rust): run chat on the user's saved OpenAI-compatible settings — 79af37be
- feat(gateway-rust): mount skills router on a discovered registry — e6c6b70f
- feat(gateway-rust): wire DB-backed voice settings and env-granted STT transport — c281dcdb
- feat(gateway-rust): mount voice router in the composed application — b5b8b2f4
- feat(gateway-rust): mount environment and calendar routers on real services — 8eaf3a6a
- feat(gateway-rust): mount code-graph and update routers on real services — 2e543e83
- feat(gateway-rust): serve the built web UI and gate non-loopback bind behind a config flag — 1c9e2b81
- feat(gateway-rust): mount assistant profiles, architecture and user questions routers — e9f523b8
- feat(gateway-rust): mount git, plans, proposals and repositories routers — bf39aa36
- feat(gateway-rust): mount filesystem and secrets routers in the composed application — 7b1b9479
- feat(gateway-rust): mount threads and reminders routers in the composed application — 66f88687
- feat(gateway-rust): inventory distinguishes unmounted routers — 443909b4
- feat(gateway-rust): add generated API inventory tooling — c6ad1621
- chore: checkpoint current migration work — 1c3c4cff
- fix(gateway-rust): repair migration verification blockers — 49e987a8
- fix: mark changed Rust parity claims pending — a945587e
- feat: advance gateway migration and workbench updates — 460f95d4

## [v0.1.966](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.966) — 2026-11-03

- fix(gateway): stop the desktop shell from reporting slow shutdowns as failures — 43d04a25

Fixes a shutdown exit-code race that failed Windows gateway packaging on slow runners. The desktop shell now exits 0 when a stop overruns, a genuine hang still exits non-zero, and deadlines are strictly ordered: watchdog 15s (JAIT_SHUTDOWN_TIMEOUT_MS) < host backstop 20s < workflow 30s. HTTP close is now bounded so lingering keep-alive sockets cannot stall shutdown.

## [v0.1.965](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.965) — 2026-11-03

- test: cover browser history behavior — d2424b2a
- chore(contracts): recapture browser interface inventory — d7404087
- feat: add PDF search and compact browser controls — 5a2dedd7
- fix: address project chat and PDF review feedback — b01e5698
- fix(web): keep the folder chevron icon-sized on touch devices — 36f8aaad
- fix(web): tint the folder icon instead of a dot so sidebar titles align — 9635b509
- chore(contracts): recapture interface manifest for shifted project route offsets — 55ff4351
- fix: deliver chat queue entries from Android after a silent socket drop — e3f3038c
- test(web): cover chat rename menu, project new-chat click and preview kinds — 8f79134d
- feat(web): rename chats from the sidebar; a project click opens a new-chat view — ab57ab13
- feat(web): open file paths from chat in the viewer, with PDF and markdown preview — a4ecb2ee
- feat(web): bullet and numbered lists in the chat composer — e1984dbc
- fix(web): stop duplicated and vanishing chat messages, recover silent streams — 60c50c25

## [v0.1.964](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.964) — 2026-11-03

- test(gateway): account for daemon probes in quota refresh fixtures — ac39324d
- fix(rust): align process, persistence and service contracts — af9fc8f7
- fix(gateway): improve chat responsiveness, provider usage and cleanup — f671ae67
- test(rust): promote 91 original components to verified on green native contract evidence — b5af9f7f
- test(rust): add native evidence suites for tools/routes/services/root/data/platform components — 94e114f7
- test(rust): expose and verify tools::agent_loop through the contract crate — 979953f7
- fix(rust): match reference MAC precedence in network_scan::merge_entries — 819d1a2c
- test(rust): record seven untracked additions in native coverage ledger — 316e3156
- fix(web): improve goal and browser overlays — 6fdd4b47
- feat: add browser workflows and streamline release checks — d78f4a36
- fix(contracts): reconcile reviewed source fingerprints — 9af1a730
- fix(contracts): isolate reviewed source mutation probes — 87cbfdd6
- fix(contracts): apply source review overrides in node peer — 957e6b41
- fix(contracts): provide steering fixture UUID import — 492ddcd5
- fix(graph): stop cancelled builds before setup — 2d2d4109
- test(gateway): cover provider and location boundaries — 2ad0809d
- fix(ci): account for new migration inventory and test gaps — 147db3de
- fix(tests): release mutex guards before async calls — 8ca2bb07
- feat(gateway-rust): advance native migration and contract coverage — 90c66ec3
- test(rust): reconcile native coverage ledger with 370-path inventory — f7bf554a
- test(rust): add prompt parity contracts and refresh native coverage inventory — 91278701
- feat(web): single-line browser header with three-way size switch — 501de9eb
- fix(rust): reconcile prompt and computer control drift — b5efae91
- fix: format Rust contract tests — 6d8b2d12
- fix: align pipeline tests with browser and chat behavior — bd3026d1
- feat: advance gateway migration and improve browser controls — f74cae5b
- fix(codex-acp): restore compaction turn-completion wait in adapter patch — c5463c8c
- Fix Codex ACP startup: give the adapter a resolvable Codex runtime — 0ec156ed
- fix(gateway): retain codex exception diagnostics — 5eaa5c57
- deploy: cut pipeline from 9m21s to 4m23s without weakening gates — 2fa05ce6
- chat: steady goal-card expansion; rust: no live stream after failed terminal write — f2ba37a3
- feat: improve screen sharing and native gateway — d6c5dfd8
- chore: capture local workspace changes — bedc3ed9
- fix(gateway): preserve chat-scoped Codex MCP bindings — faa29639
- fix(gateway-rust): mirror Bun's URL parse errors for the Jait MCP server ref — 9d473705
- fix(contracts): separate provider fixture checks from migration cases — 66642765
- fix(web): coalesce repeated question waits into one card — 6a7769fc
- fix(contracts): refresh parser dependency interface snapshot — 37670f40
- fix(contracts): reconcile reviewed native source fingerprints — 81b5bf54
- fix(gateway): avoid Bun shared HTML parser import race — 4a46bbf2
- test(contracts): allow provider fixture shutdown during reads — 3f602850
- fix(ci): align Rust contracts with reviewed Bun runtime — 26f34fa1
- test(contracts): preserve reviewed remote-terminal mappings — 41661264
- fix(rust): match pinned Bun assessment error responses — f53b7d21
- test(browser): refresh reviewed MCP contract inventory — 386c1379
- fix(ci): restore Rust lint and component coverage gates — 987b38cc
- fix(browser): bind handoffs to the originating chat — 53403b40
- feat: improve browser handoffs, chat workflows and native gateway contracts — 0fec4d81
- revert: drop parallel-workstream test files committed without contract recapture — 88dd31cf
- test(gateway): cover background execution, ACP context updates and graph truncation — 2657b6ec

## [v0.1.963](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.963) — 2026-11-02

- fix(web): improve goal and browser overlays — 6fdd4b47
- feat: add browser workflows and streamline release checks — d78f4a36
- fix(contracts): reconcile reviewed source fingerprints — 9af1a730
- fix(contracts): isolate reviewed source mutation probes — 87cbfdd6
- fix(contracts): apply source review overrides in node peer — 957e6b41
- fix(contracts): provide steering fixture UUID import — 492ddcd5
- fix(graph): stop cancelled builds before setup — 2d2d4109
- test(gateway): cover provider and location boundaries — 2ad0809d
- fix(ci): account for new migration inventory and test gaps — 147db3de
- fix(tests): release mutex guards before async calls — 8ca2bb07
- feat(gateway-rust): advance native migration and contract coverage — 90c66ec3
- test(rust): reconcile native coverage ledger with 370-path inventory — f7bf554a
- test(rust): add prompt parity contracts and refresh native coverage inventory — 91278701
- feat(web): single-line browser header with three-way size switch — 501de9eb
- fix(rust): reconcile prompt and computer control drift — b5efae91
- fix: format Rust contract tests — 6d8b2d12
- fix: align pipeline tests with browser and chat behavior — bd3026d1
- feat: advance gateway migration and improve browser controls — f74cae5b
- fix(codex-acp): restore compaction turn-completion wait in adapter patch — c5463c8c
- Fix Codex ACP startup: give the adapter a resolvable Codex runtime — 0ec156ed
- fix(gateway): retain codex exception diagnostics — 5eaa5c57
- deploy: cut pipeline from 9m21s to 4m23s without weakening gates — 2fa05ce6
- chat: steady goal-card expansion; rust: no live stream after failed terminal write — f2ba37a3
- feat: improve screen sharing and native gateway — d6c5dfd8
- chore: capture local workspace changes — bedc3ed9
- fix(gateway): preserve chat-scoped Codex MCP bindings — faa29639
- fix(gateway-rust): mirror Bun's URL parse errors for the Jait MCP server ref — 9d473705
- fix(contracts): separate provider fixture checks from migration cases — 66642765
- fix(web): coalesce repeated question waits into one card — 6a7769fc
- fix(contracts): refresh parser dependency interface snapshot — 37670f40
- fix(contracts): reconcile reviewed native source fingerprints — 81b5bf54
- fix(gateway): avoid Bun shared HTML parser import race — 4a46bbf2
- test(contracts): allow provider fixture shutdown during reads — 3f602850
- fix(ci): align Rust contracts with reviewed Bun runtime — 26f34fa1
- test(contracts): preserve reviewed remote-terminal mappings — 41661264
- fix(rust): match pinned Bun assessment error responses — f53b7d21
- test(browser): refresh reviewed MCP contract inventory — 386c1379
- fix(ci): restore Rust lint and component coverage gates — 987b38cc
- fix(browser): bind handoffs to the originating chat — 53403b40
- feat: improve browser handoffs, chat workflows and native gateway contracts — 0fec4d81
- revert: drop parallel-workstream test files committed without contract recapture — 88dd31cf
- test(gateway): cover background execution, ACP context updates and graph truncation — 2657b6ec

## [v0.1.962](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.962) — 2026-11-02

- feat: add browser workflows and streamline release checks — d78f4a36
- fix(contracts): reconcile reviewed source fingerprints — 9af1a730
- fix(contracts): isolate reviewed source mutation probes — 87cbfdd6
- fix(contracts): apply source review overrides in node peer — 957e6b41
- fix(contracts): provide steering fixture UUID import — 492ddcd5
- fix(graph): stop cancelled builds before setup — 2d2d4109
- test(gateway): cover provider and location boundaries — 2ad0809d
- fix(ci): account for new migration inventory and test gaps — 147db3de
- fix(tests): release mutex guards before async calls — 8ca2bb07
- feat(gateway-rust): advance native migration and contract coverage — 90c66ec3
- test(rust): reconcile native coverage ledger with 370-path inventory — f7bf554a
- test(rust): add prompt parity contracts and refresh native coverage inventory — 91278701
- feat(web): single-line browser header with three-way size switch — 501de9eb
- fix(rust): reconcile prompt and computer control drift — b5efae91
- fix: format Rust contract tests — 6d8b2d12
- fix: align pipeline tests with browser and chat behavior — bd3026d1
- feat: advance gateway migration and improve browser controls — f74cae5b
- fix(codex-acp): restore compaction turn-completion wait in adapter patch — c5463c8c
- Fix Codex ACP startup: give the adapter a resolvable Codex runtime — 0ec156ed
- fix(gateway): retain codex exception diagnostics — 5eaa5c57
- deploy: cut pipeline from 9m21s to 4m23s without weakening gates — 2fa05ce6
- chat: steady goal-card expansion; rust: no live stream after failed terminal write — f2ba37a3
- feat: improve screen sharing and native gateway — d6c5dfd8
- chore: capture local workspace changes — bedc3ed9
- fix(gateway): preserve chat-scoped Codex MCP bindings — faa29639
- fix(gateway-rust): mirror Bun's URL parse errors for the Jait MCP server ref — 9d473705
- fix(contracts): separate provider fixture checks from migration cases — 66642765
- fix(web): coalesce repeated question waits into one card — 6a7769fc
- fix(contracts): refresh parser dependency interface snapshot — 37670f40
- fix(contracts): reconcile reviewed native source fingerprints — 81b5bf54
- fix(gateway): avoid Bun shared HTML parser import race — 4a46bbf2
- test(contracts): allow provider fixture shutdown during reads — 3f602850
- fix(ci): align Rust contracts with reviewed Bun runtime — 26f34fa1
- test(contracts): preserve reviewed remote-terminal mappings — 41661264
- fix(rust): match pinned Bun assessment error responses — f53b7d21
- test(browser): refresh reviewed MCP contract inventory — 386c1379
- fix(ci): restore Rust lint and component coverage gates — 987b38cc
- fix(browser): bind handoffs to the originating chat — 53403b40
- feat: improve browser handoffs, chat workflows and native gateway contracts — 0fec4d81
- revert: drop parallel-workstream test files committed without contract recapture — 88dd31cf
- test(gateway): cover background execution, ACP context updates and graph truncation — 2657b6ec

## [v0.1.961](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.961) — 2026-10-23

- test(gateway,shared): cover directory copy guards, terminal exit listeners and chat loop parsing — d8d7141e
- test(chat): measure the inner composer column in the alignment fixture — 367bfb3f
- fix(ci): resolve node from PATH and mount browser panel in e2e fixture — fac193a0
- fix(ci): green the contract fmt/clippy lane and tooling target list — 78b57108

Home chat: transcript and composer share one centered Copilot-style column.

## [v0.1.960](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.960) — 2026-10-23

- chore(e2e): drop leftover column-alignment debug log — 6d3ddafe
- feat: context/cost controls, native Rust ports, and messenger/chat UI — eed1be75
- feat: rust gateway contract port, local deploy tooling, messenger and browser UI work — 1d584fb1
- fix(chat): keep background-terminal steering notices out of the transcript — 78183b9c
- fix(web): keep desktop transcript visible beside the minimap — 483062b0

Context/cost controls, native Rust ports (chat loops, code graph, workbench, security tools, context budget), and messenger/chat UI; native gate 219/374.

## [v0.1.959](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.959) — 2026-10-22

- feat: rust gateway contract port, local deploy tooling, messenger and browser UI work — 1d584fb1
- fix(chat): keep background-terminal steering notices out of the transcript — 78183b9c
- fix(web): keep desktop transcript visible beside the minimap — 483062b0

Keeps background-terminal steering nudges out of chat transcripts (trajectory keeps internal/deferred badges).

## [v0.1.958](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.958) — 2026-10-21

- fix(web): keep desktop transcript visible beside the minimap — 483062b0

## [v0.1.957](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.957) — 2026-10-21

- fix(update): publish shared session waits and validate installed gateway imports — 21d460b1

Publishes shared 0.1.107 with the session-wait exports required by the gateway,
repairing the startup failure introduced in 0.1.954 and still present in 0.1.956.
Updates now load the installed gateway's imports before stopping the running
service, and release CI validates an installed npm tarball against registry
dependencies before publishing the gateway. Rust regressions cover missing
shared exports without downtime, successful activation with compatible exports,
and restoration of the previous installation after a startup failure.

## [v0.1.956](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.956) — 2026-10-21

- fix(release): detect full push bumps and reject missing packages — c93464e7
- fix(contract): record reused declaration execution under its own id — 0c333d82
- fix(contract): refresh the behavior inventory so the coverage audit is consistent — 32d6ab57
- test(gateway-rust): wait for the worker mailbox to drain a cancelled job — cb1325fb
- ci(contract): give the Rust gateway contract lane room to finish — 94da7f98
- fix(contract): hash interface claim digests in serde declaration order — f0bd51b1
- fix(contract): re-pin stale source review digests for user questions — 87e4d96b
- fix(contract): resolve the fixture node binary from PATH instead of /usr/bin/node — 1e4afdef
- feat(scheduler,core-agent): embed tzdata 2024a and add core agent surface — 6a58e1be
- fix(gateway): retry exec on ETXTBSY so concurrent spawns stop failing under load — ea602d43
- test(contract): port native assessment, cron, session-sql and validate suites — f7a0c467

Release detection now checks the entire pushed commit range. A version that
never becomes available on npm fails the workflow, and gateway publication
and install checks run for every release. GitHub releases require successful
Windows and Android builds. This release also includes the gateway spawn
retry and the latest Rust migration and contract fixes listed above.

## [v0.1.955](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.955) — 2026-10-21

- fix(web): drop the provider badge beside the Models heading — bbf28c60

The model selector no longer repeats the active provider beside the “Models”
heading. The provider column and the trigger already name the provider, so the
badge only squeezed the heading; the models column now stands on its own. The
favorites-aware initial scroll keeps the selected row visible on open.

## [v0.1.954](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.954) — 2026-10-20

- feat(gateway-rust,gateway,web,shared): port consent, tool profiles and session waits natively — 5abe77b7
- fix(ci): restore component coverage and stop the active-stream fixture race — 5b52b410
- fix(ci): rustfmt model_fetchers and stop the vitest compile-cache teardown race — 71768981
- fix(ci): format steering tests and retry vitest state teardown — 80b417ad
- fix(ci): repair rust contracts, clippy, chat_flow tool alias, Windows smoke — 46f50ac8
- fix(messenger): render outgoing messages immediately — d01a66e0

The Rust port picks up the consent manager, the tool permission ladder, tool
profiles with their extracted asset table, session waits, sub-agent history,
the messenger bridge, code-graph retrieval and the maintenance tool, each with
its own contract suite, plus an ECMAScript-compatible JSON module the rest of
the port reuses. The TypeScript gateway feeds the same payloads through the
messenger service, preview surface, browser/terminal/screenshot tools and the
websocket layer, and the web client adds conversation-browser and session-wait
helpers, a messenger peer view and reworked chat and settings surfaces.

The pipeline is green again. The active-stream contract fixture installed its
release gate after a fixed sleep, so a fast client could release the stream
before the callback existed and the test hung; the gate is now installed before
the first token is sent. Component coverage, which had drifted below the frozen
baseline since 4f4be0bb, is restored with real tests for tool profiles, terminal
tool metadata, ACP catalogue mapping, pi MCP provisioning, the Gmail client,
offline jait-models fallback, the skills bin cache, terminal output slicing and
chat context-flow serialization rather than by re-baselining. Vitest state
teardown and rustfmt/clippy drift on `model_fetchers.rs` are fixed as well.

## [v0.1.953](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.953) — 2026-10-20

- feat(gateway,web,gateway-rust): queue mid-loop steers until the tool round ends — 8691640c

Steering now tells the truth about timing. A steer sent while a tool round is
running is parked in a per-session queue and injected at the top of the next
iteration — after the running round's tools finish, before the next model call
— instead of landing in the transcript as if the model had already read it.
`POST /api/sessions/:sessionId/steer` responds with `deferred` and the client's
`queuedMessageId`, and the `steering` event echoes both so the UI can promote
the parked row into a real transcript segment at the moment of injection. Until
then the message queue shows it as `Queued #N` ("Sends after this step") with
reorder, edit and steer actions suppressed, and pending steers are excluded
from the auto-drain so they cannot be replayed as their own turn. A rejected
steer falls back to an ordinary queued message. On the native side, a new
`services::steering` queue provides the same primitive in Rust with idempotent
steer-per-id, session-scoped drains and a discard path, covered by tests for
round-boundary deferral, send ordering, idempotency, session scoping, discard
and observer re-entrancy.

## [v0.1.952](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.952) — 2026-10-20

- fix(gateway): harden thread titles, user questions and network seams — f12c7461
- feat(web): edit and resend chat messages — 53932001
- feat(gateway-rust): complete the provider, service and route port — 30a29dda
- fix(gateway): list Ollama Cloud models in refreshed model catalogues — a1649bdc

Chat gains in-place message editing and resend, so a prompt can be corrected
without starting a new thread. Refreshed model catalogues now include Ollama
Cloud entries. The gateway hardens thread-title generation, user-question
handling and several network seams, and the Rust port reaches parity for the
remaining providers, services and routes.

## [v0.1.951](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.951) — 2026-10-19

- feat(gateway): account token overhead and usage end-to-end — 90a8b2b0
- feat(gateway-rust): port providers, calendar, security and services with contract coverage — 46a9e828

Token spend is now accounted end-to-end: a shared context-overhead and
model-usage model (with Rust parity) measures prompt/cached/completion tokens
and estimated vs reported totals, flows through gateway metrics into the chat
usage receipt and context-flow dialog, and captures Codex usage events. The
release also fixes skill-discovery emission, the compacted catalog overview,
terminal echo removal and valid-JSON truncation for MCP results. On the native
side, providers, calendar, security and background services are ported to Rust
with contract drivers and a source-review harness.

## [v0.1.950](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.950) — 2026-10-19

- ci(release): retry npm smoke until the packument propagates — 36f9300a
- fix(contracts): format gateway_rust_secrets with rustfmt — d3622342
- test(gateway): cover Codex rate-limit response validators — 7976d5a3
- fix(gateway): settle terminal commands after the output stream quiets — e0e68dc2
- fix(web): fill the sidebar rail before showing the three-dot menu — caf340bc

The sidebar rail now fills every slot that actually fits before falling back
to the "⋯" overflow menu: a shared allocator distributes the rail's measured
height across both sections proportionally and hands leftover space to any
section still hiding items, and button heights are measured from the rendered
markup instead of assumed (the Button size variant had been overriding the
item's declared height, shrinking the effective fit by 4px per button).

Terminal command execution no longer drops output that ConPTY flushes after
the completion marker or shell prompt — the settle window re-arms while data
keeps arriving, so the response settles 50ms after the stream goes quiet
instead of racing it.

The release pipeline is repaired end-to-end: the `npm install -g` smoke test
retries for up to 20 minutes with `--prefer-online` (registry packument
propagation for gateway 0.1.949 outgrew the 6-minute budget while the package
itself was fine), and the Rust contracts' `gateway_rust_secrets.rs` is
rustfmt-clean again. The Codex rate-limit response validators (reset credits,
account flags, per-limit snapshots) gain direct unit coverage for the
component coverage baseline.

Validation: workspace typecheck, oxlint and the touched unit suites pass
locally (provider-quota-fetchers 23/23, terminals-execute 3/3); the full
monorepo suite and release jobs run in CI.

## [v0.1.949](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.949) — 2026-10-19

- feat(gateway-rust): port plugins, prompts, scheduler and security with migration contracts — eb67739e
- feat(web): chat composer layout, crowded provider selector and read status — 07eee50e
- fix(gateway): guard MCP reconnects and retain native watcher path case — 080ab48b
- feat(usage): show Codex reset credits and fix quota refresh merging — 7d1e22e2
- feat(messenger): emoji picker, options and status/team room views — ddc8059b

The usage views now surface Codex's periodic free rate-limit resets
(`rateLimitResetCredits` from the Codex app-server) as "N resets available"
with each credit's title and expiry, in the usage modal and the Settings →
Usage tab. Quota refreshes merge observations by timestamp so a stale cached
row can never outvote a newer live read (and vice versa), remote-node accounts
no longer push auto refresh into 30-minute backoff, and a read that yields no
quota window at all now counts as a failure for backoff.

Messenger gains an emoji picker with search, room options, and dedicated views
for WhatsApp status broadcasts and team-platform hubs (spaces) with their
channels (`MessengerRoomKind` in `@jait/shared`). The web chat UI gains a
redesigned new-chat composer layout, a crowded-layout provider/model selector,
message read status and agent control refinements.

The MCP bridge tags connection attempts with identity tokens so a late
handshake can no longer restore a removed server, and the project watcher
keeps native path case semantics.

The native gateway port grows plugins, prompts, the cron scheduler, security
(trust engine, assessment lease, path guard), and the architecture, assistant
profiles, hooks, secrets, trust and user-questions routes, all with translated
migration contracts and parity tests.

Validation: the release guard, workspace typecheck (8 packages) and oxlint all
pass with 0 errors; the usage unit suites pass 41/41 locally. The full
monorepo suite runs in CI.

## [v0.1.948](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.948) — 2026-10-18

- fix(gateway): stop the project watcher from stalling file I/O — c3e35516
- feat(gateway-rust): port the surface registry with ownership and lifecycle parity — 51309b97

The recursive project watcher now ignores the gateway's own state tree and other
high-volume generated trees by default: `**/.jait/**`, `**/target/**`, `.turbo`,
`.nx`, `.angular`, `.svelte-kit`, `.gradle`, `.terraform`, `.venv`, `coverage`,
`.pytest_cache`, `.mypy_cache` and `.ruff_cache`, on top of the existing
`node_modules`/`dist`/`build` defaults. A project whose generated artifacts
outgrew the kernel watch budget (`fs.inotify.max_user_watches`) used to leave the
scan retrying forever, occupying libuv's four async fs threads; every
file-backed response, including the web UI assets, then queued behind it and
hung indefinitely while `/health` still answered in about 1 ms. Exhausting the
watch table is now reported as such instead of surfacing `ENOSPC` as "No space
left on device", and the generated systemd unit exports `UV_THREADPOOL_SIZE=16`
so a heavy scan cannot starve unrelated file I/O.

Validation: gateway typecheck passed and the new `project-watcher` unit tests
pass 5/5. The full suite was not re-run on the release host; CI runs it.

## [v0.1.947](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.947) — 2026-10-18

- feat(gateway-rust): add the native gateway port with contract parity coverage — bf004545
- feat(usage): cache provider usage refresh and persist the usage summary in web — ad911912
- fix(gateway): salvage truncated conversation checkpoints — 24b41a7e
- fix(gateway): reject malformed password digests and race-safe session binding — 6171a13e
- test(ci): exercise pending prewarm with a controlled startup gate — 9bcd3562
- test(ci): isolate Git diff coverage from checkout state — 67f05978
- test(ci): wait for channel progress completion deterministically — 2c9e6734
- test(ci): cover environment-dependent gateway branches explicitly — e91ca49b
- fix(contracts): wait for direct child fixture readiness — bc5d05d9
- fix(ci): build workspace dependencies before gateway checks — c91e3cf3

Add the native Rust gateway under `packages/gateway-rust` (auth, users, sessions, projects, terminal, storage, recall, replay, scheduler, memory and the contract surface) with a `run.mjs` toolchain wrapper and root `dev:gateway:rust` / `build:gateway:rust` / `test:gateway:rust` scripts, plus per-lane Rust contract parity suites, reviewed parity fragments and tailstatic driver fixtures, and a CI lane that builds and checks the native target. Cache provider usage refresh behind a short-lived per-user cache so the usage modal paints from the last summary and reconciles after refresh, and persist that summary in the web store across reloads. Raise the conversation checkpoint output budget and keep partial text when a provider truncates it instead of degrading to the structured fallback. Reject malformed stored password digests and make session ownership claims atomic.

Validation: workspace typechecks passed for all eight packages, and the release version-source and artifact-path checks passed. 5,235 of 5,238 unit/integration tests passed (78 skipped); the three failures are confined to the pre-existing `parallel-sessions` E2E file, which passes 12/12 in isolation and touches no file in this release. The native Rust lane was not built on the release host (no Rust toolchain installed), so CI performs its first `cargo fmt`/clippy/build/test run.

Package versions: gateway 0.1.947, web 0.1.455, shared 0.1.105, mobile 0.1.30. No database migration or application configuration change.

## [v0.1.946](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.946) — 2026-10-17

- test(contracts): expand Rust acceptance and component coverage gates — 40afb1a3
- feat: improve messenger actions, notification sync, and agent output — a0dcfa73

Improve Messenger message actions, image display and history loading; synchronize chat completion/read notifications across web and Android; improve project todo interactions, model-facing command output, compaction and DeepSeek prompting. Expand Rust acceptance tests against the TypeScript reference, source-bound parity evidence and interface inventories, and add an Istanbul component coverage baseline and CI gate. The native Rust gateway remains planned work.

Validation: 3,517 gateway/shared/API-client tests and 1,705 client tests passed in isolated application state (78 integration tests skipped); 9 browser checks, 37 contract-tooling tests, 93 Rust regression tests, 93 gateway scenarios and 395 internal scenarios passed. Production build, workspace typechecks, lint, Rust formatting/clippy, component coverage, release version and artifact checks passed.

Package versions: gateway 0.1.946, web 0.1.454, shared 0.1.104, mobile 0.1.29. No database migration. Command output filtering is enabled by default; `JAIT_COMMAND_OUTPUT_FILTERS=0` disables it.

## [v0.1.945](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.945) — 2026-10-17

- test(contracts): refresh inventory for messenger and worktree changes — 5ac6d8d3
- fix(ci): build gateway workspace dependencies before contract checks — 7c193b17
- fix(gateway): resolve an existing base when creating delivery worktrees (#260) (#261) — 88ac47ae
- fix(e2e): write team-avatar screenshots into the project .jait/shots (#256) — b094d917

Resolve delivery worktree bases in detached and shallow checkouts, and create delivery branches without inheriting the default branch as upstream. Keep team-avatar screenshots under the project .jait/shots directory. Build gateway workspace dependencies before contract CI starts the gateway, and refresh the behavior inventory for the committed messenger and worktree changes.

Validation: 5,178 unit/integration tests passed across isolated and default-state runs (78 skipped); 93 managed gateway scenarios and 281 internal reference scenarios passed. Production build, workspace typechecks, lint, release version and artifact-path checks passed. A clean checkout reproduced the contract startup failure before the dependency build and passed afterward; the refreshed inventory passes the evidence audit.

Package versions: gateway 0.1.945, web 0.1.453, shared 0.1.103. No database migration or application configuration change.

## [v0.1.944](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.944) — 2026-10-16

- test(contracts): add the storage lane vectors and scheduler fixture operations — 83872826
- test(contracts): expand the storage lane driver and provider vectors — ab7d9938
- test(contracts): pre-register seven placeholder contract lanes — c922dc86
- docs(changelog): record the 0.1.943 contract lane verifier — 5e5ad239

Add 177 declarative storage-lane vectors and replay them through the TypeScript reference adapter, extend the fixtures driver with cron-minute matching plus scheduler create/update guard operations, expand the provider vectors, and pre-register the remaining contract lanes as explicit placeholders so the Rust binary reports them instead of silently skipping them.

Validation: 5,174 unit/integration tests passed (78 skipped); 93 managed HTTP/SSE contract scenarios and 281 internal reference scenarios passed, and 177 storage vectors matched the TypeScript reference adapter. Typechecks, Rust unit tests, formatting, clippy, lint, release version and artifact checks passed.

Package versions: gateway 0.1.944, web 0.1.453, shared 0.1.103.

## [v0.1.943](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.943) — 2026-10-16

- fix(threads): allow cross-provider delegation — fe34ef1f
- test(threads): cover cross-provider delegation and model isolation — d16d07f4
- test(contracts): expand security parity coverage inventory — 12cb001d
- test(contracts): add lane verifier for Rust-owned declarative vectors — ebc1ab85
- feat(messenger): share gateway Matrix state and add Rust contracts — 009ae4cc

Move Matrix login, syncing, encryption state and encrypted history recovery into the gateway so clients share a persistent device. Add Rust HTTP and internal acceptance contracts and a migration coverage inventory. Add declarative contract vectors and a lane verifier that replays them through the TypeScript reference adapter. Let chat threads delegate work to agents that run on a different provider, and cover the resulting thread's model isolation with tests.

Validation: 5,174 unit/integration tests passed (78 skipped); 93 HTTP and 50 internal contract scenarios passed. Typechecks, Rust unit tests, formatting, lint and artifact checks passed.

Package versions: gateway 0.1.943, web 0.1.453, shared 0.1.103.

## [v0.1.942](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.942) — 2026-10-16

- feat: expand email and messenger workflows and chat navigation — d75b530e
- perf(build): add bounded local production build — ba325ca7
- fix(web): center update button in collapsed sidebar — bcf52f8d

Expand email account setup, signatures, IMAP/SMTP support and sandboxed HTML previews; add messenger assistant controls and tools, searchable page links, and a personal/project selector for new chats. Prevent redundant screenshot display instructions. Add a bounded Linux local build command to avoid terminal memory throttling: the fresh workspace build completed in 46.69 seconds, with the Vite bundle taking 29.70 seconds.

Validation: full unit/integration suite passes (5,171 passed, 78 skipped). Workspace typechecks, production build, lint, release guard and artifact checks pass. Targeted browser checks pass for email previews (2), messenger tools (3), and agent controls (6). The corrected email privacy check distinguishes CSP-blocked attempts from actual requests; deliberately allowing external styles makes it fail, and restoring CSP makes it pass.

Package versions: gateway 0.1.942, web 0.1.452, shared 0.1.102. No database migration. `bun run build:local` requires Linux with a user systemd manager; its temporary memory budget and timeout do not change ordinary terminal defaults.

## [v0.1.941](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.941) — 2026-10-16

- fix(web): improve browser controls, sidebar overflow and agent graph layout — 6b1fd823

Let clicks and scrolling reach the browser page by default, add an explicit Adjust view mode with scoped keyboard shortcuts, and keep the address bar and live session available in fullscreen. Move excess sidebar navigation and tools into accessible menus on short windows. Compute a stable agent reporting layout before the first visible frame and preserve manual placement during live updates.

Validation: all 8 targeted Chromium UI regressions and 7 graph layout unit tests pass. Workspace typechecks, lint, release version checks and artifact-path checks pass.

Package versions: gateway 0.1.941, web 0.1.451. No database migration or application configuration change.

## [v0.1.940](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.940) — 2026-10-15

- fix(ci): isolate browser smoke ports and clean up server processes — 0561f4b4
- fix(web): preserve mobile drafts while editing queued messages — 9c7a56a9
- fix(gateway): preserve team event order and stabilize test concurrency — c160de61

Use persisted team-message order for delivery outcomes, completion verification and restart recovery, including messages created in the same millisecond. Bound Vitest concurrency and assert warm-session reuse without a wall-clock deadline. Allocate separate browser smoke ports for each CI invocation and clean up the test stack. Keep one mobile composer while editing queued messages, preserve the unsent draft and inline attachments, and add an isolated two-worker UI fixture suite.

Validation: deterministic team outcome regressions fail on the previous code and pass with the fix; 39 team service tests pass. The mobile regression previously showed two editors instead of one; all 27 UI fixture checks pass. Full suite: 5,087 passed, 78 skipped. Production build, workspace typechecks, lint, artifact checks, 33 real Chromium browser-tool tests and 25 web smoke tests pass.

Package versions: gateway 0.1.940, web 0.1.450. No database migration or application configuration change.

## [v0.1.939](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.939) — 2026-10-15

- fix(web): use maintained Vite config for default builds — ed30985a
- fix(web): center mobile mode switch and add agent controls menu — 27cb0c0e

Keep the mobile Manager/Developer switch centered, place agent controls on the left, and preserve account clearance. Add an agent menu with Go to Agents and Stop all agents/Resume agents actions. Include larger horizontal avatars and a vertical collapsed sidebar stack with 16px account clearance. Remove stale generated Vite config files that shadowed the maintained TypeScript config and blocked desktop releases from resolving the Matrix crypto WASM asset.

Validation: the centering regression failed before the fix with a 49px offset at 320px and passes afterward. Six browser checks at 1280px, 390px and 320px, 15 related unit tests, the fail-then-pass Vite config selection test, workspace typechecks, lint, release guard and artifact checks passed. The additional full-app thread-provider check timed out while loading the isolated test server. The production build hit the default Node heap limit; a build with a larger heap is still pending.

Package versions: gateway 0.1.939, web 0.1.449.

## [v0.1.938](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.938) — 2026-10-15

- feat(web): show agent avatar beside recognized @mention names in team chat (#264) (#265) — 9717cbaa

Show each recognized team-chat @mention with the saved agent's existing avatar beside its name. Match multi-word names case-insensitively and prefer the longest matching name; preserve message text and leave recipient routing unchanged. Closes #264 via PR #265.

Validation: the integrated web suite passed 194 files / 1,655 tests. Bugzilla independently verified the final PR head with 39 focused tests and the web suite. Existing gateway CI failures remain tracked separately; the local production web build stalled in disk I/O after increasing Node's heap, so full production packaging remains unverified here.

Package versions: gateway 0.1.938, web 0.1.448. No database migration or required configuration change.

## [v0.1.937](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.937) — 2026-10-15

- feat(messenger): reuse chat composer and add receipts, read actions and dictation — 596a81d2
- feat: add encrypted messenger and improve agent workflows — c4912d4b

Add the built-in encrypted Matrix Messenger with optional Synapse deployment. Reuse Jait's chat composer, messages and scrolling; add public receipt details, manual read/unread controls, notification read actions and room-specific dictation drafts. Includes the agent workflow improvements in the preceding feature commit.

Validation: workspace typechecks and release guard passed; the full unit suite passed 5,062 tests with 78 skipped. Five browser checks with real isolated Synapse, desktop notification tests and Android Java compilation passed. Full-app production packaging and real WhatsApp/Teams bridge accounts remain unverified; dictation browser coverage uses synthetic audio and a mocked transcription response.

Package versions: gateway 0.1.937, web 0.1.447, mobile 0.1.28. Matrix/bridges remain optional and require explicit account setup.

## [v0.1.936](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.936) — 2026-10-15

- fix(network): keep resource controls usable on mobile and isolate browser checks — 8feb3bae
- feat(network): enrich Docker resources and group Jait sandboxes — e5608bee
- fix(chat): load personal history independently of project chats — 8827bd93

Show Docker containers as named resources with stable IDs, explicit application logos, image/network/status details, and a searchable resource picker. Group Jait sandboxes by default with expand/collapse controls; remove duplicate scanned container addresses and local host aliases. Keep scan results available when Docker inventory cannot be read. Docker inspection collects selected metadata only, with bounded work and cached polling.

Align the JavaScript Vite config with the TypeScript config so production source maps remain opt-in.

Load personal chat history independently of the global 100-chat page so project activity cannot hide older personal chats.

Validation: clean workspace typecheck and lint passed; 4,993 tests passed with 73 skipped. Desktop and mobile browser checks passed for logos, details, search, grouping, and Docker-unavailable feedback.

Package versions: gateway 0.1.936, web 0.1.446, shared 0.1.101. No database migration or required configuration change. Existing sandboxes without ownership metadata show owner as not recorded.

## [v0.1.935](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.935) — 2026-10-13

- fix(gateway): keep agent previews usable and recover browser launches — a6746079

Start new agent-created previews shared with the agent while preserving user takeover across reuse, replacement, and restart. Reuse the browser surface's configured-channel and installed-browser fallbacks for standalone screenshots. Report precise browser sharing and missing executable blockers with recovery instructions.

Validation: four regression checks failed before the fixes and pass after them; the full suite passed with 4,983 tests passing and 73 skipped. Typecheck, changed-file lint, and artifact-path checks passed. No database migration or required configuration change.

Package version: gateway 0.1.935.

## [v0.1.934](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.934) — 2026-10-13

- fix(tools): resolve tool aliases exactly and validate advertised constraints — 45f2637b

Resolve discovered tool aliases against the registry and enforce advertised action-specific argument constraints.

Package version: gateway 0.1.934.

## [v0.1.933](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.933) — 2026-10-13

- fix(team-chat): keep execution instructions in task threads — 91d68e15

Route completion and recovery instructions into the receiving task thread instead of the visible room conversation, and keep room messages short and conversational. Detailed final answers are retained by the task thread rather than posted verbatim to the team room.

Package versions: gateway 0.1.933, shared 0.1.100, web 0.1.445.

## [v0.1.932](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.932) — 2026-10-13

- test: expand core smoke coverage and stabilize browser workflows — 7d750b18
- feat(workbench): add agent halt controls and personal chat devices — 514f86fc
- fix(chat): inset message actions without blocking bubble text — 0f723b55
- fix(providers): forward uploaded images and surface ACP failures — 3331c8ef
- fix(chat): reveal transcripts after StrictMode replay — bb9bd8a0
- fix(scheduler): validate cron schedules before persistence — 0f209d4e

Add durable owner halt/resume controls across threads, saved-agent chats, MCP and scheduled work; report stop failures and restore halt state on reconnect. Personal chats can select an owned execution device, while project chats retain their project location. Improve agent run views and graph layout, preserve uploaded images across providers, expose ACP failures, validate schedules, and cover core web workflows in CI.

Migration 75 adds the `agent_control` table. Package versions: gateway 0.1.932, shared 0.1.100, web 0.1.445.

## [v0.1.931](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.931) — 2026-10-12

- fix(gateway): bound tool discovery to prevent chat recovery freezes — 8bbaa55d
- fix(chat): clear sent uploads and preserve attachments in message edits — 1c84fb77
- fix(web): open sidebar update notes outside the navigation rail — b8e732f2

Bound tool discovery on large prompts and recovered chats, retain keywords from both ends, reuse fuzzy comparisons, and perform lexical ranking once. The model still receives the full prompt. Include the previously committed attachment editing and sidebar update-note fixes.

## [v0.1.929](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.929) — 2026-10-12

- fix(gateway): cancel queued team deliveries when stopping threads — e851ace4

Stopping a thread now cancels the team deliveries still queued against it inside the same transaction that marks the thread interrupted, so a stopped thread can no longer leave followers waiting on a delivery that will never start. Sibling threads keep running.

## [v0.1.928](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.928) — 2026-10-12

- fix(web): place team chats panel beside the navigation rail — 0afd3c07
- fix(gateway): allow concurrent work for saved agents — c80e0b92

Let a saved agent own concurrent persona-linked threads: independent tasks now start side by side instead of waiting for the one active delivery, while follow-ups addressed to the same thread stay queued in order.

## [v0.1.927](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.927) — 2026-10-12

- fix(terminal): wait for PowerShell output before completing commands — 9b3e024e

Prevent echoed PowerShell commands from being mistaken for completed prompts, preserving terminal output and native failure exit codes in the packaged Windows gateway.

## [v0.1.926](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.926) — 2026-10-12

- test(e2e): stabilize combined chat and team validation — eb83989d
- fix(agents): align tool execution and preserve blocked delivery work — ff56008a
- feat(agents): display live activity from persistent threads — c7703ac6
- feat(browser): add compact controls and scoped inspection — a2c05ff6
- feat(chat): add stop and steer for queued messages — 22d7a713

Ship the pending chat queue steering, compact browser controls and scoped inspection, persistent agent activity, dynamic tool registration, consent routing, and resumable team delivery fixes together.

## [v0.1.925](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.925) — 2026-10-12

- fix(browser): preserve standard noVNC viewer connections — d772c991
- fix(browser): expose recovery when the browser driver closes — becf3e5e
- test(browser): expect the rebuilt recovery sandbox image — c1747ca5
- fix(chat): show compact named images without draft numbering — bd0157a1
- fix(browser): recover interrupted chat browser connections — 05631f9e
- fix(agents): verify delegated outcomes throughout the hierarchy — 92b23350
- fix(gateway): let GitHub reach the App callback and webhook — 08211a67
- fix(gateway): never derive GitHub App URLs from a spoofable Host header — 9e964d80
- feat(agents): give each agent its own GitHub App identity (#246) — efe069c5
- fix(web): default to Queue while a session is streaming — 08c37e0f
- chore(artifacts): keep generated artifacts inside the project — 2c3e4283

Restore interrupted chat browser connections with renewed scoped access and a usable reconnect control. Report closed browser drivers truthfully and provide an explicit restart action. Keep pasted images inline with compact thumbnails and filenames, and reserve numbering for sent messages. Apply delegated-work verification to root and intermediate leaders.

## [v0.1.924](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.924) — 2026-10-10

- test(e2e): give team chat specs an explicit navigation budget — 21e09215
- test(gateway): use a temporary project root in the browser surface suite — 43e81f6f
- fix(web): release the new-turn scroll reserve when a reply finishes — b1e5d4b5
- fix(web): separate interrupted and failed agent controls — 4a8bd107
- feat(web): give team chats their own panel with room creation — 4b0722a2
- feat(gateway): support named team chats with explicit membership — b6a8c313

Give team chats their own panel with named rooms and explicit membership, so a room can be created from the agent grid and reach only its members. Separate interrupted agent runs from genuine failures in the chat controls and release the scroll reserve once a new reply finishes. Keep the browser surface suite isolated in a temporary project root and give the team chat specs an explicit navigation budget.

## [v0.1.923](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.923) — 2026-10-10

- test(e2e): cover editor panel, terminal cards, and subscription usage — 3752e8d6
- feat(gateway): serve project images, project-local artifacts, and subscription usage — 22aec2dd
- feat(web): add editor image viewer and fix panel restore — f1866646

Serve project images and project-local artifacts from the gateway, and surface subscription usage alongside provider quotas, including reset windows and Ollama usage. Add an editor image viewer and restore panel state after reloads. Default browser screenshots into the project's `.jait/shots` directory, and expand end-to-end coverage for the editor panel, terminal cards, team avatars, and subscription usage screens.

## [v0.1.922](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.922) — 2026-10-10

- fix(ci): preserve build failures and validate browser tools — 69e4c2ae
- fix(browser): display the attached page and package its runtime bridge — 57cabbd7
- fix(gateway): validate tool contracts and preserve delegated execution — 467a87a6
- fix(web): preserve streamed chat state and expose working teammates — 3d8dc0bb
- fix(web): stream commands into persistent terminals without polling — 4d504169
- feat(web): ship team chat avatars and collapsible goals — b0979453

Stream commands and execution output into one persistent terminal without polling. Restore team avatars, working indicators, collapsible goals, mobile composer behavior, and streamed chat completion. Display attached browser pages, retain takeover input after reload, and include the browser bridge in published packages. Expand built-in tool and real browser validation, preserve delegated execution context, reject installer option injection, and propagate failed CI builds correctly.

## [v0.1.921](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.921) — 2026-10-09

- fix(chat): display live agent browsers with takeover controls — 448bb0c3

Show live agent browsers directly in chat with takeover and sharing controls. Keep browsers isolated per chat, respect user control, and persist managed preview panel state for reconnects.

## [v0.1.920](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.920) — 2026-10-09

- fix(gateway): preserve DeepSeek reasoning and unblock interrupted team work — d2c069e1

Preserve complete and empty DeepSeek reasoning across tool rounds and response continuations. Persist thread interruption so queued deliveries can start, ignore late aborted events, and stop native sandboxes without waiting for an unresponsive tool.

## [v0.1.919](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.919) — 2026-10-08

- fix(agents): report blockers honestly and recover failed handoffs — 779248f0

Team deliveries now surface the latest completed assistant answer, fail empty completions and explicit blockers, and request a bounded manager review after failed handoffs. Environment recovery stops after six infrastructure failures across changing errors; repeated errors retain the existing two-retry limit. Team instructions require runtime readiness checks and preservation of failing test exit codes.

## [v0.1.918](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.918) — 2026-10-08

- fix(gateway): omit tool-result name field for OpenCode Go backend — 05bfa562

## [v0.1.917](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.917) — 2026-10-08

- fix(chat): bypass built-in backend validation for CLI providers — 2b1d0f53

## [v0.1.916](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.916) — 2026-10-08

Publish `@jait/shared@0.1.96` with the OpenCode Go backend contracts so gateway connection tests recognize `opencode-go`.

- ci: ride out host OOM in release builds; fix Windows smoke shutdown flake — 227ce412

## [v0.1.915](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.915) — 2026-10-08
- fix(chat): restore pending approvals after reconnects and keep conversation viewport stable — a036ee65
- feat(opencode): connect Go backend with credential setup, model discovery and native Claude/GPT formats — ffc9de49

## [v0.1.914](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.914) — 2026-10-08
- fix(runtime): isolate evaluation backends and use bundled Windows ConPTY — eb2052ca

## [v0.1.913](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.913) — 2026-10-08
- fix(deps): pin compatible React and tooltip dependencies — 708d25da
- test(e2e): align fixtures with authenticated sessions and current UI — b6018ef1
- fix(chat): preserve drafts, subscriptions, attribution and preview focus — 434df376
- feat(agents): show saved routing decisions in team message menus — f2117f05

## [v0.1.912](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.912) — 2026-10-08
- fix(agents): tighten graph spacing and fit the team viewport — 24ed7e5c
- chore(deps): update ACP adapters and compatible npm dependencies — 691cc147
- fix(agents): include persona descriptions in team speaker selection — de4b4d0a

## [v0.1.911](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.911) — 2026-10-08
- fix(usage): preserve reported Ollama quota across activity refreshes — 7d9c6002
- feat(chat): render Mermaid diagrams inline — a54dc61c
- fix(agents): preserve execution context and bound stalled team work — 986cbab7
- fix(updates): stage gateway upgrades and verify rollback — 75289285

## [v0.1.910](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.910) — 2026-10-07
- feat(agents): run team work in threads and resume interrupted agents — f1e43d5a
- fix(usage): show Ollama request activity without inventing quota — c91c4c97
- fix(consent): approve pending chat requests from notifications — 9cdd0259

## [v0.1.909](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.909) — 2026-10-06
- feat(agents): route team messages automatically with shared chat composer — d54eded4

## [v0.1.908](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.908) — 2026-10-06
- fix(web): render saved graph avatars and keep labels visible — 3d39a871
- feat(agents): finish persona chat, reporting graph and outage recovery — 0837cd9f

## [v0.1.907](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.907) — 2026-10-07
- feat: add persistent team rooms, agent handoffs, and Jait link cards

## [v0.1.906](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.906) — 2026-10-06
- feat: add capability catalog, agent tooling, security workbench, and fixes — 2fb7cdab

## [v0.1.905](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.905) — 2026-10-06
- fix(ci): synchronize lockfile with gateway dependencies — 96cbe6ca
- test(gateway): remove timing and system ripgrep assumptions — 30546174

## [v0.1.904](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.904) — 2026-10-06
- fix(tools): stabilize harness paths and gate low-relevance ranks — 63586d88

## [v0.1.903](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.903) — 2026-10-05
- feat(evaluation): add ten progressive provider tasks and trace judges — 23158e10
- fix(tools): expose unavailable regex and no-op edits — 6d2f17be
- test(web): call desktop window hook through component harness — 57fbc4f6

## [v0.1.902](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.902) — 2026-10-04
- fix(web): restore auto-approval beside chat history — 6ceab4fb

## [v0.1.901](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.901) — 2026-10-04
- chore(release): bump gateway to v0.1.901 — 8e6494a0
- fix(desktop): forward gateway mcpServers to codex and claude thread starts — 12466ef5

## [v0.1.900](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.900) — 2026-10-04
- fix(terminal): await PTY exit before completing stop — da140246
- fix(desktop): handle signalled smoke processes without missing exit — 2571e2cc

## [v0.1.899](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.899) — 2026-10-04
- fix(desktop): await window listener cleanup to prevent startup crash — 9699d502
- fix(desktop): authenticate packaged gateway smoke checks — e7bdf5d4

## [v0.1.898](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.898) — 2026-10-03
- docs: define the network security workbench direction — 81ae5baa
- fix(desktop): preserve titlebar drag and window controls — 391a4a64
- feat(web): show thread start times in manager lists — 403d9061
- feat(web): add persistent todo creation-date sorting — b576f890
- fix(web): expand queued messages without dragging or shifting the chat — 6c093330
- fix(security): enforce account ownership for gateway controls and previews — 85e75f46

## [v0.1.897](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.897) — 2026-10-02
- feat(web): live browser tool activity in tool call card — 9e66a066
- fix(web): render attachments above message text — 469985d2
- fix(web): overlay tauri drag region so header buttons stay clickable — 82b6e02c
- fix(desktop): keep model discovery responsive during turns — eec279dc

## [v0.1.896](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.896) — 2026-10-02
- feat(agents): add animated creatures, run controls, and durable timers — 0372b78f
- fix(web): reveal source control when clicking chat changes — 1b52ece5
- fix(gateway): preserve whitespace in streamed Codex thinking — caea8522

## [v0.1.895](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.895) — 2026-10-02
- feat(gateway): pause scheduled agents before disk exhaustion — 9088d77f

## [v0.1.894](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.894) — 2026-10-01
- chore(release): bump gateway to v0.1.894, web to 0.1.422 — 9b2c0508

## [v0.1.893](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.893) — 2026-10-01
- fix(web): open source control directly from the git-diff pill — 5c69481a
- feat(web): unify Q&A and secure prompt cards above the chat input — 80f0a7d7
- fix(web): keep follow-up messages below mobile header controls — ad1eea8d
- fix(gateway): skip ignored paths in stacked worktree copies — 6d2134b4
- fix(gateway): report disk-janitor reap failures and permission errors — 92abb1b3
- fix(gateway): run writable-mount sandboxes as the host user — b90beffe

## [v0.1.892](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.892) — 2026-09-30
- fix(web): keep Mermaid JSON-RPC resolution compatible with ACP — 396c22cd

## [v0.1.891](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.891) — 2026-09-30
- fix(gateway): run bundled ACP adapters and reset cached models — e03f7474
- feat(web): move sidebar collapse control into the header — abe23ee0
- fix(web): clarify provider CLI update progress and labels — 0a903d73

## [v0.1.890](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.890) — 2026-09-29
- feat(web): swap sidebar collapse control and fix changed-files shortcut — c0dbc8c4

## [v0.1.889](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.889) — 2026-09-28
- test(web): fix stale sidebar brand assertion — 85d41f31

## [v0.1.888](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.888) — 2026-09-28
- feat(web): guide first-run setup to a chosen project — 4d2cd764

## [v0.1.887](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.887) — 2026-09-28
- feat(web): refine sidebar account row and collapse controls — cf210365
- test(web): align manager sidebar account assertions — 8a8ed812

## [v0.1.886](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.886) — 2026-09-28
- feat(web): move update control into navigation sidebar
- fix(chat): keep new mobile messages clear of floating controls
- fix(web): open source control without entering editor mode
- fix(gateway): avoid reusing terminals with active background commands

## [v0.1.885](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.885) — 2026-09-28
- test(web): align sidebar assertions with account menu — 58aa2b88

## [v0.1.884](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.884) — 2026-09-27
- fix(gateway): prevent SSH password echo — bf76bc85
- feat(web): refine navigation and model picker — e1a91352

## [v0.1.883](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.883) — 2026-09-27
- feat(web): open model picker at model step and add circular update progress — f19a8a4b

## [v0.1.882](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.882) — 2026-09-27
- fix(web): restore compact approval indicator and stepped model picker — 2d390cdb

## [v0.1.881](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.881) — 2026-09-26
- feat(web): ship navigation sidebar and model picker updates — 7e14c723

## [v0.1.880](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.880) — 2026-09-26
- fix(chat): preserve references and attachments when editing sent messages — 6ad3abea
- fix(web): restore file divider and tidy provider updates — b9f4162f
- test: align queue and CLI metrics assertions — 44619942
- fix(ci): serialize Vite builds on shared runner host — bf30af02

## [v0.1.879](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.879) — 2026-09-25
- fix(chat): guard queued message content trim against non-string values — 6aab9122
- fix(ci): cap Node heap for self-hosted vite builds — 38006ef7

## [v0.1.878](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.878) — 2026-09-25
- docs(readme): rewrite overview, install and configuration sections — 17a12b39
- feat(preview): shareable preview sessions and reliable starts — d76b4ce1

## [v0.1.877](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.877) — 2026-09-25
- feat(agents): org structure with roles, reporting lines, and provider/model runtime — bdeb24e4
- Restore merged composer and rework agent chat on shared PromptInput — d162cfd0

## [v0.1.876](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.876) — 2026-09-24
- fix(web): restore merged todo + file-changes surface around chat composer — eeefc180

## [v0.1.875](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.875) — 2026-09-24
- feat(web): scrollable chat sidebar panes with draggable persisted divider — 9e55ed95
- feat(manager): fully-working agents page with node permission management — 201e0928

## [v0.1.874](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.874) — 2026-09-24
- test(e2e): cover jumping to a restarted turn when editing — 38f4a25b
- fix(web): snap restarted turns into view instead of animating — ceda831a
- fix(web): align unread sidebar icons and bolden unread titles — 5e80808c
- fix(web): restore composer input styling and move controls to a plain footer — 180ce625
- fix(web): make production sourcemaps opt-in via BUILD_SOURCEMAP — 083b9d3b

## [v0.1.873](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.873) — 2026-09-24
- feat(web): mode sidebar, session unread accents, dicebear avatars — 60367deb
- feat(mobile): persist device id in native Android preferences — b5f5f8be
- feat(gateway): track session unread state with viewedAt — ed97b172

## [v0.1.872](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.872) — 2026-09-24
- feat: manager workspace navigation and persistent agent profiles — 35c605fe

## [v0.1.871](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.871) — 2026-09-23
- feat: improve manager views and gateway startup reliability — cc9a6924

## [v0.1.870](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.870) — 2026-09-23
- fix(gateway): contain queued-message drain failures instead of crashing — b0c9b5e3
- fix(desktop): surface codex turn failures instead of faking success — fe1a9351
- feat(notifications): summarize finished responses in push notifications — d1cae02c
- fix(gateway): stop reporting a cancelled turn as completed — b05ee7f3
- fix(remote): keep project sessions and terminals on the owning node — cf6e0d20
- fix(gateway): derive provider quota reset windows consistently — 936c77e6
- feat(web): show provider brand icons and CLI update actions — 536732b1
- feat(providers): surface CLI update availability and add update action — ae1def37

## [v0.1.869](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.869) — 2026-09-22
- fix(web): open composer control tooltips below the trigger — 31ab69f5
- fix(web): show cached provider limits before the live usage refresh — 016e111b
- feat(gateway): let the System One Model use any OpenAI-compatible endpoint — d4d2fcfa

## [v0.1.868](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.868) — 2026-09-22
- docs: describe the opt-in System One ranking model — e8756709
- feat(gateway): add System One model for tool, prompt and memory ranking — 79774f0d
- fix(web): collapse queued-message actions to icons on mobile — d30c30de

## [v0.1.867](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.867) — 2026-09-21
- feat(notifications): open the originating chat from notification taps — 8e6fe6f0
- fix(web): keep the todo clear button from stretching in narrow panels — abe9d413
- docs: correct v0.1.866 changelog commit — 10ec1733

## [v0.1.866](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.866) — 2026-09-20
- fix(gateway): hide misleading Ollama quota reset dates — 880d5ea3
- fix(web): align mobile todo close button — 880d5ea3

## [v0.1.865](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.865) — 2026-09-19
- fix(web): smooth chat switches and align mobile todo close — ac66b342

## [v0.1.864](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.864) — 2026-09-18
- chore(desktop): refresh Tauri command schemas — ce611c00
- perf(agent): reduce repeated model context usage — d1fe5a26

## [v0.1.863](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.863) — 2026-09-18
- fix(desktop): embed tray icon from Tauri assets — e80949b6

## [v0.1.862](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.862) — 2026-09-17
- feat(desktop): replace Electron shell with Tauri — 1b430cdd

## [v0.1.861](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.861) — 2026-09-16
- test(e2e): meter parallel chat panel re-renders under load — 3c45931c
- perf(web): stop re-rendering parallel chat panels on every streamed token — eae6e69a
- fix(gateway): normalize Tauri runner events into canonical provider events — a3f9eb30
- fix(desktop-tauri): wrap remote provider events in the Electron child envelope — 36b1964d

## [v0.1.860](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.860) — 2026-09-16
- fix(desktop-tauri): load remote Codex models — 3c6f0758

## [v0.1.859](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.859) — 2026-09-16
- fix(web): reconcile model selection once the active provider scope loads — 731b4ecf
- fix(web): show provider/model tooltip above the trigger — 448f9dc9

## [v0.1.858](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.858) — 2026-09-16
- feat(web): collapse long pastes into reviewable text attachments — 380e0c24
- fix(release): retry registry checks so propagation lag can't fail a release — b12f746f
- fix(release): stop shipping gateways whose deps are unpublished — 99fe6a94

## [v0.1.857](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.857) — 2026-09-15
- fix(terminal): report real pwsh exit codes instead of stale $LASTEXITCODE — 6d918457

## [v0.1.856](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.856) — 2026-09-15
- fix(chat): validate completed history without reloading the chat — 0394616b
- fix(terminal): ship shell integration and preserve remote execution results — e6db128a
- fix(desktop-tauri): authenticate the selected provider — fe7d8bf2

_Note: v0.1.854 and v0.1.855 never reached the npm registry (their uploads
stayed staged and were never committed), so their changes ship in v0.1.856._

## [v0.1.853](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.853) — 2026-09-15
- fix(desktop-tauri): run terminal and provider CLIs on Windows — 1dcdb1c7

## [v0.1.852](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.852) — 2026-09-15
- test(e2e): prove chat assignment survives navigating between projects — 561e9e39
- feat(chat): flag chats whose last reply failed — b5a239bd
- feat(usage): explain why local Ollama usage is empty and how to fix it — d375efaa
- fix(copilot): log in through the CLI instead of ambient GitHub tokens — b47a4c35
- test(e2e): mount shared web fixtures from the web workspace — 02f299f4
- fix(chat): keep personal sessions out of projects — 8931501b
- fix(web): isolate image controls from message editing — b23c9c35
- fix(prompts): make Q&A links and Wear answers reliable — 1f320fb8
- ci(release): keep npm verification alive through staged publishes — ad413830

## [v0.1.851](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.851) — 2026-09-14
- ci(release): verify the npm publish through npm's own registry — 99896c25

## [v0.1.850](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.850) — 2026-09-14
- ci(release): verify the gateway version on the registry — 97720c4c
- test(web): cover the live terminal binding end to end — 9ed0f774
- fix(web): recognise every Jait terminal tool alias — 82937b9e
- fix(web): stop image expansion from opening the message editor — 681be5fc

## [v0.1.849](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.849) — 2026-09-14
- feat(gateway): query Ollama Cloud quota with the signed-in device key — 94704e8d
- perf(web): bound minimap work for large transcripts — 9288f5b1
- fix(web): highlight every open chat and resize panels by dragging — 5e579f74
- test(web): cover the parallel chat layout end to end — ecfe9281

## [v0.1.848](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.848) — 2026-09-14
- fix(web): show shared composer controls in parallel chat panels — b1157e65

## [v0.1.847](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.847) — 2026-09-14
- feat(usage): show the signed-in Ollama account and report self-hosted quota — 9112c642
- fix(chat): replay settled terminal output with its ANSI colours — f6a96e54

## [v0.1.846](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.846) — 2026-09-13
- fix(web): keep chat read markers tied to the visible transcript — 4ba15d20
- fix(gateway): acknowledge read state from the client's observed activity — 8bc59249
- chore(web): drop unused stream text pacer module — 20e290f4

## [v0.1.845](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.845) — 2026-09-12
- fix(desktop): preserve Windows resource path in gateway test — 45e34302
- perf(web): reduce long-chat minimap work — c4c2157e

## [v0.1.844](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.844) — 2026-09-12
- feat(desktop): host the gateway from the Tauri app — 9a6da115

## [v0.1.843](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.843) — 2026-09-12
- fix(web): restore stream-text-pacer module and bump gateway to v0.1.843 — cffbf21c

## [v0.1.842](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.842) — 2026-09-12
- fix(gateway): add missing state-directory module used by the Git service — 9fbbb282

## [v0.1.841](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.841) — 2026-09-12
- feat(git): unify source-control badge and diff HUD on one Git service — b0a0a849

## [v0.1.840](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.840) — 2026-09-11
- fix(web): restore composer controls in parallel chat panels — e87aaffc

## [v0.1.839](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.839) — 2026-09-11
- feat(web): replace jobs card grid with a compact jobs table — 3bc7d468
- fix(web): hand the measured chat panel width down from App — 2d081ed6
- fix(gateway): stop quarantining re-reads whose earlier result was compacted — 969dbb57

## [v0.1.838](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.838) — 2026-09-10
- feat(web): unify panel chat composer and fix floating indicator overlap — 612769b5

## [v0.1.837](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.837) — 2026-09-10
- feat(web): make workspace panels consistent — 301eae20
- fix(web): freeze tool terminal transcript once a bounded command completes — ab48b2ef
- fix(desktop): make koffi bindings safe for repeated Node-ESM loads — dbeb776b

## [v0.1.836](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.836) — 2026-09-10
- Remove provider model selector from app header — b3eadd54

## [v0.1.835](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.835) — 2026-09-10
- fix(desktop): make computer control lifecycle reliable — a3614ef0

## [v0.1.834](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.834) — 2026-09-10
- feat(gateway): fetch live provider subscription usage per profile — 2d9726c0
- feat(web): panel-based shell with parallel chat panels — c7ce66d1
- feat(web): render per-result entries for project search tool calls — 44891123
- fix(terminal): strip OSC title sequences before single-char ANSI branch — 142421a0

## [v0.1.833](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.833) — 2026-09-09
- fix(desktop-tauri): enable updater commands and polling — 6edd6619

## [v0.1.832](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.832) — 2026-09-09
- fix(desktop-tauri): unwrap browse Result envelope and fix Windows drive roots — 149b77a8

## [v0.1.831](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.831) — 2026-09-08
- fix(gateway): isolate concurrent scheduler jobs — 28bf7d0e
- fix(web): decouple editor from sidebar navigation — e266fcd5

## [v0.1.830](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.830) — 2026-09-08
- fix(gateway): emit context snapshot once per turn to bound memory — e6992c52
- fix(web): open provider select tooltips to the left — dd0a4552

## [v0.1.827](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.827) — 2026-09-07
- feat(desktop): migrate device ID, add nativePlatform and providerType — a9f4af3d
- feat(web): simplify folder picker with inline path entry — 4c4030d9
- fix(web): show terminal slice only while tool call is running — 3a337cc5
- feat(web): add HTML presentation export — 16f814e0
- feat(web): add source control sidebar view — 982a9c62
- feat(gateway): add project.transfer tool and session attach on project create — e53e108e
- fix(gateway): exclude .git from worktree copy-on-write clones — 4809d02f

## [v0.1.826](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.826) — 2026-09-07
- fix(web): remove ready-to-use icon from provider select — c9f0c0c2
- fix(gateway): never graphify home/root; default cron projectRoot to session context — a5b2c2c8

## [v0.1.825](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.825) — 2026-09-06
- fix(web): refine panel resize handles — 056c8581

## [v0.1.824](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.824) — 2026-09-06
- fix(chat): reduce Codex provider token overhead — fb84e1aa
- fix(terminal): preserve completed command output — 1ce13d0b

## [v0.1.823](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.823) — 2026-09-06
- feat: refine chat controls and mobile interactions — 620c214d

## [v0.1.819](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.819) — 2026-09-04
- docs: goal skills concept proposal (/goal loop engineering) — 90526d10
- chore(mobile): serve Capacitor Android content over https with mixed content allowed — e9e27d7e
- refactor(web): unify backend state via useBackendState, drop legacy agent/voice UI, refresh chat composer — a5bf098c
- feat(web): shared node capability labels in permissions gate and settings tab — 3846c9b9
- feat(chat): per-user default streaming action setting (steer/queue/thread) — 08c2d1c5
- feat(providers): report node-local install status and ACP availability — a7091f9c
- feat(gateway): session.sql tool for safe read-only SQLite queries over chat data — 225b1833

## [v0.1.818](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.818) — 2026-09-03
- feat(gateway): project.message reuses the caller's chat — assigns it to the project and runs the turn in it — 2b3e8aa7

## [v0.1.817](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.817) — 2026-09-03
- feat(desktop-tauri): auto-updater with signed NSIS artifacts and login-item takeover — eb92774e
- fix(web): render memory-engine flow memories as list in memory.search tool card — 38efdc72

## [v0.1.816](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.816) — 2026-09-03
- feat(chat): fork sessions into parallel Ask-in-parallel branch chats — 31f3c841

## [v0.1.815](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.815) — 2026-09-02
- feat(gateway): archive stale sessions in retention sweep — 91aa84fc

## [v0.1.814](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.814) — 2026-09-02
- perf(gateway): replace /health count scans with indexed COUNT(*) — 6f9fb2f7

## [v0.1.813](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.813) — 2026-09-02
- fix(tauri): maximize glyph no longer sticks after rapid double toggle — 9adf8911

## [v0.1.812](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.812) — 2026-09-01
- chore(release): maintenance bump — rebuild with no functional changes since v0.1.811

## [v0.1.811](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.811) — 2026-09-01
- feat(web): native Windows caption buttons with Electron-matching sizing — efe044dd
- feat(desktop): add search-op IPC + browse-path parity for shared web code — 222d2ff7
- fix(tauri): glue execute envelope + shell parity with Electron — b9f8745c

## [v0.1.810](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.810) — 2026-09-01
- chore(release): maintenance bump — no functional changes since v0.1.809

## [v0.1.809](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.809) — 2026-09-01
- fix(tauri): adapt tray menu code to tauri 2.11 MenuItemBuilder API — 4598621b

## [v0.1.808](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.808) — 2026-09-01
- fix(gateway): batch session-event persistence to stop chat streaming stalls — 0375efc8
- feat(desktop-tauri): add tray, single-instance focus, and launch-flag argv handling — e3581f6d

## [v0.1.807](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.807) — 2026-09-01
- fix(desktop-tauri): reach Electron parity for path handling and node ops — c65fc440
- fix(web): hide floating chat indicators when the chat panel is too narrow — 159ae81a

## [v0.1.806](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.806) — 2026-09-01
- fix(web,desktop-tauri): render custom caption buttons in the Tauri frameless shell — 747c361b

## [v0.1.805](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.805) — 2026-09-01
- fix(web): defer node permissions gate until after login and backend selection — 4c479d69

## [v0.1.804](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.804) — 2026-09-01
- fix(gateway): wrap PowerShell terminal input in bracketed paste to stop PSReadLine echo doubling — 1e9006c9
- fix(web,desktop-tauri): let unreachable-gateway screen set the backend URL — be9e6976

## [v0.1.803](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.803) — 2026-09-01
- fix(desktop-tauri): bundle frontend in Windows installer — 2b965da1

## [v0.1.799](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.799) — 2026-08-31
- fix(ci): add userspace deb fallback so Tauri Windows toolchain self-heals on sudo-less runners — c60140b9

## [v0.1.777](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.777) — 2026-08-27
- fix(web): recover stuck chat on tab return via snapshot — 4b9b691b
- fix(web): reveal all streaming message parts smoothly — bd1e0313
- feat(web): scroll-up preview pill jumps to previous prompt — 7eae04ef
- fix(web): skip history-loading flash for pristine new chats — 8955684f

## [v0.1.776](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.776) — 2026-08-26
- fix(gateway): wait synchronously for finite one-shot commands — c9e102c5
- fix(web): enable runtime-mode selector for jait chat input — dc95ae82
- feat(gateway): full-access runtime mode bypasses consent prompts — 15d7ba19

## [v0.1.775](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.775) — 2026-08-26
- fix(web): refresh finished chat snapshot on tab return — 8e72cdd6

## [v0.1.774](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.774) — 2026-08-26
- fix(web): smooth expand for streaming thinking blocks — 5728b49e
- fix(web): auto-reload once on stale-bundle render-loop crash — 80d3e698
- feat(web): add vLLM backend and iconized backend picker — ed237310
- feat(gateway): add vLLM model group — 29a20073
- feat(shared): add vLLM backend — 6b701144

## [v0.1.773](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.773) — 2026-08-26
- feat(web): redesign trajectory inspector with native Jait styling — af89896e
- fix(web): keep tool-card scroll anchoring through delayed content growth — 8d2559ba

## [v0.1.772](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.772) — 2026-08-26
- fix(web): drop queued row when that message actually starts running — ba8f8c98
- fix(web): keep current transcript stable when starting a new chat — 5a144df8

## [v0.1.771](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.771) — 2026-08-26
- fix(web): wrap long terminal output lines instead of clipping them — 2e1bd5e9
- test(gateway): make malformed-base-URL probe test genuinely invalid — 468bb4bb

## [v0.1.770](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.770) — 2026-08-26
- feat(web): route dropped folders/files into chat input — aff06fe8

## [v0.1.769](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.769) — 2026-08-25
- feat(web): add backend options and per-instance test button — f8dc89ac
- feat(gateway): add generic per-backend test endpoint and model routing — adf35666
- feat(shared): extend JaitBackend type, defaults, and base-URL normalisation — 069a213b

## [v0.1.768](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.768) — 2026-08-25
- refactor(web): replace dual chat transport with single durable SSE subscription — 7db112cf
- fix(gateway): run background commands in their own terminal — 69e7d11c
- fix(web): route WS through /ws proxy only for same host — 2db22698

## [v0.1.767](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.767) — 2026-08-25
- fix(web): route dev websocket via vite proxy and drop noisy StrictMode — ce33ad22
- feat(web): open a folder passed to the desktop app as a project — 248f274f
- feat(web): attach live terminals to running tool cards — 6e953b5c
- feat(gateway): broadcast terminal.execution events for live tool cards — 7247da81
- fix(gateway): return 204 from /api/auth/refresh when no session exists — 43713c52

## [v0.1.766](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.766) — 2026-08-25
- fix(web): anchor toggled tool cards and skip initial transcript fill scroll — e3940025
- fix(gateway): wait for real shell prompt before writing to remote terminals — 5c39776b

## [v0.1.765](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.765) — 2026-08-24
- fix: stabilize background terminals and queued messages — fdfbeb73

## [v0.1.764](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.764) — 2026-08-24
- feat(web): replace legacy backend configs with named instance editor in API settings — 12466c0d

## [v0.1.763](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.763) — 2026-08-24
- fix(web): preserve terminal rendering in command cards — 05de8dba

## [v0.1.762](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.762) — 2026-08-24
- fix(web): bound tool terminal cards to command output — b2602445

## [v0.1.761](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.761) — 2026-08-24
- fix(web): scope tool terminal output to each command — 5c88b49c
- fix(gateway): route MCP terminal calls through the remote node executor — 42e0a521

## [v0.1.760](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.760) — 2026-08-24
- fix(web): provide session context to sub-agent tool calls in assistant segments — 77ed4e7f
- fix(gateway): reattach requested remote terminals after surface state loss — c72759ae

## [v0.1.759](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.759) — 2026-08-24
- feat: support multiple Jait backend instances — 931381e5

## [v0.1.758](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.758) — 2026-08-24
- feat(web): show live read-only terminal in tool cards — 9553da12
- feat(gateway): route provider terminals to Jait surfaces — 58871719

## [v0.1.757](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.757) — 2026-08-24
- fix(web): keep SSE stream attached across send and mid-answer reconnect — 9c0b3141
- fix(gateway): remove CLI turn inactivity watchdog — fe7f6fe0
- fix(web): make empty header regions draggable in electron — 9e5f7a46

## [v0.1.756](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.756) — 2026-08-23
- fix(gateway): finish with a persisted fallback answer when a round delivers only empty/timing-noise reasoning — 489bb810

## [v0.1.755](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.755) — 2026-08-23
- feat(web): show waiting-for-approval state and summary on pending tool calls — 29f9d383

## [v0.1.754](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.754) — 2026-08-23
- fix(gateway): keep CLI turns parked on approval past inactivity timeout — aab0501d

## [v0.1.753](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.753) — 2026-08-23
- fix(web): stop auto-restore from re-enabling a deactivated code editor — ba7eb40f

## [v0.1.752](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.752) — 2026-08-22
- fix(web): render editor-mode status icon blue (instead of theme primary) in the project list even when the project is not currently being viewed, and muted gray when inactive

## [v0.1.749](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.749) — 2026-08-22
- fix(mobile): restore Android release build — AgentOverlayPlugin still called the removed WearBridge.relayQuestion, so :app:compileReleaseJavaWithJavac failed and the v0.1.748 release never shipped an APK; switch it to relayAttention (the v0.1.747 attention rename)

## [v0.1.748](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.748) — 2026-08-22
- fix(release): republish @jait/shared with the attentionKey export the gateway v0.1.747 imports at runtime — the previous release added it to shared source without bumping its version, so the published gateway resolved the stale @jait/shared@0.1.75 and crashed on startup with "does not provide an export named 'attentionKey'"

## [v0.1.747](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.747) — 2026-08-22
- feat(gateway,web,mobile): once-per-device notifications via stable attention key; fix watch app + dark/light mode; release v0.1.747 — 2a2b4198

## [v0.1.746](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.746) — 2026-08-22
- fix(web): update session-selector test for always-present 'Personal chats' drop target; release v0.1.746 — 3f0c63d9
- chore: sync bun.lock with workspace package versions — c8410624

## [v0.1.745](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.745) — 2026-08-21
- chore: release v0.1.745 — 17c74336

## [v0.1.744](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.744) — 2026-08-21
- feat(web): drag chats between projects/personal; fix edit-composer swarm target + sub-agent mission modal alignment; release v0.1.744 — 352eafff

## [v0.1.743](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.743) — 2026-08-20
- feat(gateway,web): remote bg-command completion routing, disk retention janitor, shell-prompt + prewarm; release v0.1.743 — a2a1d935

## [v0.1.742](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.742) — 2026-08-20
- fix(web): fix minimap rail scrubbing — pan on rail scale, sizer offset in content coords, pointer capture; release v0.1.742 — 79eedc0e

## [v0.1.741](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.741) — 2026-08-19
- fix(web): keep collapsed tool-card header in view via manual scroll nudge; release v0.1.741 — 0ca085de

## [v0.1.740](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.740) — 2026-08-19
- fix(web): slide content up and scroll collapsed tool card into view; smooth user-message alignment — a08d67f0
- ci: use system CA for release asset upload — 2ae4ffd4

## [v0.1.739](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.739) — 2026-08-18
- fix(web): align minimap scroll math with real scroll range and sizer offset — 1d23bfed

## [v0.1.738](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.738) — 2026-08-18
- fix(web): make chat scroll-to-bottom reach the true end and add jump-to-previous-message button — 4455a43b

## [v0.1.737](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.737) — 2026-08-18
- fix(web): restore ChatGPT-style new-turn top anchoring in chat scroll — 15aee771

## [v0.1.736](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.736) — 2026-08-18
- fix(web): keep global new chat personal after opening a project — 4add9d3d
- refactor(web): extract chat minimap into a dedicated component with tests — 3f6460da

## [v0.1.735](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.735) — 2026-08-17
- fix(web): persist per-project editor layout across switches and reloads — 0c499945

## [v0.1.734](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.734) — 2026-08-17
- chore(release): retry npm publishing after GitHub rate-limited the checkout action during the v0.1.733 release

## [v0.1.733](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.733) — 2026-08-17
- fix(web): map minimap rows to persisted semantic bands and stabilize provider picker — 3c9dd9e9

## [v0.1.732](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.732) — 2026-08-17
- fix(web): render all chat lines in minimap including thinking and tool rows — 0f398916

## [v0.1.731](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.731) — 2026-08-17
- fix(web): persist per-project panel layout and surface missing project paths — eb728631

## [v0.1.730](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.730) — 2026-08-17
- fix(web): refine chat scrolling and provider picker — d2cf0793

## [v0.1.729](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.729) — 2026-08-17
- release: v0.1.729 — c59961c7

## [v0.1.728](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.728) — 2026-08-16
- fix(web): make resumed chat streams generation-owned and self-healing — a 3s snapshot handshake timeout and 40s heartbeat watchdog abort hung SSE connections, fresh snapshots repair missed events, retryable HTTP/body/EOF failures reconnect, stale generations cannot write, and failed handshakes keep jittered exponential backoff until a healthy snapshot resets it
- feat(web): expand the trajectory view into a full step inspector with request/provider metadata, context-usage steps, complete tool payloads/results, nested call ids, completion timing, searchable details, and responsive tabbed summary panels while keeping the chat composer outside the trajectory pane
- feat(gateway + web): add an authenticated model-catalogue reset endpoint and Settings actions for every provider group, clearing gateway and browser caches so the next model-picker open fetches the current provider list
- feat(shared + gateway + web): persist terminal height and split-column width per project, restore and clamp them on project switches, report changes only after drag completion, and merge partial layout updates without discarding saved dimensions or visibility
- feat(web): combine projects and root-level personal chats into one searchable `Projects & Chats` sidebar hierarchy with a dedicated new-chat action and unified empty/search states
- fix(web): make fenced-code highlighting react to light/dark theme changes, normalize common language aliases with plain-text fallback, highlight completed responses immediately, and retain a short debounce only while code is streaming

## [v0.1.727](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.727) — 2026-08-16
- fix(gateway + web): persist a sub-agent tool call's ordered child segments (thinking / text / nested tool groups) in the streaming accumulator and replay them in reload snapshots, so a reconnected or reloaded chat renders the sub-agent card's full interleaved history instead of only its newest part
- refactor(web): theme the SSE debug and trajectory panels with the app's context-indicator palette and popover/muted/border tokens so they follow light/dark theme switching instead of a fixed dark palette (done/error keep explicit status colors)

## [v0.1.726](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.726) — 2026-08-16
- fix(gateway + web): add a cross-round replayed-reasoning guard to `runAgentLoop` that pairs verbatim thinking with the same tool-call signature and stops the turn (after one corrective steer) instead of letting a deterministic provider (Ollama / `deepseek-v4-flash:0731-cloud`) burn the whole round budget replaying the same reasoning + quarantined call
- fix(gateway + web): emit a `content_rollback` event whenever the loop discards a generation after streaming (runaway repetition / replayed-reasoning loop) and roll back the live token/segment accumulators in the CLI chat route, the web streaming hook, and the provider adapter so reload snapshots don't persist content the loop itself removed

## [v0.1.725](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.725) — 2026-08-16
- feat(gateway): add a typed `request` variant to the gateway's `StreamEvent` union so the turn-boundary event is constructed as a typed `StreamEvent` instead of `as unknown as StreamEvent`
- feat(shared + gateway + web): add a shared `TrajectoryStreamEvent` type in `@jait/shared` (re-exported from the types barrel and root) and use it in both the gateway trajectory SSE endpoint and the web debug hook, removing the duplicated inline interface
- fix(gateway): make the search regex-retry path deterministic on CI runners without ripgrep by injecting a fake `rg` through the existing `rgCommand` runtime hook

## [v0.1.724](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.724) — 2026-08-16
- feat(gateway): per-session trajectory SSE endpoint (`GET /api/sessions/:sessionId/trajectory`) that replays the persisted stream-event log then forwards live events, staying open across turns with a 15s keepalive — so a trajectory/debug view shows a session's full history (even after reload or session switch) and keeps following new turns
- feat(gateway): persist every stream event to a new bounded `session_events` table (20k rows/session, pruned incrementally) and emit a synthetic `request` turn-boundary event at turn start, making the gateway the single source for trajectory turn boundaries instead of a client-synthesized push
- feat(web): trajectory panel now streams the gateway's per-session trajectory (history replay + live) with dedup by `log_id`, capped exponential backoff reconnect, and a live-connection indicator dot; the in-memory debug log is only used when no session is active
- fix(web): force-reconnect the sidebar socket on window resume — mobile browsers can suspend the socket in the background without firing `close`, so a reconnect unconditionally re-pushes the authoritative snapshot and never leaves a stale streaming spinner after the tab is hidden
- fix(web): gate the patch-notes hover card behind `(hover: hover) and (pointer: fine)` so touch devices don't get a covering full-width bottom sheet that blocks the update button
- fix(web): hide the GitDiffIndicator overlay in trajectory/debug mode so it no longer covers the panel
- fix(gateway): isolate failing stream subscribers — a client that disconnected a moment ago can no longer abort event delivery to the other subscribers

## [v0.1.723](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.723) — 2026-08-16
- fix(gateway): kill the search retry loop that dominated broken turns — a search root that does not exist, a `path` pointing at a file, or a missing ripgrep all used to surface as the same unfixable "ripgrep is unavailable and Git is required" error, which the model could only respond to by retrying (one turn reached 1034 calls); search now resolves relative paths against the project root, validates the root up front as a named input error, separates a sync-throw ENOTDIR from a missing binary, walks files natively with a compiled `.gitignore` engine (the same approach Codex CLI uses, so no binary is required), treats `git ls-files` as an optimization rather than a requirement, and degrades regex to an explicit literal-text search with a message that says repeating the call will not change the result
- fix(gateway): bound repeated tool calls hard — a lifetime cap of 10 per exact call per turn that interventions never reset, plus quarantine of any call that returns the identical error twice, with the steering message naming the actual error instead of "you already have that result"; together these terminate the interleaved-repeat loops the round-streak and per-turn counters could not
- feat(gateway): persist sub-agent transcripts — a sub-agent that fails, times out, or is cancelled now writes its partial content, ordered segments, and executed tool calls to a new `sub_agent_history` table (the parent message keeps a light stub), so a reloaded chat renders the turn up to where it stopped instead of a bare error stub
- fix(gateway): deliver the turn-`done` SSE event to mid-run resume subscribers — the per-session sequence counter is now cleared only after the done event is sequenced, so a client reconnecting mid-turn (snapshot seq >= 1) actually receives it and the stream closes instead of hanging on "loading"
- fix(gateway): record turn-ending errors (rate limits, quota, transport failures) at their live transcript position so a reload keeps the red marker where the turn stopped
- fix(web): render sub-agent tool calls on reload from the persisted tool data, and append a turn-ending gateway error to the in-flight message inline instead of spawning a second bubble
- fix(desktop): port the search fixes to the desktop node's own search implementation — same native ignore-aware walker, root validation, and fallback degradation, so remote/desktop projects do not hit the old dead-end either

## [v0.1.722](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.722) — 2026-08-15
- fix(web): align the debug panel scrollbar with the content center — the trajectory and SSE debug panels no longer use the virtualizer, whose fixed `estimateSize` for non-rendered rows made `getTotalSize()` drift so the native scrollbar thumb lost the content center; rendering all rows in normal flow makes the scrollbar reflect the true content height exactly, with auto-scroll-to-bottom preserved via `scrollTop = scrollHeight`

## [v0.1.721](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.721) — 2026-08-15
- fix(chat): trajectory view replaces only the chat transcript, keeping the composer in place
- feat(debug): trajectory panel live-streaming auto-scroll (stick-to-bottom with user-scroll detach), opens at the newest step, and scrollbar row estimates
- fix(debug): accurate collapsed row height for the SSE debug panel virtualizer
- fix(session-selector): project menu opens at the cursor on right-click / touch long-press
- feat(settings): add the Nodes tab trigger

## [v0.1.720](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.720) — 2026-08-15
- feat(chat): conversation minimap with 1:1 line mapping, fixed pitch, and a content-band indicator
- fix(useChat): trajectory mode replaces the entire chat and streaming stays consistent
- feat(gateway): `OMNIROUTE_MAX_MODELS` env override for the model-picker cap

## [v0.1.719](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.719) — 2026-08-15
- fix(chat): restore access to the Trajectory debug panel from inside a chat — the desktop developer sidebar footer now has a Trajectory button (Bug icon) that toggles the trajectory panel for any active session, and the mobile toolbar's debug button now appears for any developer chat (previously only project chats) with its tooltip renamed to "Trajectory", so the trajectory view is reachable again on both desktop and mobile after the last release dropped the toolbar entry point

## [v0.1.718](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.718) — 2026-08-15
- feat(debug): add a trajectory debug panel alongside the existing SSE view — the developer-mode debug drawer now has Trajectory and SSE tabs, where Trajectory reconstructs the agent's model trajectory (provider/model/mode, direction/feedback, files) from the live chat and lets you scrub through it; a small `trajectory-builder` turns raw chat events into the ordered trajectory the panel renders
- feat(settings): replace the debug toggle in the developer sidebar with a Settings button that opens the Settings view directly, so the full settings page is one click away from a project instead of being buried in the project menu
- fix(settings): make the settings search box actually find results across pages — searching now auto-jumps to the first tab whose content matches the query (and tabs that never filter stay reachable so they can't hijack an active search); the provider-accounts card was also moved out of the general tab into the API tab so it renders as a real section there
- perf(conversation): rewrite the conversation minimap to mirror real transcript lines instead of arbitrary character-count chunks — preview lines are now wrapped at the same column width as the prose and laid out at the transcript's real line-height pitch, so each rail line maps 1:1 to an actual line and already-painted lines hold still while a streaming turn grows instead of re-splitting on every chunk
- feat(ui): replace the no-op tooltip shim with a real dependency-free tooltip (portal + fixed positioning + hover/focus triggers) that keeps the shadcn/radix component API, so tooltips actually show across the app without pulling in the Radix ref-composition path that tripped the React 19 update-depth loop
- feat(node-permissions): add an `agent` capability and gate agent-execution provider ops behind it — `start-session`, `send-turn`, and `stop-session` (the session lifecycle ops proxied by `RemoteCliProvider`) now require the node to have the "Agent" capability granted, otherwise the call is denied outright instead of being proxied to an unconfigured node; auth/listing ops stay ungated
- fix(gateway): make `nodes.update-permissions` accept `nodeId`/`grants` at the message top level or nested in `payload` — the web "Nodes & Permissions" settings tab sent them at the top level while the handler only read `payload`, so saving permissions on a node returned BAD_REQUEST `"nodes.update-permissions requires nodeId and grants"` and the settings could never be saved; the sender now nests them in `payload` and the handler accepts both shapes
- fix(project-panel): convert the git auto-fetch mode `<select>` to the app's styled Select component in both the project header and footer so it matches the rest of the chrome
- fix(chat): offset the context-usage indicator to the left of the minimap scrollbar on desktop so it isn't hidden underneath it

## [v0.1.717](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.717) — 2026-08-15
- fix(gateway): stop editing or resending a user message from silently eating the assistant answers around it — `restart-from` resolved the target against the in-memory history but deleted from the `messages` table, two lists that drift apart (hydration drops system notices, a live turn pushes one entry per tool round, a cancelled turn can persist a row that was never pushed), so an edit either deleted a preceding answer or failed to delete the edited row and left a duplicate; target resolution and deletion now both run on the persisted rows the client's ids actually come from, and the in-memory history is re-hydrated from what survived instead of index-sliced

## [v0.1.716](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.716) — 2026-08-15
- fix(web): stop the conversation from snapping back to the bottom right after a minimap scrub — the minimap moves the container by writing `scrollTop`, which the wheel/touch handlers never see, so the scroll handler re-armed stick-to-bottom and the 500ms bottom-sync poll dragged the view back to the end; a scrub now detaches exactly like scrolling by hand, and drops a stale scroll anchor instead of letting the next reflow pull the view back to where the scrub started

## [v0.1.715](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.715) — 2026-08-15
- feat(gateway): node capability permission model — every node that says hello is persisted with a deny-all grant map (terminal, filesystem, screen, voice, browser, camera, network), enforced at the WebSocket route boundary, with denials written to the consent log and `nodes.list` / `nodes.get` / `nodes.update-permissions` control messages to inspect and change grants
- feat(web): "Nodes & Permissions" settings tab plus an onboarding gate that surfaces newly seen nodes so their capabilities can be granted deliberately instead of implicitly
- feat(gateway): Windows VM sandbox (`windows.sandbox.start` / `windows.sandbox.stop`) built on `dockurr/windows`, with an RDP + web-viewer endpoint, KVM acceleration, persistent disk under `$JAIT_WINDOWS_SANDBOX_STORAGE`, and docker/compose files for standalone testing
- feat(gateway): Linux desktop sandbox (`linux.desktop.sandbox.start` / `linux.desktop.sandbox.stop`) and an `os-control` layer with Windows (SSH-driven) and Linux desktop drivers behind a shared resolver, so `os.*` screenshot/click/type/exec tools run against a sandboxed desktop
- feat(gateway): Codex-style context compaction — history now stays verbatim until usage crosses 85% of the model window and then summarizes once, replacing the tiered tool-result crushing that kept erasing file contents the model had just read
- feat(gateway): serve the real provider/model list to the jobs UI (including expanded jait-backend models) instead of a hardcoded OpenAI/Ollama stub, and let jobs carry a description
- fix(web): require every question in a user-questions prompt to be answered before submit, so mobile-web sends the complete answer map, and keep the submit row pinned while the prompt scrolls
- test(gateway): cover node permissions, the sandbox manager, and the os-control resolver; make the Ollama e2e suite opt-in via `OLLAMA_E2E=1` so it stops failing on machines that cannot load the 26B model

## [v0.1.714](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.714) — 2026-08-15
- feat(web): polish the conversation minimap scroll bar — right-aligned user-turn preview lines, centered viewport indicator, reactive scroll-container ref
- fix(gateway): replace the bare `require()` in screenshot-tools with top-level `node:fs` / `node:path` imports for ESM

## [v0.1.713](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.713) — 2026-08-14
- feat(gateway): stop the agent loop from stacking a fresh "keep going" reminder every 4 rounds — one live copy now replaces the previous one and re-injects the session's todo list, so the goal survives context compaction instead of being thrown away with the plan-creating tool result
- feat(gateway): detect investigation-without-progress (rounds that only read/search and complete no plan step) — re-anchor the model on the goal after 12 such rounds, and withhold tools for one round after 24 so the model has to answer instead of circling forever
- feat(gateway): drop superseded file reads from history before any lossy compaction, so duplicate content stops being the cause of the compaction that forces the next re-read; run the recoverable tool-result compaction before the destructive active-turn collapse, and make the collapse budget-driven so it only removes as many oldest rounds as needed
- feat(gateway): raise the active-turn keep window from 3 to 8 rounds so recently read file contents stay readable instead of being collapsed into summaries that force re-reads
- feat(web): upgrade the conversation minimap from one bar per message to a VSCode/Rider-style content preview — one thin line per text line, blue for user turns, muted for agent turns, derived from the virtualizer's measurement cache so the full history stays on the rail while scrolling; memoize the preview lines and cache per-message line shapes so streaming re-splits only the message that changed

## [v0.1.711](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.711) — 2026-08-13
- fix(web): show editor mode as a read-only status glyph beside each project instead of a toggle button, so the icon tells the user whether editor mode is active; the sidebar editor button remains the activation control
- fix(web): route chat archiving through the confirmation dialog so it always asks before archiving
- fix(web): use explicit red styling for archive/remove actions so they no longer look grayed out in dark mode
- fix(web): bound the mobile provider-model dialog and patch-notes tooltip to the viewport so they no longer overflow the screen

## [v0.1.710](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.710) — 2026-08-13
- feat(web): add a "Sign in to GitHub" action to the pull-requests authentication error so a missing GitHub credential can be fixed from within Jait; it opens the forge setup dialog pre-targeted at the selected repository
- feat(web): keep project action menus visible on desktop without hovering, and add a per-project editor-mode indicator (with toggle) left of the menu that opens the editor for the active project or switches to that project first
- fix(web): stop the project settings dialog from clipping the left focus ring on its inputs by reserving left padding inside the scroll area
- fix(web): keep the in-memory project's sessions when a project PATCH response omits them, so the chat list no longer appears empty until a reload
- fix(gateway): read gateway-owned absolute files (such as installed skills) locally even while a project is remote, avoiding bogus Windows-mangled paths on remote nodes

## [v0.1.709](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.709) — 2026-08-12
- feat(web): add a built-in Light Plus Monaco theme so light mode uses the real VS Code light-plus scopes instead of the plain `vs` fallback; load both Dark Plus and Light Plus into the Shiki highlighter and register them with Monaco, with light palette overrides that match the app shell, and drop the hand-written dark-plus fallback rules in favour of the live bundled theme scopes
- feat(web): persist project panel/tree widths per-project (previously a single global localStorage value); sizes are reported only on drag end and merged with the current tree/editor visibility so a size-only update never drops them
- fix(web): reset tree/editor visibility to the defaults when switching projects so the previous project's layout does not leak into the next while its saved layout is still loading
- fix(web): respect a saved desktop project layout as-is, so an explicitly fully-collapsed layout stays collapsed instead of forcing the editor open
- fix(web): show the project button in the developer sidebar as soon as a project id is active, even before the project object finishes loading

## [v0.1.708](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.708) — 2026-08-11
- fix(desktop): stop injecting the unstable prerelease `features.code_mode` configuration that current stable Codex rejects at startup, which broke Jait-orchestrated Codex sessions on Windows before any prompt could be sent (`f3631cfb`)

## [v0.1.707](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.707) — 2026-08-11
- fix(web): hide the header's overflow "…" menu entirely when no nav items have overflowed, so an empty 3-dot menu never appears (`c24913db`)

## [v0.1.706](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.706) — 2026-08-11
- feat(gateway): add `jait update` command to install and restart the latest gateway (or a specific version) (`b676931f`)
- fix(web): move the header's progressive overflow menu to the right of the visible items so collapsed entries disappear toward the "…" control, align the dropdown right, and reserve trigger width while resizing (`d2bf4338`)

## [v0.1.705](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.705) — 2026-08-11
- fix(web): keep chat transcript hooks unconditional so the empty-to-loaded render cannot crash with React error #310; enforce the Rules of Hooks in the standard lint/CI path (`8a97559b`)

## [v0.1.704](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.704) — 2026-08-11
- feat(projects): nest projects in folders with instructions, descriptions, colours, and optional repository assignments (`f0d989f6`)
- feat(gateway): add OmniRoute as a configurable Jait LLM backend with model discovery and connection testing (`0e6ba270`)
- feat(persistence): bound stored context and tool-call payloads, suppress noisy streaming activity from session search, add opt-in incremental retention, and keep startup migrations fast on multi-gigabyte databases (`b50af04e`)
- feat(search): rank bounded project/code-search results across gateway, remote nodes, and desktop while enforcing literal argv execution, ownership checks, ignore rules, output caps, and safe fallbacks (`b50af04e`)
- feat(pull requests): add conflict inspection and resolution workflows, harden Git/path handling, and bind every GitHub operation to the authenticated user's encrypted token instead of shared gateway credentials (`b50af04e`)
- fix(agent + chat): preserve reasoning effort through threads and providers, improve cancellation/background continuation, tighten tool-loop persistence, and stabilize message editing, mobile project controls, and provider selection (`b50af04e`)
- test: isolate gateway and E2E databases from live Jait data, add fail-then-pass authorization/search regressions, and benchmark migrations against large database copies (`b50af04e`)
- fix(gateway): keep the provider-account test double compatible with the provider type contract (`69a7581c`)

## [v0.1.703](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.703) — 2026-08-10
- fix(web): persist per-project manager provider, refresh thread on WS reconnect, markdown reasoning (`f0fd4b3f`)
- fix(gateway): reject quarantined tool calls and repeated reasoning without ending the turn (`75c7c01e`)

## [v0.1.702](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.702) — 2026-08-10
- feat: real MCP SDK bridge, large-repo fast worktrees, session-scoped streams (`c1006dad`)

## [v0.1.701](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.701) — 2026-08-10
- test(e2e): isolate dev stack and stabilize flaky specs (`099ecfd7`)
- fix(gateway): one-round quarantine of repeated tools after duplicate-call nudges (`8fc8d398`)
- fix(web): clickable paths in reasoning, secret tool-card, preview routing, ws env (`92f262db`)
- feat(web): surface ACP provider version, distribution and description in settings (`ea1bde5f`)
- feat(gateway): registry-driven ACP provider catalog with first-use installs (`2a572eef`)
- test(gateway): make streaming cadence assertion deterministic (`e3e29fcd`)

## [v0.1.700](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.700) — 2026-08-09
- fix: stabilize chat startup and session streaming (`10077c8e`)

## [v0.1.699](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.699) — 2026-08-09
- fix(gateway): compact completed active-turn work to prevent context-driven tool loops (`a8e672d8`)

## [v0.1.698](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.698) — 2026-08-09
- feat: improve provider reasoning and chat continuity (`5e0847e0`)

## [v0.1.697](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.697) — 2026-08-08
- feat: Telegram channel assistant through the OpenClaw extension (#233) (`5d53ff06`)
- feat: move chats between projects from the sidebar context menu (#235) (`0b6e4281`)
- feat(web): central, customizable keyboard shortcut system (#234) (`1d283488`)

## [v0.1.696](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.696) — 2026-08-08
- fix(gateway): gateway projects now self-heal stale repository device assignments before Manager provider scoping, and remote node registration no longer claims repositories whose paths already exist on the gateway; selecting the Jait repo therefore shows its gateway provider accounts instead of incorrectly limiting Manager to Jait.

## [v0.1.695](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.695) — 2026-08-08
- fix(web): developer and Manager modes now keep independent provider/model selections; switching modes no longer replaces the chat's developer provider with Jait, and Manager's picker includes provider accounts advertised by the selected repositories' nodes.
- fix(web): the conversation loading skeleton again spans the full viewport with alternating realistic turns, beginning and ending with user-message placeholders instead of collapsing to a three-turn block at the bottom.

## [v0.1.694](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.694) — 2026-08-08
- fix(web): Manager thread composers now preserve the explicitly selected matching repository when duplicate records share a path across different devices, so the provider/model picker remains scoped to the selected repo node and shows that node's provider accounts instead of falling back to Jait only.
- feat(web): Manager mode now exposes the global model selector in the app header, while session performance aggregation is deferred until the context details dialog opens to avoid scanning long conversations during ordinary rendering.
- fix(gateway): chat snapshots no longer touch multi-megabyte context-flow blobs; lightweight sidecar metadata preserves context/memory badges, stored traces are capped at 512 KB even after metrics are attached, and latest-assistant updates avoid loading full histories.
- feat(gateway + web): queued chat messages can be held/locked; a held head item blocks both client and server auto-drain until the user explicitly unlocks it.
- fix(gateway): agent-loop safety now includes a 64-round default backstop, a 200-round absolute ceiling, per-round duplicate collapse, a 64-call round cap, and recurring-call detection across non-consecutive rounds.
- fix(web): tool, approval, and nested-agent stream events flush pending paced text synchronously, preserving order without stalling the SSE reader behind long prose.
- fix(mobile): Android now requests notification permission at launch and microphone permission before voice capture through a native Capacitor bridge, with `RECORD_AUDIO` declared in the manifest.

## [v0.1.693](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.693) — 2026-08-08
- fix(web): the chat loading skeleton now reads as a single exchange — one user prompt, one agent reply, then the user's latest prompt — instead of a run of assistant turns ending in two user messages back-to-back, so the placeholder mirrors a real scrolled-to-end chat.
- fix(web): swarm-mode live streaming no longer stalls — the direct-POST SSE reader loop previously awaited the text pacer before each tool event, so the (long) swarm `mode_notice` text blocked the loop and the coordinator's tool card + specialist prose didn't render until a reload. Tool events now call `textPacer.flushNow()`, which drains pending text synchronously so tool/sub-agent content commits immediately without blocking the loop on rAF/deadline timers.
- feat(web): the context-window indicator's detail dialog now also surfaces session-level performance metrics (completion/prompt tokens, tokens-per-second, text written, total duration) aggregated lazily from already-persisted per-message metrics.
- fix(web): on mobile the floating edit composer now stays pinned just above the on-screen keyboard (tracked via the visual viewport) and the message being edited is scrolled into view, so it isn't pushed out of the viewport when the keyboard opens.
- feat(web): a sub-agent's delegation prompt is now a sticky header pinned to the top of its inline chat, collapsed to a single truncating line with a "Show more" toggle, so it stays in view while scrolling the run's history.
- fix(web): agent tool calls now collapse into a wrapper for all providers (including the Jait loop), not just non-Jait providers, so multi-tool turns render consistently.
- fix(web): the merged in-composer approval row (e.g. the terminal/`execute` tool needing consent) no longer wraps onto a second line on narrow/mobile screens — the row is now `flex-nowrap` with the summary truncating instead of wrapping, so the tool icon, name, preview and Approve/Reject stay on a single line.
- fix(web): the tiny "copy chat id" icon button no longer gets blown up to 40px wide by the global mobile `button[aria-label]` min-width rule — it now overrides `min-width: 0` so it hugs the icon without dead space beside the project label.

## [v0.1.687](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.687) — 2026-08-07
- fix(web): lazy-loaded history no longer snaps to the top — scrolling up to paginate now restores your exact viewport position. The old restore ran a single `requestAnimationFrame` after `onLoadMore`, but that fetch is async, so the list hadn't grown by the time it measured; the correction was always `+= 0` and the batch then landed with `scrollTop` untouched. The list is now scroll-anchored by picking the first item still on screen and preserving its offset through the reflow (via `pickScrollAnchor` / `scrollAnchorDelta`), so prepending older messages keeps you exactly where you were.
- fix(web): scroll position no longer flickers while a streaming sub-agent is open — a single scroll-anchor primitive now guards both the lazy-load path and the live streaming path. Anchoring the first on-screen item (with a sub-pixel epsilon so a scroll write isn't emitted for jitter that would itself look like flicker) keeps the viewport pinned during streaming even when a tool/sub-agent card is streaming alongside the main turn.
- feat(web): the chat loading skeleton now fills the full viewport height and mirrors real conversation proportions — ten bottom-anchored turns (user prompts 1–2 lines in the narrow right-aligned bubble, assistant replies 3–6 full-width lines with an avatar), ending on an assistant turn against the composer, so it reads as a real scrolled-to-end chat rather than a generic list and reflows naturally when messages arrive.
- fix(web): re-entering a chat that this tab is already streaming directly no longer opens a second resume consumer — both consumers were appending token chunks into the same turn and rendering duplicated/interleaved text that existed only on screen. The direct stream now hands off to a resume stream when it ends.
- fix(gateway): reconnect snapshots no longer report every in-flight tool call as already-succeeded — an explicit `running` status is set on `accumulateToolStart` and cleared on result, so a long-running sub-agent card comes back as running instead of looking finished and frozen.
- fix(gateway): leaving a chat mid-run and returning no longer leaves a stuck, child-less duplicate tool card — the live accumulator already replays the in-flight turn's nested sub-agent calls (which the raw LLM `tool_calls` cannot carry), so pending rounds are no longer also emitted as their own bubbles.
- feat(gateway): delegated threads now render inline as real sub-agent turns — a thread started from a chat forwards its provider events (tokens, thinking, tool start/output/result) as `NestedAgentEvent`s keyed by thread id on the calling turn, so each thread gets its own card (making `create_many` work without interleaving), instead of only living behind the threads UI. Detached threads still run behind the threads UI as before.
- fix(gateway): streamed tool-call deltas no longer collapse into one garbage call when a compatible backend omits the OpenAI `index` field — slots are now resolved by unique tool-call id (falling back to index), instead of defaulting every fragment to slot 0 and concatenating names like "searchweb_fetchfile_read" with unparseable args.
- feat(gateway): irreversible shell commands now always re-ask for consent regardless of accumulated trust or approve-all sessions. Since consent is granted per tool, a single `terminal.run` approval could previously authorize `git stash`, `git checkout --`, `git reset --hard`, `git clean -f`, `git rm`, force-push, `rm -rf`, `pkill`/`killall`, or `mkfs`/`dd` — commands that destroy uncommitted work or kill processes by pattern. These are classified by `classifyIrreversibleCommand` and surfaced as a high-risk, "dangerous" consent prompt. Ordinary outward-facing commands like `git push`/deploy are deliberately excluded.
- feat(gateway): sub-agents no longer expose a round cap at all — the `maxRounds` parameter was removed from the `agent`/`agent.spawn` tools, since a cap truncates a specialist mid-task and its partial work then gets reported back as if finished. Specialists run until done or until a behavioral guard (duplicate-call detection) stops them; the swarm/role prompts were updated to match.

## [v0.1.686](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.686) — 2026-08-06
- feat(gateway + web): sub-agents now render as real chat turns instead of a flat log
  - gateway: the `agent`/`agent.spawn` tools emit a sub-agent's live work (its reasoning, its own assistant prose, and every tool it runs) as `NestedAgentEvent`s that are stamped with the owning tool call and forwarded onto the parent turn's event stream, wired through a new `onNestedEvent` tool-context callback. A new `thinking` output channel keeps reasoning separate from output so the UI can render it as a proper thinking block.
  - web: extracted a shared `AssistantBody` renderer (thinking block + tool cards + markdown) used by both normal chat messages and sub-agent tool cards. A sub-agent now renders with the standard tool-call card header, a one-line ellipsed delegated description with a "Show more" toggle, a borderless inner body, and its work ordered as it actually ran — multiple interleaved thinking blocks and tool calls — via new `childSegments` captured from the live event stream (with a best-effort fallback for historical messages).

## [v0.1.685](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.685) — 2026-08-06
- feat(gateway): real duplicate tool-call loop detection in the agent loop — if the model emits the exact same tool call(s) (same name + args) for `MAX_DUPLICATE_CALL_STREAK` (3) consecutive rounds, the loop now nudges the model to break out (up to `MAX_DUPLICATE_CALL_INTERVENTIONS` (2) times) and, if the nudge is ignored, ends the turn with an explanatory stop message instead of looping forever. This is the actual backstop for the repeated-call failure mode; the previous comments/prompts referenced "loop detectors" that didn't exist.
- feat(gateway): swarm mode now forces delegation — the coordinator is nudged to hand off work to a specialist once it has made `SWARM_MAX_UNDELEGATED_READS` (6) direct read/search-style calls without ever calling the agent tool, since the orchestration allowlist blocks mutating tools but not reads (so a coordinator could previously stay "compliant" while never delegating).

## [v0.1.684](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.684) — 2026-08-06
- feat(gateway): Swarm mode is now hard-enforced — the coordinator is restricted to a fixed set of orchestration tools (read, search, web, todo, jait, agent, agent.spawn, agent.message, thread.control, etc.); any attempt to use an implementation tool (edit, execute, terminal.run, browser.*, cron.add, ...) is blocked at the loop level and returned as an error telling it to delegate to a specialist sub-agent via the `agent` tool instead of merely being instructed to.
- feat(gateway): Swarm mode picks from named specialist teams (Developer, Research, Content, Security, Ops) instead of one flat roster, and can invent a new named team on the spot when none fit — both the full swarm system prompt and the per-provider mode block now render from a shared `SWARM_TEAMS` registry.
- fix(web): per-chat provider/model selection no longer resets to the project default when switching projects or chats — a chat's own saved `chat.cliModels`/`chat.provider` selection is now merged over (and takes priority over) the shared project-level cache, and the eager project-cache value used for instant switch feedback no longer gets written back to the server and clobbering the real per-chat selection.
- fix(web): mobile chat scroll no longer flickers when scrolling up during a streaming message — a touch drag in the "reveal earlier content" direction now detaches from the bottom immediately (mirroring the existing wheel behavior), instead of waiting on a scroll-event heuristic that missed native momentum scrolling after the finger lifts.
- fix(web): the merged consent/approve row shown above the chat composer no longer overflows on narrow mobile widths — added `flex-wrap` (matching the sibling compact action card), right-aligned the button group, and collapsed the "Approve all" button to icon-only below the `sm` breakpoint.

## [v0.1.680](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.680) — 2026-08-06
- feat(gateway + web): voice assistant gets full Jait tool access
  - The Realtime voice assistant now exposes the full tool registry (minus external/MCP tools) to the model and routes calls through the consent-aware executor, so it can read files, run commands, search memory, and more — gated by the same consent rules as the main agent (the voice-assistant consent bypass was removed).
  - Defaults moved to the newer `gpt-realtime-2.1` model and `semantic_vad` turn detection.
- feat(web): voice overlay shows the active project title
- feat(web): sub-agent delegated prompt gets a "Show more" toggle
- fix(gateway): sub-agents no longer hit a hard 8-round cap by default
  - Sub-agents now run until done or until a behavioral guard (tool-loop / duplicate / unproductive detection) stops them, matching the main agent loop; a positive `maxRounds` still acts as a hard backstop.

## [v0.1.679](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.679) — 2026-08-06
- feat(web): render swarm specialists as flat normal-chat rows with inline work

## [v0.1.678](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.678) — 2026-08-06
- feat(web): git-diff indicator self-fetches status & only shows for repo-backed projects
  - The project-chat git-diff pill now runs `git status` itself (refreshed every 15s) instead of waiting for the composer's enriched file list, so insertions/deletions appear as soon as there are changes.
  - It is only rendered when the active project has a repository assigned (`getProjectRepositoryId`), so loose folders without a repo no longer show an empty/`0` pill even if a `.git` is present.
- feat(web): session chat icon reflects the provider, not the model
  - The per-chat provider badge in the session/project list now uses the same icon as the provider/model selector, so e.g. a Jait chat running a deepseek model shows the Jait logo rather than DeepSeek. `providerIconFor`/`providerLabelFor` are now exported from the selector for reuse.

## [v0.1.677](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.677) — 2026-08-06
- fix(gateway): never re-send a queued chat message after a WebSocket drop
  - When a message was queued server-side but the client delivered it directly via `POST /api/chat` while the WebSocket was down, the end-of-turn drain (or a stale client re-push after reconnect) could re-send it — the "already sent but still queued" duplicate. The direct send now removes the matching queued entry and tracks its id as consumed, so the drain filters re-introductions and the message is sent exactly once.

## [v0.1.676](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.676) — 2026-08-06
- feat(gateway + web): CLI provider turns now capture estimated metrics in the LLM context-flow trace
  - Codex / Claude Code / Pi turns previously produced a context-flow with no numbers, so "View LLM context" opened to just round headers. Now, once each turn completes (never during streaming), Jait estimates prompt tokens from the setup messages actually sent and completion tokens from the response + tool calls, derives latency and tokens/sec from real timing, and estimates a context-window breakdown. Metrics are persisted with the message and lazy-loaded on demand.
  - CLI turns now also emit a `context_usage` event, so the context-window indicator shows in the chat region for CLI providers too.
  - Historical flows persisted without metrics are enriched lazily (tokens + context; latency is unavailable retroactively) when the trace dialog is opened — no load-time cost.
  - The trace dialog renders "—" for latency instead of a misleading "0ms" when no timing data exists.
- feat(web): git-diff indicator in project chats
  - A small up/down diff pill (insertions/deletions) now sits in the top-left of a project chat, mirroring the context-window indicator on the top-right. Clicking it opens the project editor with the source-control (Git) tab focused.
  - The context-window and git indicators shrink on mobile so they don't get in the way.
- feat(web): move the context-window indicator from the app header into the chat region (top-right)
- feat(gateway): task-appropriate swarm specialists + sub-agent communicative acts
  - Swarm mode assembles a small task-specific specialist lineup (Research / Implementation / Testing / Validation) and delegates each concurrently via the `agent` tool, sequencing dependent roles; sub-agent prompts and results render as markdown.
  - Sub-agents tag final answers with a FIPA-ACL performative (`[INFORM]` / `[PROPOSE]` / `[REFUSE]` / `[FAILURE]` / `[QUERY]` / `[AGREE]`) so a refused/failed/querying sub-agent is treated as unresolved instead of a silent success.
  - Fail fast with an actionable message when a Claude Code CLI model alias leaks into HTTP-based swarm/sub-agent delegation.
- feat(gateway + web): per-chat provider/model persistence
  - Each chat remembers its own last-picked provider/model/reasoning-effort (`chat.provider` UI-state key, persisted onto the session row via `PATCH /api/sessions`), and the session/project list shows a provider icon per chat without subscribing to live session state.
- feat(web): conversation scroll detachment
  - Once the user scrolls up away from the bottom, the chat stops following newly streamed content until they scroll back down to the bottom edge.
- feat(web): consent queue cleanup
  - Single-row pending-request summary in the merged composer surface and neutral risk/level badges.
- fix(gateway): reconnect snapshots keep real tool-call elapsed time
  - Tool-call start times are tracked live so a reload mid-tool-call no longer resets the elapsed-time display to ~0ms even after the tool ran for minutes.
- fix(gateway): cap read-tool output by bytes
  - A single read is capped at 50KB in addition to the line cap, so huge files can't silently balloon conversation context.

## [v0.1.675](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.675) — 2026-08-05
- feat(gateway + web): task-appropriate swarm specialists + markdown sub-agent output (`9924415c`)
  - Swarm prompts (live `getSwarmModeInstructions` and legacy `SYSTEM_PROMPT_SWARM`) now deploy a small curated specialist roster — Research, Implementation, Testing, and Validation — tailored to the specific task rather than a fixed full developer team. The coordinator states the chosen lineup and why, then delegates each specialist concurrently via the `agent` tool, sequencing dependent roles (e.g. Implementation first, then Testing + Validation against its output).
  - Sub-agent and tool results now render as markdown via `MessageResponse` instead of plain pre-wrapped text, with the delegated prompt collapsed to a single hover-revealed line.
- feat(calendar): month-grid view + copyable OAuth redirect URI (`6ac03a7c`)
  - Calendar page gains a List/Month view toggle with a navigable month grid (prev/next month, Today) that fetches events scoped to the viewed month.
  - Settings now surfaces the exact authorized redirect URI with a copy button and a link to the Google Cloud OAuth credentials console; the `config` and `connect` endpoints return the `redirectUri` so the UI can display it.

## [v0.1.674](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.674) — 2026-08-05
- feat(web): neutralize sub-agent cards + simplify consent UI (`57de617a`)
  - Removed the purple gradient "workspace" cards from swarm/sub-agent tool-call cards. The delegated prompt now renders inside a neutral bordered "Delegated task" panel (instead of a bare, un-bordered chat bubble) so it reads as contained within the sub-agent; the performative badge (Declined / Failed / Proposed options / etc.) moved up into the compact metadata line next to rounds / tools / duration.
  - Consent `RiskBadge` / `ConsentLevelBadge` changed from colored filled pills to neutral muted text with a small colored status dot.
  - Consent queue header dropped the profile / configured-tools policy line for a cleaner single-line pending-count.

## [v0.1.673](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.673) — 2026-08-05
- feat(gateway + web): agent-to-agent communicative acts + swarm delegation rework (`546188e3`)
  - Sub-agents now tag their final answer with a FIPA-ACL-inspired performative — `[INFORM]`, `[PROPOSE]`, `[REFUSE]`, `[FAILURE]`, `[QUERY]`, or `[AGREE]` — which the parent parses so a refused/failed/querying sub-agent is treated as `ok:false` (unresolved) instead of a silent success.
  - Swarm mode reworked: the coordinator now recommends a tailored specialist lineup, then delegates one `agent` tool call per specialist (run concurrently as visible sub-agents) instead of forcing a `thread.control create_many` first call; prompts updated.
  - Sub-agent cards restyled as a two-line exchange: the delegation prompt renders as a muted chat bubble (matching Jait's own user-message bubble) and the specialist's reply as plain flowing text, with a performative badge (Declined / Failed / Proposed options / etc.) in the card header.
  - Thread-list activity now pairs `tool.start`/`tool.result` into `ToolCallCard` entries and polls while the swarm thread is active.

## [v0.1.672](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.672) — 2026-08-05
- fix(gateway): fall back to ACP tool kind for tool names — community ACP wrappers (pi-acp, cursor-agent-acp, deepagents-acp) often skip `title` on `tool_call` updates, so names fell back to an opaque toolCallId; now prefer `kind` (`execute`/`fetch`/`delete`/etc.) before the ID, and add tool-card meta for the new kinds (`a489c534`)
- feat(gateway + web): general changelog for the Settings page — `/api/update/changelog` now accepts a `limit` param returning the N most-recent releases (ignoring `from`), so the Settings changelog page shows recent notes even when already on the latest version, with a current/latest badge (`486ca04e`)
- feat(gateway): raise read tool line cap to 6000 — whole files fit in a single read by default; only pass `startLine`/`endLine` for larger files, with agent-mode prompts updated to match (`10d4745e`)

## [v0.1.671](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.671) — 2026-08-04
- fix(web): refine chat loading skeleton to match real message styling — transparent text-only assistant turns and right-aligned primary-tinted user bubbles instead of generic chat-bubble placeholders (`e0fe97c4`)

## [v0.1.670](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.670) — 2026-08-04
- feat(gateway): surface background-terminal command completions as a visible gray system-notice line in the chat (with terminal id + exit code), persisted across reloads, instead of hiding them entirely
- fix(gateway + web): make hidden system-notification (background command) turns stream live to the client — broadcast `message.started` for injected turns and reset the resume-stream seq baseline on each snapshot — so the chat no longer freezes until a manual reload
- fix(web): load chat history behind a skeleton and wait for the server snapshot to be evaluated and merged before rendering (no stale-cache-then-update flash), replacing the loading spinner with a skeleton
- feat(gateway): forward ACP provider reasoning (`agent_thought_chunk`) as a collapsible "Thinking" block in the live stream

## [v0.1.669](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.669) — 2026-08-04
- feat(gateway): pi-style agent loop — execute independent tool calls in parallel by default (explicit opt-out for stateful/ordering-sensitive tools) and persist thinking across rounds for reasoning continuity, so tasks finish in fewer, batched round-trips

## [v0.1.668](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.668) — 2026-08-04
- fix(web): remove duplicated settings link in header nav overflow menu (`59971db5`)

## [v0.1.667](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.667) — 2026-08-04
- feat(gateway): add patch notes to the version-up flow — new `/api/update/changelog` endpoint (GitHub commit diffs) plus a dedicated Settings "Changelog" page and a hover tooltip on the update button showing what's new in the target version
- docs: require regenerating `CHANGELOG.md` from git history on every version up

## [v0.1.666](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.666) — 2026-08-04
- feat: swarm sub-agent cards in chat, pretext height utility, agent-loop cleanup (`16b27adf`)

## [v0.1.665](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.665) — 2026-08-04
- feat: session unread indicator, official Pi logo, nav + tool card polish (`36f84620`)

## [v0.1.664](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.664) — 2026-08-04
- feat: widen chat surface, harden search truncation, authenticated consent WS, tool display names (`57ff061b`)

## [v0.1.663](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.663) — 2026-08-04
- feat(gateway): detect narrow-range read thrashing in agent loop, + read line numbers in UI (`8e5ae1aa`)

## [v0.1.662](https://github.com/Widev-e-U/Jait/releases/tag/v0.1.662) — 2026-08-04
- feat(web): add brand icons for ACP providers (Cursor, Pi, Gemini, DeepAgents) (`1dd6aca0`)
