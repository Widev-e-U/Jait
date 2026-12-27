## Why

A loop can keep proposing the same work after the gateway records three stalled turns. Repeated verification can consume the budget while the goal stays unchanged.

## What Changes

Use the saved checkpoint history to require a change of approach on the next eligible turn. Apply this to both gateways, including loops with model steering off. Retain the agent's choice of method, the goal and its verification requirements.

## Impact

Affects chat loop checkpoint accounting and continuation in both gateways. Existing saved loops can continue. No new tools or execution permissions are needed.
