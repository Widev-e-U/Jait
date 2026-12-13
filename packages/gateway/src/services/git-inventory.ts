function parseBranches(output: string, remote: boolean) {
  return output.split('\n').flatMap((line) => {
    // Verbose branch output uses two status columns before the branch name.
    const match = /^(\S+)\s+([0-9a-f]{7,64})(?:\s|$)/.exec(line.slice(2));
    if (!match) return [];
    return [{ name: match[1]!, remote, head: match[2]! }];
  });
}

export function parseGitInventory(local: string, remote: string, worktreeOutput: string, root: string) {
  const worktrees = worktreeOutput.split('\0\0').flatMap((record) => {
    const fields = record.split('\0');
    const path = fields[0]?.startsWith('worktree ') ? fields[0].slice(9) : null;
    if (!path) return [];
    return [{
      path,
      head: fields.find((field) => field.startsWith('HEAD '))?.slice(5) ?? null,
      branch: fields.find((field) => field.startsWith('branch refs/heads/'))?.slice(18) ?? null,
      current: path === root,
      bare: fields.includes('bare'),
      locked: fields.some((field) => field === 'locked' || field.startsWith('locked ')),
      prunable: fields.some((field) => field === 'prunable' || field.startsWith('prunable ')),
    }];
  });
  const branches = [...parseBranches(local, false), ...parseBranches(remote, true)];
  return { branches, worktrees };
}
