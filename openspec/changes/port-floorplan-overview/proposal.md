## Why

Every Floorplan overview request currently needs the bundled Node command. The Rust gateway already opens the project graph itself and can assemble the overview for the ordinary graph format from that file.

## What Changes

Handle an unadorned overview command in Rust when the graph and its output are within the native input limits. Return the same project summary, ordered systems, flows, counts and recent work as the bundled command.

## Impact

The project scope check and graph lookup apply to both paths. The bundled command remains available for other queries and graph shapes outside the native path.
