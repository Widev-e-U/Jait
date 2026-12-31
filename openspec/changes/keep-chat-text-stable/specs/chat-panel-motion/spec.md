## ADDED Requirements

### Requirement: Stable conversation text
Jait SHALL preserve the natural font size and reflow live messages during panel resizing.

#### Scenario: Keep chat open
- **WHEN** a user leaves the main chat with Keep chat open or returns to it
- **THEN** the panel changes dimensions with one fully opaque, unscaled chat visible and lines wrap at intermediate widths without a crossfade

#### Scenario: Reduced motion
- **WHEN** reduced motion is enabled during navigation
- **THEN** the app switches immediately without fading

#### Scenario: Long chat
- **WHEN** a long conversation shrinks or expands
- **THEN** visible rows reflow while offscreen estimates skip intermediate widths and refresh at the destination
