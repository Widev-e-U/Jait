import { readFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';

const [modulePath, root] = process.argv.slice(1);
const { planToScan } = await import(pathToFileURL(modulePath));
const { plan, architecture } = JSON.parse(readFileSync(0, 'utf8'));
const { scan, errors } = planToScan(plan, root);

if (scan && errors.length === 0) {
  const ids = new Set((architecture.nodes ?? []).map((node) => node?.id).filter(Boolean));
  for (const link of scan.nodeLinks) {
    if (!ids.has(link.to)) {
      errors.push(`Unknown architecture node ${JSON.stringify(link.to)} for ${JSON.stringify(link.from)}`);
    }
  }
}

if (errors.length || !scan) {
  console.error(errors.join('\n') || 'No blueprint scan was produced');
  process.exitCode = 1;
} else {
  process.stdout.write(JSON.stringify(scan));
}
