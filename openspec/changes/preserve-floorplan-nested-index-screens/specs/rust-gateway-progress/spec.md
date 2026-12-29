## ADDED Requirements

### Requirement: Preserve literal index directories in colliding Floorplan screen hints

The managed Linux Rust gateway SHALL restore omitted source-backed Next Pages Router screens when a literal `index` directory caused an unambiguous same-app collision with an ordinary screen. The build SHALL retain the existing screen IDs, file paths and HTTP routes and use the existing authorized project scope.

#### Scenario: An ordinary page and a nested index page collide

- **WHEN** an authorized build or source-backed refresh encounters two eligible file-derived screen hints in the same mapped app, and the nested page's intended URL is unclaimed
- **THEN** the ordinary screen retains its existing URL and screen ID, and the nested page appears with the URL that preserves the literal `index` directory and omits only a terminal `index` filename

#### Scenario: The build prepares an eligible correction

- **WHEN** the gateway prepares an alternate scan for an eligible collision
- **THEN** the graph preserves existing file paths, links, app IDs and HTTP route IDs, and build-time preparation preserves the canonical scan, architecture and description bytes

#### Scenario: The candidate has no proven same-app peer

- **WHEN** the gateway cannot establish a same-app ordinary peer with an existing URL or cannot safely prepare the alternate input
- **THEN** the build uses its existing discovery and publication behavior
