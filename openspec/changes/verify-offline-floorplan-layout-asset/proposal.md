## Why

A Floorplan viewer can return successfully even if its bundled layout engine is
missing, duplicated, or blocked by the page's Content Security Policy.

## What Changes

Check that the authenticated native gateway preserves the inlined shared layout
engine and its exact script hash when serving a built map.
