## Why

Project skill review retains the previous and applied contents, but restoring an applied revision currently requires the owner to copy the old content and create a replacement manually. The gateway can use the existing review record to prepare an exact restoration and refuse it if a newer revision or an independent edit intervened.

## What Changes

- Let the project owner prepare a reviewable reversal of an applied project skill proposal.
- Bind the reversal to the recorded project, skill and applied contents. Show the previous version and the proposed restoration through the existing proposal detail response.
- Use the existing owner decision and safe file publication path to apply a reversal. Preserve its link to the original proposal in the review record.

## Impact

This implements a gateway part of decision 36 and the regression recovery scenario in [continuous improvement](../define-rust-gateway-product/specs/continuous-improvement/spec.md). It covers existing, local project skills and their stored proposal history. Verifying whether restoration fixes a behavioral regression remains part of the task that requested the restoration.
