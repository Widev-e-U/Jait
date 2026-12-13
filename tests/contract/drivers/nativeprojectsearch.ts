import { rankProjectContentMatches, rankProjectFilePaths } from '../../../packages/gateway/src/services/project-search.ts';

type ProjectSearchRequest =
  | { op: 'nativeprojectsearch.watcherCase' }
  | { op: 'nativeprojectsearch.files'; paths: string[]; query: string; limit: number; alreadyMatched?: boolean }
  | { op: 'nativeprojectsearch.content'; matches: Array<{ relativePath: string; line: number; content: string }>; query: string; limit: number };

export function dispatch(call: ProjectSearchRequest) {
  switch (call.op) {
    case 'nativeprojectsearch.watcherCase':
      return import('./migration-watcher.ts').then(async ({ watchCaseSensitiveFiles }) => {
        const { DEFAULT_IGNORE } = await import('../../../packages/gateway/src/services/project-watcher.ts');
        return { events: await watchCaseSensitiveFiles(), ignore: DEFAULT_IGNORE };
      });
    case 'nativeprojectsearch.files':
      return rankProjectFilePaths(call.paths, call.query, call.limit, call.alreadyMatched);
    case 'nativeprojectsearch.content':
      return rankProjectContentMatches(call.matches, call.query, call.limit);
    default:
      throw new Error('unknown project-search operation');
  }
}
