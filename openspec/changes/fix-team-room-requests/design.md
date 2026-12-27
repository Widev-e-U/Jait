## Decision
Use the presence of a body to set the JSON header in the shared team request function. Keep authorization and caller headers intact. This also covers bodyless deletes. Older app builds still need an update.
