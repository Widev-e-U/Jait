## Why
A general mailbox request can load instructions for an external CLI even when Jait has its own mail tools. A missing permission must never silently select another integration.

## What Changes
Bundle thirteen native workflows for email, calendar, browser, agents, memory, messenger, threads, meetings, tasks, jobs, history, homeassistant and settings and prioritize them for relevant requests in chat and thread routing. Honor explicit choices of alternative skills. Preserve the selected short command when its arguments also match a plugin with the same name.

## Impact
TypeScript and Rust gateway skill selection and bundled instructions. No changes to tool authority, credentials or account setup.
Separate personal messages, saved notes, scheduled work and chat history from similar requests. Give workers the selected native guidance and keep unrelated skills available on demand.
