## Why

The JavaScript terminal setup can request browser approval for a node, while the standalone Rust node command needs a password or a pre-existing access token to pair.

## What changes

Add an explicit browser approval mode to the Rust node command. Show an approval link and use the existing server approval and node registration contracts. Require an unambiguous JSON response, and save the node credential after acknowledged registration.
