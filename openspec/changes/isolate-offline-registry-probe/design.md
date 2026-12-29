## Context

Both update tests need a program named npm. They may run simultaneously with different responses.

## Decisions

Keep the registry script in its own directory. Verify its digest before mounting, and check its path and compiled content in the Rust test before using its parent as the only search directory. Read the version from the gateway fixture home. Ordinary local runs still create the same private script. Leave the node update command separate.

## Risks

A shared staging filename could replace one command with the other. Exercise both cases together, check the exact arguments and byte order mark, and reject tampered scripts and close name matches.
