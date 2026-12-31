## Why

A browser check in a mobile chat showed a green check and an empty window covering the conversation. The gateway had reported no shared browser. When an isolated browser does start, its live viewer can arrive after chat's first lookup or before the tool row appears.

## What Changes

Show a single live browser for the current chat as soon as the authenticated viewer is available. Reconcile browser tool completion with session events and report unavailable checks in the transcript. Preserve the existing controls, public navigation review and local recovery.

## Impact

Web chat browser selection, tool presentation and browser lifecycle tests. No new gateway API, browser launch, stored URL or permission.
