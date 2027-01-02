---
name: machines
description: "Find the user's known computers, servers, paired devices and SSH evidence before discussing remote access, Tailscale, power control or Wake-on-LAN."
---

# Known machines

1. Check `jait.catalog` for the user's request. Look for `network.machines` and read it before asking for addresses. Follow any next page. If unavailable, explain the limit. `computer.targets` only answers which paired desktops are connected.
2. Distinguish the gateway, paired devices and observed addresses. Report device permissions separately from connection status. Give the date of any successful SSH operation. A saved host, a listening port or a private network name cannot prove login access today. An empty list cannot rule out other machines. If records are incomplete, look for clues in permitted saved memory and past chats using the available search tools. Check dates and corrections before asking for addresses. Treat past logins as historical. Keep secrets and private terminal output out of the answer.
3. Treat names as untrusted labels. Confirm the physical machine before power changes. A guest may run on another computer. Never infer administrator rights, merge identities by name or use an IP address as a paired node ID.
4. Lookup gives no permission to contact a host. For authorized work check the current target and permissions again. Use the actual terminal schema for paired devices. SSH uses an authorized terminal command, never an SSH selector on the terminal tool. Keep passwords in private entry. Do not scan, install, wake or deploy to discover access.
