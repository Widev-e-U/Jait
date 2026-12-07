// Run with Bun to synchronize the native gateway's embedded navigation assets.
import { readFileSync, writeFileSync } from 'node:fs';
import { createJaitCatalogTool } from '../../gateway/src/tools/catalog-tools.ts';
import { jaitLinkTool } from '../../gateway/src/tools/link-tools.ts';
import { JAIT_PAGES, JAIT_PAGE_IDS } from '../../shared/src/capability-catalog.ts';
import { listJaitDestinations } from '../../shared/src/jait-destinations.ts';

const { execute: _catalogExecute, ...catalogMetadata } = createJaitCatalogTool({});
const { execute: _linkExecute, ...linkMetadata } = jaitLinkTool;
const assets = {
  'catalog-data.json': { pages: JAIT_PAGES, ids: JAIT_PAGE_IDS, metadata: catalogMetadata },
  'link-destinations.json': listJaitDestinations(),
  'link-metadata.json': linkMetadata,
  'link-pages.json': JAIT_PAGE_IDS.map(id => ({
    path: JAIT_PAGES[id].path,
    search: Boolean(JAIT_PAGES[id].queryParameters?.q),
  })),
};

for (const [file, value] of Object.entries(assets)) {
  const output = new URL(`../src/tools/${file}`, import.meta.url);
  const content = `${JSON.stringify(value, null, 2)}\n`;
  if (process.argv.includes('--check')) {
    if (readFileSync(output, 'utf8') !== content) throw new Error(`${file} is stale`);
  } else {
    writeFileSync(output, content);
  }
}
