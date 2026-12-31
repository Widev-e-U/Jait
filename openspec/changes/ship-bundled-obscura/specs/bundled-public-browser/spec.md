## ADDED Requirements

### Requirement: Bundled native Obscura for Linux
A Linux Rust gateway release SHALL ship a pinned Obscura rendering engine and its notices and SHALL be able to open an approved public chat browser without a Docker daemon or image.

#### Scenario: A local deployment packages a frozen source snapshot
- **WHEN** a Linux Rust deployment packages Obscura from a frozen checkout
- **THEN** the snapshot includes the authored click guard and the release installs it with the viewer adapter

#### Scenario: An installed gateway opens a reviewed site
- **WHEN** the owner approves a public address in an eligible chat on a supported Linux installation
- **THEN** the gateway uses its bundled Obscura engine and registers the authenticated chat viewer

#### Scenario: The host lacks isolation support
- **WHEN** the bundled browser cannot start with the required host isolation
- **THEN** navigation fails without attempting an unisolated launch, changing the approved address or fetching software

### Requirement: Native public session isolation
The gateway SHALL limit the browser's network access to its existing public relay and scope its control pipe, view and lifetime to the approved chat.

#### Scenario: A page requests a private address
- **WHEN** a public page asks for a resource on the host or a private network
- **THEN** the isolated browser has no direct route and the public relay rejects the destination

#### Scenario: A browser closes or startup is cancelled
- **WHEN** the owner closes the browser, the launch loses authority or the gateway shuts down
- **THEN** the gateway closes the viewer and relay and terminates the browser processes for that session
