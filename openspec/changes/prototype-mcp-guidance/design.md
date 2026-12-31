# Design

A local stdio process accepts typed MCP calls and relays one operation per paired client over authenticated loopback WebSockets. The client owns the allowlist and reports its state. Keep chat mounted, reuse page components and the terminal selector, and never relay arbitrary input or page content. Stop on disconnect or takeover. Start with Calendar, Settings and other standard page outlets, leaving complete parity to the parent rule.

Match the mounted workspace and floating panel across browser view transitions. Fade the old and new page independently. Keep the panel stationary across page switches. Use opacity alone for reduced motion and a local fade where snapshots are unavailable. Cancel pending movement on takeover or disconnect. Keep terminal changes immediate and distinguish reveal from activation.
