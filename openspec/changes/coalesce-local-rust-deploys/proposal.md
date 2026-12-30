## Why
Concurrent chats can contend for the deployment lock and rebuild the same checkout.

## What Changes
Share compatible local Rust deploys and report the actual outcome to each caller. Queue later work behind active verification and activation.
