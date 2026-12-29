import { readFileSync } from 'node:fs';
import { isDeepStrictEqual } from 'node:util';

const { wsExclusions } = JSON.parse(readFileSync(new URL('./binary-test-evidence.json', import.meta.url)));

// The inventory retains the original Rust status. A private mapping establishes
// an exclusion only for the reviewed candidate, never a gateway broadcast.
export function interfaceState(row) {
  const status = row.rustStatus ?? row.status;
  if (!['native-tested', 'native-untested', 'missing'].includes(status)) {
    throw Error('Unknown interface status');
  }
  const reviewed = wsExclusions.find(x => x.direction === row.direction && x.type === row.type);
  if ((reviewed || row.exclusionTests?.length) && (row.binaryTests?.length || status === 'native-tested')) {
    throw Error('Conflicting public and private tests for ' + row.type);
  }
  if (row.exclusionTests?.length) {
    const privateCandidate = row.direction === 'server-to-client-candidate' && (
      (row.type === 'chat.shutdown' && !row.clientOnly && status === 'native-untested') ||
      (row.type === 'resource.worker-changed' && row.clientOnly && status === 'missing')
    );
    if (!privateCandidate || !isDeepStrictEqual(row.exclusionTests, reviewed?.tests)) {
      throw Error('Unreviewed private mapping for ' + row.type);
    }
    return 'private-tested';
  }
  if (status === 'native-tested' && !row.binaryTests?.length) {
    throw Error('Missing binary tests for ' + (row.path ?? row.type ?? row.name));
  }
  return status;
}

export function mappingCounts(entries) {
  const counts = { publicMappings: 0, privateExclusions: 0, referenceOnly: 0, missing: 0 };
  for (const row of entries) {
    switch (interfaceState(row)) {
      case 'native-tested': counts.publicMappings++; break;
      case 'private-tested': counts.privateExclusions++; break;
      case 'native-untested': counts.referenceOnly++; break;
      case 'missing': counts.missing++; break;
    }
  }
  return counts;
}
