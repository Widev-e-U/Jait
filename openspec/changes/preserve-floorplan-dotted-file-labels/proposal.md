## Why

The bundled Floorplan builder gives `invoice.create.ts` and `invoice.cancel.ts` the same fallback title, “Invoice.” The title drops the extension and then drops the meaningful dotted suffix, making distinct files hard to tell apart on the map.

## What changes

- Preserve meaningful dotted suffixes in fallback file labels during managed Linux builds and source-backed refreshes.
- Preserve authored labels, graph identities, project inputs, and the existing scope of authenticated build requests.
