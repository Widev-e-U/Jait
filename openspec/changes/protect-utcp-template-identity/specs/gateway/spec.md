## ADDED Requirements

### Requirement: Preserve saved manual template identity
Rust SHALL stage a replacement only if the matching saved manual has a template name equal to its ID at consent and under the commit lock.

#### Scenario: Inconsistent name before consent
- **WHEN** the owned target has a different, absent, empty, null or numeric template name
- **THEN** staging declines without prompting or modifying the file

#### Scenario: Name changes during the lock wait
- **WHEN** any of those invalid names appears after one-time consent while the replacement waits for the document lock
- **THEN** locked validation refuses the candidate and preserves the current bytes

#### Scenario: Unrelated mismatch
- **WHEN** only an unrelated manual has a mismatched template name and the owned plain target remains unchanged
- **THEN** one-time approval permits validation of the target and no file is written
