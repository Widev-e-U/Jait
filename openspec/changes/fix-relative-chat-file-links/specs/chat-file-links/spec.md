## ADDED Requirements

### Requirement: Relative file links in Markdown

Jait SHALL open relative Markdown file links with the file viewer for the current project context when the renderer has a file-opening callback.

#### Scenario: Open a file in a saved chat

- **WHEN** a user opens a saved project chat and clicks a Markdown link with the destination `Rueckmeldungen.md`
- **THEN** Jait opens `Rueckmeldungen.md` in that project's file viewer

#### Scenario: Open a relative file reference with a location

- **WHEN** a user clicks a link to `docs/R%C3%BCckmeldung%20Entwurf.md#L12C4`
- **THEN** Jait passes `docs/Rückmeldung Entwurf.md` and the line and column to the file-opening callback

#### Scenario: Open a regular link

- **WHEN** a user clicks a web URL, a Jait page link, or an explicit download link in a chat
- **THEN** Jait uses the corresponding navigation or download handler
