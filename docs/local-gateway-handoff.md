# Local gateway switch trial

Open [Jait](http://127.0.0.1:18328/) (or `http://localhost:18328/`) on the gateway host. Use a separate browser profile if another Jait installation uses the same hostname, because cookies are shared across ports. The trial account and recovery key are in `.jait/artifacts/gateway-handoff-state/access.json` on that host. Keep this file private.

Finish running work before switching. In the top bar, choose **Gateway** (or the server icon on mobile) and open **Choose Rust or TypeScript**. Enter the recovery key on `/_jait/gateway` and choose a gateway. Wait for confirmation, then select **Open Jait** or reload the original tab. Bookmark `/_jait/gateway` so you can return to TypeScript even if Rust cannot render a page. An import or Rust startup failure triggers a TypeScript restart. If a process cannot stop, the controller refuses to start another writer. It never restores an old backup over newer work automatically.

The trial uses a single SQLite file for both processes, `.jait/artifacts/gateway-handoff-state/gateway.sqlite`. It contains a separate account and project chat. It does not open the production database, copy credentials, or connect to existing provider accounts. Each switch to Rust creates another private backup in this directory. Monitor disk use.

The controller runs a single HTTP/WebSocket front on port `18328` (`scripts/gateway-front.mjs`) in front of the active TypeScript or Rust child on `127.0.0.1:18326`. Every request to `/_jait/gateway` is handled directly by the controller (with cookies and authorization headers stripped) and never reaches the child gateway, so recovery remains reachable even while the child is stopped or broken. The loopback-only recovery port `127.0.0.1:18325` remains available locally as a fallback.

The trial runs as a transient user service. After a reboot, run `bash .jait/artifacts/start-handoff.sh` from the checkout while the prepared build and Rust snapshot are retained. The service starts with TypeScript. If the controller itself stops responding, inspect `systemctl --user status jait-gateway-handoff` and restart only that trial service once work has stopped. A controller restart requires signing in again.

## Verification

Build the TypeScript gateway first. Run the following against a Rust snapshot to test startup, shutdown, an offline import, a second import after a TypeScript reply, and fallback after a rejected import. The check always creates a fresh disposable database.

```sh
python3 scripts/artifact-retention.py --run handoff -- node scripts/check-gateway-handoff.mjs /path/to/jait-gateway
node --test scripts/gateway-handoff-seal.test.mjs scripts/gateway-recovery.test.mjs scripts/gateway-front.test.mjs
```

The trial does not qualify the main installation for [production cutover](gateway-rust-migration.md#r29-run-full-differential-and-client-compatibility-gates). In particular, switching during live work, recovering incomplete tool turns, restoring an actual production backup, and remote device access need further verification.

## Private HTTPS access for all clients

Build the web client with `VITE_GATEWAY_RECOVERY_ORIGIN=/_jait/gateway`. Every client (desktop web, mobile web, desktop app, and mobile app) then resolves `<current-gateway-origin>/_jait/gateway`.

When launching `scripts/run-gateway-handoff.mjs`, set `JAIT_HANDOFF_ORIGINS` to a comma-separated list of exact HTTPS origins without trailing slashes (for example, `https://trial.example`). If your TLS reverse proxy runs on another host on your private network, also set `JAIT_HANDOFF_HOST` to the host interface IP the proxy connects to; the child gateway on `127.0.0.1:18326` stays loopback-only. Forward the entire trial site (HTTP and WebSockets) to port `18328` while preserving the original `Host` and `Origin` headers. Use a distinct hostname from production to isolate sign-in cookies. The recovery key stays required, and this configuration only controls the trial database.
