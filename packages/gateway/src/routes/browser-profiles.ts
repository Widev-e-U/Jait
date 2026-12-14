import { randomBytes } from 'node:crypto';
import type { FastifyInstance } from 'fastify';
import type { AppConfig } from '../config.js';
import { requireAuth } from '../security/http-auth.js';
import { SandboxManager } from '../security/sandbox-manager.js';
import { browserProfiles, profileAction, ProfileConflict } from '../services/browser-profiles.js';

// Private setup is deliberately outside the surface registry and chat tools.
const viewers = new Map<number, { owner: string; token: string; containerName: string }>();
export const privateBrowserOwner = (port: number) => viewers.get(port)?.owner;
export const privateViewerToken = (port: number) => viewers.get(port)?.token;
export const privateBrowserContainers = () => [...viewers.values()].map(viewer => viewer.containerName);

export function registerBrowserProfiles(app: FastifyInstance, config: AppConfig, sandbox = new SandboxManager()) {
  const sessions = new Map<string, { id: string; port: number; close: () => Promise<void> }>();
  const opening = new Set<string>();
  app.addHook('onClose', async () => { await Promise.all([...sessions.values()].map(s => s.close())); });
  app.route({ method: ['GET', 'POST'], url: '/api/browser-profiles', async handler(request, reply) {
    const user = await requireAuth(request, reply, config.jwtSecret);
    if (!user) return;
    const owner = user.id;
    reply.header('Cache-Control', 'no-store');
    try {
      if (request.method === 'POST') {
        const parsed = profileAction.safeParse(request.body);
        if (!parsed.success) return reply.code(400).send({ error: 'Invalid browser profile request.' });
        const change = parsed.data;
        if (change.action === 'open') {
          if (opening.has(owner) || sessions.has(owner)) throw new ProfileConflict('Finish the open setup first.');
          const lease = browserProfiles.acquire(owner, 'private', change.id)!;
          opening.add(owner);
          try {
            const token = randomBytes(32).toString('hex');
            const { containerName, novncPort: port } = await sandbox.startBrowserSandbox({
              projectRoot: process.cwd(), mountMode: 'none', profileKey: lease.key,
              viewerToken: token, setup: change.store ? 'store' : 'settings',
            });
            let closing: Promise<void> | undefined;
            const close = () => closing ??= sandbox.stopProfileBrowser(containerName).then(() => {
              clearTimeout(timer);
              viewers.delete(port);
              sessions.delete(owner);
              lease.release();
            }).catch(error => { closing = undefined; throw error; });
            const timer = setTimeout(() => { void close().catch(() => app.log.warn('Browser setup could not close')); }, 30 * 60_000);
            timer.unref();
            viewers.set(port, { owner, token, containerName });
            sessions.set(owner, { id: change.id, port, close });
          } catch (error) { lease.release(); throw error; }
          finally { opening.delete(owner); }
        } else if (change.action === 'close') {
          const session = sessions.get(owner);
          if (session?.id === change.id) await session.close();
        } else browserProfiles.update(owner, change);
      }
      const state = browserProfiles.read(owner);
      const session = sessions.get(owner);
      return { ...state, profiles: state.profiles.map(p => ({ ...p, busy: browserProfiles.busy(owner, p.id) })),
        setup: session ? { id: session.id, source: `/noVNC/vnc_lite.html?path=api/live-view/${session.port}/websockify` } : null };
    } catch (error) {
      if (error instanceof ProfileConflict) return reply.code(409).send({ error: error.message });
      request.log.error({ err: error }, 'Browser profile operation failed');
      return reply.code(503).send({ error: 'Browser unavailable. Check the gateway container runtime and try again.' });
    }
  } });
}
