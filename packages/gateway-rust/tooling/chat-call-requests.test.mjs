import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import ts from 'typescript';
import { CLIENT_REQUEST_SITES, clientRequestSites, reviewClientRequests } from './client-inventory.mjs';

const file = 'apps/web/src/lib/chat-call-audio.ts';
const endpoint = '/api/voice/transcribe-audio';
const source = readFileSync(new URL('../../../' + file, import.meta.url), 'utf8');
const reviews = CLIENT_REQUEST_SITES.filter(site => site.key === file + '|transcribeCallTurn');

test('one chat call turn posts to the signed-in gateway transcription route', () => {
  const sites = clientRequestSites(file, source);
  assert.equal(sites.length, 1);
  reviewClientRequests(sites, reviews);
  assert.equal(reviews[0].endpoint, endpoint);
  assert.equal(reviews[0].expression, "getApiUrl() + '/api/voice/transcribe-audio'");
  for (const expression of ['otherGateway + path', "getApiUrl() + '/api/voice/transcribe'"]) {
    assert.throws(() => reviewClientRequests([{ ...sites[0], expression }], reviews), /endpoint expression changed/);
  }
  assert.throws(() => reviewClientRequests([...sites, ...sites], reviews), /reviewed 1, found 2/);
  assert.throws(() => reviewClientRequests([], reviews), /reviewed but absent/);

  const tree = ts.createSourceFile(file, source, ts.ScriptTarget.Latest, true);
  const methods = [];
  function visit(node) {
    if (ts.isCallExpression(node) && node.expression.getText(tree) === 'fetch') {
      const options = node.arguments[1];
      assert.ok(ts.isObjectLiteralExpression(options));
      for (const property of options.properties) {
        assert.ok(!ts.isSpreadAssignment(property) && !ts.isComputedPropertyName(property.name));
        if (property.name.getText(tree) !== 'method') continue;
        assert.ok(ts.isPropertyAssignment(property) && ts.isStringLiteral(property.initializer));
        methods.push(property.initializer.text);
      }
    }
    ts.forEachChild(node, visit);
  }
  visit(tree);
  assert.deepEqual(methods, ['POST']);
});

test('call and dictation use the same mapped POST and retain its binary case', () => {
  const inventory = JSON.parse(readFileSync(new URL('../docs/api-inventory.json', import.meta.url), 'utf8'));
  const candidate = inventory.clientCandidates.find(row => row.path === endpoint);
  assert.ok(candidate.files.includes('apps/web/src/hooks/useVoiceRecording.ts'));
  assert.ok(candidate.files.includes(file));
  assert.deepEqual(candidate.serverRoutes, ['POST ' + endpoint]);
  const route = inventory.http.find(row => row.method === 'POST' && row.path === endpoint);
  assert.equal(route.rustFile, 'routes/voice.rs');
  assert.ok(route.binaryTests.some(test =>
    test.file === 'tests/binary_voice_routes.rs' && test.name === 'voice_routes_through_the_binary'));
});
