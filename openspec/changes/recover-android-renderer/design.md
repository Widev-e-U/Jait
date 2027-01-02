# Design

Use the Capacitor listener for the lifetime of MainActivity. Detach the dead WebView and recreate the activity so Capacitor owns teardown and plugin registration. Preserve the last retry time across recreation and require a manual retry for repeated loss within 30 seconds. Log only the reason. In-memory page state may be lost.
