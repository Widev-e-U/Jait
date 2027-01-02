## Why

Several Jait controls still open a browser menu, including the long list of Docker resources on Network. The Rust gateway currently supplies an empty local snapshot. Network sends a legacy scan payload that the gateway rejects and draws connections without knowing which devices Jait can use.

## What Changes

- Use the shared shadcn controls for Jait's remaining choice fields, editable suggestions and resource search. Guard against reintroducing system menus.
- Verify the Network picker in the web build served after local deployment. A source checkout can contain the shared picker while the running app still serves a system dropdown.
- Populate the existing topology response with the gateway, owner-visible paired nodes, saved discoveries and scoped observations. Preserve resource parentage and show the evidence for access separately from reachability. Include existing, still valid SSH health results from machines the owner has enrolled.
- Make the map readable with many containers, keep all entries inspectable and direct discovery through the existing authorized service inventory.

## Impact

Changes affect the shared web interface, Rust gateway composition and route tests. The TypeScript implementation remains a reference. There is no new dependency, database migration, permission, probe or automatic deployment.

## Map controls

Let people narrow the graph by access count and restore normal zoom after exploring.

Reset should restore the map in one press when reduced motion is enabled, even after fitting a large inventory.
