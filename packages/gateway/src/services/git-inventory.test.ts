import { describe, expect, it } from 'vitest'
import { parseGitInventory } from './git-inventory'

const head = 'a'.repeat(40)

describe('parseGitInventory', () => {
  it('distinguishes local and remote refs and ignores symbolic remote aliases', () => {
    const local = `* feature/slash ${head} Subject`;
    const remote = [
      '  origin/HEAD -> origin/main',
      `  origin/main ${head} Subject`,
      `  upstream/main ${head} Subject`,
    ].join('\n');
    expect(parseGitInventory(local, remote, '', '/repo').branches).toEqual([
      { name: 'feature/slash', remote: false, head },
      { name: 'origin/main', remote: true, head },
      { name: 'upstream/main', remote: true, head },
    ])
  })

  it('uses the two status columns and the reference whitespace and hash rules', () => {
    const local = [
      '  legacy-branch\uFEFFabc1234 subject',
      '   padded abc1234',
      '  uppercase ABC1234',
    ].join('\n')
    const remote = '  origin/HEAD -> origin/legacy-branch\n  origin/legacy-branch def5678 subject'
    expect(parseGitInventory(local, remote, 'worktree \0HEAD abc1234\0\0', '/repo')).toEqual({
      branches: [
        { name: 'legacy-branch', remote: false, head: 'abc1234' },
        { name: 'origin/legacy-branch', remote: true, head: 'def5678' },
      ],
      worktrees: [],
    })
  })

  it('preserves worktree paths and detects detached, locked, missing and bare entries', () => {
    const output = [
      ['worktree /repo', `HEAD ${head}`, 'branch refs/heads/main'],
      ['worktree /work tree\nsecond line', `HEAD ${head}`, 'detached', 'locked setup'],
      ['worktree /gone', `HEAD ${head}`, 'branch refs/heads/agent/task', 'prunable missing'],
      ['worktree /bare', 'bare'],
    ].map((fields) => fields.join('\0')).join('\0\0') + '\0\0'
    expect(parseGitInventory('', '', output, '/repo').worktrees).toEqual([
      { path: '/repo', branch: 'main', head, current: true, bare: false, locked: false, prunable: false },
      { path: '/work tree\nsecond line', branch: null, head, current: false, bare: false, locked: true, prunable: false },
      { path: '/gone', branch: 'agent/task', head, current: false, bare: false, locked: false, prunable: true },
      { path: '/bare', branch: null, head: null, current: false, bare: true, locked: false, prunable: false },
    ])
  })
})
