## Why

The bundled Nuxt scanner can infer an import link from words inside a JavaScript or TypeScript string. That link makes the map show a dependency where the source only displays text.

## What changes

In managed Floorplan builds and source-backed refreshes, filter an inferred Nuxt link when the exact scanned code proves its sole name occurs only in quoted call-like text.

## Impact

Preserve genuine calls, explicit imports, Vue and JSX links, and inputs that cannot be classified with the available evidence.
