import { createHash, randomUUID } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, renameSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { z } from 'zod';
import { getStateDirectory } from '../state-directory.js';

const id = z.string().uuid();
const name = z.string().trim().min(1).max(64);
const settings = z.object({
  profiles: z.array(z.object({ id, name })),
  agents: id.nullable(),
  teams: id.nullable(),
});
export const profileChanges = [
  z.object({ action: z.literal('create'), name }),
  z.object({ action: z.literal('rename'), id, name }),
  z.object({ action: z.literal('select'), target: z.enum(['agents', 'teams']), id: id.nullable() }),
] as const;
export const profileAction = z.discriminatedUnion('action', [
  ...profileChanges,
  z.object({ action: z.literal('open'), id, store: z.boolean().optional() }),
  z.object({ action: z.literal('close'), id }),
]);
export type ProfileUse = 'agents' | 'teams' | 'private';
export class ProfileConflict extends Error {}

export class BrowserProfiles {
  private locks = new Map<string, ProfileUse>();
  constructor(private directory = () => join(getStateDirectory(), 'browser-profiles')) {}

  private file(owner: string) {
    return join(this.directory(), createHash('sha256').update(owner).digest('hex') + '.json');
  }

  read(owner: string): z.infer<typeof settings> {
    const path = this.file(owner);
    if (!existsSync(path)) return { profiles: [], agents: null, teams: null };
    return settings.parse(JSON.parse(readFileSync(path, 'utf8')));
  }

  private key(owner: string, profile: string) {
    return createHash('sha256').update(this.file(owner)).update(profile).digest('hex');
  }

  busy(owner: string, profile: string) {
    return this.locks.get(this.key(owner, profile));
  }

  update(owner: string, change: Exclude<z.infer<typeof profileAction>, { action: 'open' | 'close' }>) {
    const state = this.read(owner);
    const existing = state.profiles.find(p => 'id' in change && p.id === change.id);
    if ('id' in change && change.id && !existing) throw new ProfileConflict('Profile not found.');
    if (change.action === 'select') {
      state[change.target] = change.id;
    } else {
      if (state.profiles.some(p => p !== existing && p.name.toLowerCase() === change.name.toLowerCase())) {
        throw new ProfileConflict('Choose a different profile name.');
      }
      if (existing) existing.name = change.name;
      else state.profiles.push({ id: randomUUID(), name: change.name });
    }
    mkdirSync(this.directory(), { recursive: true, mode: 0o700 });
    const path = this.file(owner);
    const temp = path + '.' + randomUUID();
    writeFileSync(temp, JSON.stringify(state), { mode: 0o600 });
    renameSync(temp, path);
  }

  acquire(owner: string, use: ProfileUse, requested?: string) {
    const state = this.read(owner);
    const profile = use === 'private' ? requested : (requested ?? state[use]);
    if (!profile && use !== 'private') return undefined;
    if (!profile || !state.profiles.some(p => p.id === profile)) throw new ProfileConflict('Profile not found.');
    const key = this.key(owner, profile);
    if (this.locks.has(key)) throw new ProfileConflict('This profile is busy. Close its current browser before opening it again.');
    this.locks.set(key, use);
    let released = false;
    return { key, release: () => {
      if (!released) this.locks.delete(key);
      released = true;
    } };
  }
}
export const browserProfiles = new BrowserProfiles();

// Only trusted launch paths can request a saved profile. JSON surface options
// cannot construct this capability or supply a volume name.
export class BrowserProfileRequest {
  constructor(readonly owner: string, readonly use: 'agents' | 'teams', readonly profileId?: string) {}
}
