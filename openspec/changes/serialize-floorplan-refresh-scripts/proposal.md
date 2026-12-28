## Why

A Floorplan refresh builds from the saved scan. An overlapping scan can rewrite the same project's cache while that build is reading it.

## What Changes

Queue native Floorplan scan and build subprocesses by the existing normalized project root. Retain the current handling for duplicate requests for the same script.

## Impact

The authenticated gateway gives each same-project scan or build subprocess exclusive access while it runs. Different projects can still scan and build independently. The bundled scripts and the order of the refresh phases stay the same.
