# Design

Keep image resolution and authorization with each current renderer. Share a native button and the existing dialog for ready previews, passing the resolved source to the same zoomable viewer as uploads. A preview must not trigger edits, links, or form submission. Render explicit Markdown link destinations separately from their image controls. Keep the existing specialized layouts for numbered uploads and attachments.

Check the same sources on desktop and a small touch screen. Verify that opening a protected screenshot reuses its object URL, that external images still require user consent, and that closing the viewer returns focus to the preview.
