import { createHash } from 'node:crypto';
import { ParticipantVoices } from '../../../packages/gateway/src/meetings/participant-voices.ts';
import type { UserSecretService } from '../../../packages/gateway/src/services/user-secrets.ts';
import {
  guestEnrollmentReady, learnFromDictation, newVoiceProfile, parseVoiceEmbedding, voiceMatchHeaders,
  type VoiceProfile,
} from '../../../packages/gateway/src/meetings/voice-profile.ts';

type NotesCall = { op: 'nativemeetingvoices.notes'; seed: string; specs: {
  owner: string; outsider: string; id: string; missing: string;
} };

type VoiceCall =
  | NotesCall
  | { op: 'nativemeetingvoices.parse'; candidates: unknown[] }
  | { op: 'nativemeetingvoices.enrollment'; steps: { sample: unknown; audio: string }[] }
  | { op: 'nativemeetingvoices.participants'; owner: VoiceProfile; recordedAt: string; model: string };

export function dispatch(call: VoiceCall) {
  if (call.op === 'nativemeetingvoices.notes') return meetingNotes(call);

  if (call.op === 'nativemeetingvoices.parse') {
    return call.candidates.map(parseVoiceEmbedding);
  }
  if (call.op === 'nativemeetingvoices.enrollment') {
    const snapshot = ({ enrollmentId, ...profile }: VoiceProfile) => ({
      validId: /^[\da-f]{8}-[\da-f]{4}-4[\da-f]{3}-[89ab][\da-f]{3}-[\da-f]{12}$/.test(enrollmentId),
      profile, guestReady: guestEnrollmentReady({ ...profile, enrollmentId }),
      headers: voiceMatchHeaders({ ...profile, enrollmentId }),
    });
    let profile = newVoiceProfile('Fixture owner');
    const initial = snapshot(profile);
    const outcomes = call.steps.map(({ sample, audio }) => {
      const parsed = parseVoiceEmbedding(sample);
      if (!parsed) throw new Error('Invalid fixture embedding');
      const next = learnFromDictation(profile, parsed, Buffer.from(audio));
      const changed = next !== profile;
      if (next.enrollmentId !== profile.enrollmentId) throw new Error('Enrollment id changed');
      profile = next;
      return { changed, ...snapshot(profile) };
    });
    return { initial, outcomes };
  }

  const saved = new Map<string, string>();
  const secrets = {
    getValue: (userId: string, type: string, key: string) => saved.get(JSON.stringify([userId, type, key])),
    save: ({ userId, type, key, value }: { userId: string; type: string; key: string; value: string }) => {
      saved.set(JSON.stringify([userId, type, key]), value);
    },
  };
  const voices = new ParticipantVoices(secrets as unknown as UserSecretService);
  const axis = (index: number) => ({ model: call.model, vector: Array.from({ length: 16 }, (_, i) => Number(i === index)) });
  const canonical = Buffer.alloc(128_000, 0x53).toString('base64');
  const pcm = canonical.slice(0, -2) + 'N=';
  const guest = { embeddings: [axis(1), axis(1)], start: 5.25, pcm };
  voices.remember('owner', { ...call.owner, samples: 2 }, call.recordedAt, [guest]);
  const beforeEnrollment = voices.list('owner');
  voices.remember('owner', call.owner, call.recordedAt, [
    { ...guest, pcm: pcm.slice(1) }, { ...guest, start: 7196.25 },
    { ...guest, embeddings: [axis(0), axis(0)] }, { ...guest, embeddings: [axis(1), axis(2)] },
    guest, { ...guest, start: 7 },
  ]);
  const initial = voices.list('owner');
  const first = initial[0]!;
  const withoutId = (rows: typeof initial) => rows.map(({ id: _id, ...rest }) => rest);
  const sample = voices.sample('owner', first.id)!;
  const foreign = { rows: voices.list('foreign'), sample: !!voices.sample('foreign', first.id), updated: voices.update('foreign', first.id, 'Foreign') };
  const updated = voices.update('owner', first.id, 'Fixture guest');
  const named = withoutId(voices.list('owner'));
  const sampleAfterName = !!voices.sample('owner', first.id);
  const deleted = voices.update('owner', first.id);
  return {
    beforeEnrollment, initial: withoutId(initial), foreign, updated, named, sampleAfterName, deleted, final: voices.list('owner'),
    sample: { length: sample.length, sha256: createHash('sha256').update(sample).digest('hex') },
  };
}


async function meetingNotes(call: NotesCall) {
  const { openDatabase, migrateDatabase } = await import('../../../packages/gateway/src/db/connection.ts');
  const { MeetingNotes } = await import('../../../packages/gateway/src/meetings/notes.ts');
  const { sqlite } = await openDatabase(':memory:');
  const originalLog = console.log;
  try {
    console.log = (...args) => console.error(...args);
    migrateDatabase(sqlite);
    console.log = originalLog;
    sqlite.exec(call.seed);
    const notes = new MeetingNotes(sqlite);
    const { owner, outsider, id, missing } = call.specs;
    const pages = [[0, 2], [3, 5], [2, 1], [1, 0], [2, 0], [99, 1]].map(([offset, limit]) =>
      JSON.stringify(notes.readPage(owner, id, offset!, limit!)));
    const initial = notes.read(owner, id);
    const outOfScope = notes.read(outsider, id) ?? null;
    const otherWrite = notes.update(outsider, id, { markdown: 'foreign', revision: 1 }) ?? null;
    const edit = notes.update(owner, id, { markdown: 'Revised', revision: 1 });
    const stale = notes.update(owner, id, { markdown: 'stale', revision: 1 }) ?? null;
    return {
      initial, pages, outOfScope, otherWrite, edit, stale,
      missing: notes.readPage(owner, missing, 0, 1) ?? null,
      updated: notes.read(owner, id), all: notes.list(owner),
      page: notes.list(owner, 1, 1), search: notes.list(owner, -1, 0, '%_MaRk'),
      ownOnly: notes.list(outsider),
    };
  } finally {
    console.log = originalLog;
    sqlite.close();
  }
}
