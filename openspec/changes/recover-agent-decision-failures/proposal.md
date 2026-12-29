## Why

A Rust gateway self-check stops on a System One error even though the agent has its own saved provider. A short interactive timeout can make a background check fail before the decision arrives. The recorded outcome provides little information about the failure.

## What changes

Give background decisions a longer default deadline. If the check is still current, use the saved agent model for one tool-free decision when System One fails. Keep existing admission checks for any work the decision selects.
