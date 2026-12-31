## Why

The Rust gateway's default public chat browser depends on a locally configured Docker engine and a prepared image. Installations without either can display the browser controls but cannot open a public page.

## What Changes

- Package the pinned Linux Obscura rendering binaries, viewer assets and redistribution notices with the installed Rust gateway.
- Use the bundled browser for ordinary approved public browsing, including the live chat viewer.
- Run the browser in a Linux process sandbox with the existing public network relay and gateway-owned viewer and control channels.
- Report missing runtime support without launching the browser with weaker permissions.
