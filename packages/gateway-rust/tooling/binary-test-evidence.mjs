// Explicitly reviewed black-box evidence. A source reference is not proof that a
// test passes or exercises every behavior; reviewers must check the test and run it.
// Strip comments and string literals before looking for declarations. Nested block
// comments and raw strings are supported so example code cannot count as a test.
function rustCodeOnly(source) {
  let result = '';
  let i = 0;
  const blank = (text) => text.replace(/[^\n]/g, ' ');
  while (i < source.length) {
    const tail = source.slice(i);
    if (tail.startsWith('//')) {
      const length = tail.indexOf('\n') < 0 ? tail.length : tail.indexOf('\n');
      result += blank(tail.slice(0, length));
      i += length;
    } else if (tail.startsWith('/*')) {
      let j = i + 2, depth = 1;
      while (j < source.length && depth) {
        if (source.startsWith('/*', j)) { depth++; j += 2; }
        else if (source.startsWith('*/', j)) { depth--; j += 2; }
        else j++;
      }
      result += blank(source.slice(i, j));
      i = j;
    } else {
      const raw = tail.match(/^(?:br|r)(#*)"/);
      if (raw) {
        const end = source.indexOf('"' + raw[1], i + raw[0].length);
        const j = end < 0 ? source.length : end + 1 + raw[1].length;
        result += blank(source.slice(i, j));
        i = j;
      } else if (tail[0] === '"') {
        let j = i + 1;
        while (j < source.length && source[j] !== '"') j += source[j] === '\\' ? 2 : 1;
        j = Math.min(source.length, j + 1);
        result += blank(source.slice(i, j));
        i = j;
      } else {
        result += source[i++];
      }
    }
  }
  return result;
}

function hasEnabledTest(source, name) {
  const declarations = rustCodeOnly(source).matchAll(/^((?:[ \t]*#\[[^\]\n]*\][ \t]*\n)+)[ \t]*(?:async\s+)?fn\s+([A-Za-z_]\w*)\s*\(/gm);
  for (const match of declarations) {
    if (match[2] === name && /#\[(?:tokio::)?test(?:\([^\]]*\))?\]/.test(match[1]) && !/#\[ignore(?:\s*=|\s*\(|\s*\])/.test(match[1])) return true;
  }
  return false;
}

// Stream mappings are not evidence of delivery by the Rust socket hub.
export function checkChatStreamTransport(manifest, socketSource) {
  for (const { type } of manifest.chatStream ?? []) {
    if (socketSource.includes(`"${type}"`)) {
      throw new Error(`Review chat stream evidence for ${type}: Rust socket reference`);
    }
  }
}

export function applyBinaryEvidence(http, ws, services, manifest, readTest) {
  if (!manifest || manifest.version !== 1 || !Array.isArray(manifest.http) || !Array.isArray(manifest.ws) || !Array.isArray(manifest.services)) {
    throw new Error('Invalid binary-test evidence manifest');
  }
  const assign = (items, evidence, keyOf, eligible, kind = 'public') => {
    const byKey = new Map(items.map((item) => [keyOf(item), item]));
    const seen = new Set();
    for (const record of evidence) {
      const key = keyOf(record);
      if (!byKey.has(key) || seen.has(key)) throw new Error(`Unknown or duplicate evidence key: ${key}`);
      if (!eligible(byKey.get(key))) throw new Error(`Evidence for non-native entry: ${key}`);
      if (!Array.isArray(record.tests) || record.tests.length === 0) throw new Error(`Missing tests: ${key}`);
      for (const test of record.tests) {
        if (!/^tests\/[\w/-]+\.rs$/.test(test.file ?? '') || !/^[a-zA-Z_][\w]*$/.test(test.name ?? '')) {
          throw new Error(`Invalid test reference: ${key}`);
        }
        const source = readTest(test.file);
        if (!hasEnabledTest(source, test.name)) {
          throw new Error(`Missing or ignored test function ${test.file}::${test.name}`);
        }
      }
      const item = byKey.get(key);
      if (kind === 'exclusion') {
        if (item.binaryTests.length || item.status === 'native-tested') {
          throw new Error(`Conflicting WebSocket exclusion and broadcast evidence: ${key}`);
        }
        item.exclusionTests = record.tests;
      } else {
        if (kind === 'chat-sse') {
          item.transport = kind;
          item.disposition = 'Chat HTTP stream only. No WebSocket broadcast credit.';
        }
        item.binaryTests = record.tests;
        item.status = 'native-tested';
      }
      seen.add(key);
    }
    for (const item of items) item.binaryTests ??= [];
  };
  assign(http, manifest.http, (entry) => `${entry.method} ${entry.path}`, (entry) => entry.status === 'native-untested');
  const wsKey = (entry) => `${entry.direction} ${entry.type}`;
  assign(ws, manifest.ws, wsKey, (entry) => entry.direction !== 'upgrade' || entry.status === 'native-untested');
  // The client scanner sees chat events in a module that also handles sockets.
  // Never reuse HTTP evidence if a server sender or another consumer appears.
  if (manifest.chatStream !== undefined) {
    if (!Array.isArray(manifest.chatStream)) throw new Error('Invalid chat stream evidence');
    const streamCandidate = (entry) =>
      entry.direction === 'server-to-client-candidate' && ['tool_start', 'tool_result'].includes(entry.type)
      && entry.status === 'native-untested' && entry.rustReference === true && entry.clientOnly === true
      && entry.clientFiles?.length === 1 && entry.clientFiles[0] === 'apps/web/src/components/app-shell/ui-guide.tsx';
    assign(ws, manifest.chatStream, wsKey, streamCandidate, 'chat-sse');
  }
  if (manifest.wsExclusions !== undefined) {
    if (!Array.isArray(manifest.wsExclusions)) throw new Error('Invalid WebSocket exclusions');
    assign(ws, manifest.wsExclusions, wsKey, (entry) => entry.direction === 'server-to-client-candidate', 'exclusion');
  }
  assign(services, manifest.services, (entry) => entry.name, (entry) => entry.status === 'native-untested');
  const total = http.length + ws.length + services.length;
  const tested = [...http, ...ws, ...services].filter((entry) => entry.status === 'native-tested').length;
  return { tested, total, nativeTestedPct: total ? +(100 * tested / total).toFixed(2) : 0 };
}
