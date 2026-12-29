import { fileURLToPath } from 'node:url'
import { beforeAll, describe, expect, it } from 'vitest'

import examples from '../../../../tests/contract/core-skill-routing.json' with { type: 'json' }
import { searchInstalledSkills } from '../tools/skill-discovery-tools.js'
import { SkillRegistry, type Skill } from '../skills/index.js'
import {
  matchSkills, matchExplicitSkillInvocations, MIN_TURN_SKILL_SCORE, routeThread,
  selectRankedTurnSkills, turnSkillShortlist,
} from './thread-router.js'

describe('matchSkills', () => {
  it('returns an empty list for unrelated prompts', () => {
    const skills = [
      { id: 'debugging', name: 'Debugging', description: 'Diagnose crashes, errors, and broken behavior.' },
      { id: 'research', name: 'Deep Research', description: 'Compare options, read docs, and synthesize findings.' },
    ]

    expect(matchSkills('test todo tool for me', skills)).toEqual([])
  })

  it('forces an explicit `/skill-id` invocation to the front', () => {
    const skills = [
      { id: 'deep-research', name: 'Deep Research', description: 'Compare options and synthesize findings.' },
      { id: 'debugging', name: 'Debugging', description: 'Diagnose crashes, errors, and broken behavior.' },
    ]

    const matched = matchSkills('/deep-research find me the best option', skills)
    expect(matched[0]).toBe('deep-research')
  })

  it('does not treat file paths as slash invocations', () => {
    const skills = [
      { id: 'debugging', name: 'Debugging', description: 'Diagnose crashes.' },
    ]
    expect(matchExplicitSkillInvocations('look at src/debugging/index.ts', skills)).toEqual([])
  })

  it('matches an explicit invocation by name slug', () => {
    const skills = [
      { id: 'deep-research', name: 'Deep Research', description: 'Compare options.' },
    ]
    expect(matchExplicitSkillInvocations('/deep-research please', skills)).toEqual(['deep-research'])
  })


  it('does not auto-activate weak one-word skill matches', () => {
    const skills = [
      { id: 'openhue', name: 'openhue', description: 'Control Philips Hue lights and scenes via the OpenHue CLI.' },
      { id: 'eightctl', name: 'eightctl', description: 'Control Eight Sleep pods status, temperature, alarms, schedules.' },
      { id: 'debugging', name: 'Debugging', description: 'Diagnose crashes, errors, and broken behavior.' },
    ]

    expect(matchSkills('implement keyboard controls for every button in my app', skills)).toEqual([])
  })

  it('caps automatic skill matches while preserving explicit invocations', () => {
    const skills = [
      { id: 'debugging', name: 'Debugging', description: 'Diagnose crashes, errors, broken failures, and unexpected behavior.' },
      { id: 'review', name: 'Code Review', description: 'Review code quality, errors, bugs, and maintainability.' },
      { id: 'security', name: 'Security Audit', description: 'Audit code for security errors, bugs, auth, and vulnerabilities.' },
      { id: 'deep-research', name: 'Deep Research', description: 'Compare options and synthesize findings.' },
    ]

    const matched = matchSkills('/deep-research review this broken security auth error for bugs', skills)
    expect(matched[0]).toBe('deep-research')
    expect(matched).toHaveLength(3)
    expect(matched.slice(1).sort()).toEqual(['review', 'security'])
  })

  it('matches the named skill when the prompt references it directly', () => {
    const skills = [
      { id: 'debugging', name: 'Debugging', description: 'Diagnose crashes, errors, and broken behavior.' },
      { id: 'research', name: 'Deep Research', description: 'Compare options, read docs, and synthesize findings.' },
    ]

    expect(matchSkills('Use the Debugging skill to inspect this error', skills)).toContain('debugging')
  })
})

it('does not select app skills from file paths or generic operations', () => {
  const skills = [
    { id: 'bear-notes', name: 'bear-notes', description: 'Create, search, and manage Bear notes via grizzly CLI.' },
    { id: 'apple-notes', name: 'apple-notes', description: 'Create, view, edit, delete, search, move, or export Apple Notes via memo CLI on macOS.' },
    { id: 'slack', name: 'slack', description: 'Slack message tool ops: send/read/edit/delete, react, poll, pin, thread, search, presence.' },
    { id: 'gifgrep', name: 'gifgrep', description: 'Search GIF providers, download results, and extract stills.' },
  ];
  expect(matchSkills('Read notes/service.txt using Jait file tools. Write result.json and verify values from the file.', skills)).toEqual([]);
  expect(matchSkills('Discover file metadata size modified date and write result.json.', skills)).toEqual([]);
  expect(matchSkills('Search source and create the result file.', skills)).toEqual([]);
  expect(matchSkills('Search Apple Notes for my meeting notes', skills)).toContain('apple-notes');
});
it('ignores generic possessives in fixture boundary instructions', () => {
  const skills = [{ id: 'session-logs', name: 'session-logs', description: 'Search and analyze your own session logs (older/parent conversations) using jq.' }];
  expect(matchSkills('Stay inside the fixture workspace. Do not inspect parent folders or other tasks. Write and run your own tests.', skills)).toEqual([]);
  expect(matchSkills('Analyze my older session logs', skills)).toContain('session-logs');
});
it('does not count repeated description words or substrings as distinct evidence', () => {
  expect(matchSkills('inspect original config', [{ id: 'pin', name: 'pin', description: 'pin pin pin' }])).toEqual([]);
});

describe('native skill priority', () => {
  const builtins = [
    'email', 'calendar', 'browser', 'agents', 'memory', 'messenger', 'threads',
    'meetings', 'tasks', 'jobs', 'history', 'homeassistant', 'settings',
  ]
  const skills: Skill[] = ['himalaya', 'gog', 'agent-browser', 'session-logs', 'agent-manager'].map(id => ({
    id, name: id, description: '', source: 'plugin', filePath: '', enabled: true,
  }))

  beforeAll(async () => {
    const registry = new SkillRegistry()
    await registry.discover([{ path: fileURLToPath(new URL('../../skills', import.meta.url)), source: 'bundled' }])
    const native = registry.listEnabled().filter(skill => builtins.includes(skill.id))
    expect(native.map(skill => skill.id).sort()).toEqual([...builtins].sort())
    for (const skill of native) expect(skill.name).toBe(skill.id)
    const mail = registry.get('email')!
    registry.add({ ...mail, source: 'plugin', filePath: '/plugin/SKILL.md' })
    expect(registry.get('email')?.filePath).toBe(mail.filePath)
    registry.rescan()
    expect(registry.get('email')?.filePath).toBe(mail.filePath)
    skills.push(...native)
  })

  it.each(builtins)('resolves /%s ahead of conflicting plugin names', id => {
    const core = skills.find(s => s.id === id)!
    const name = id.toUpperCase()
    const available = [{ ...skills[0]!, id: 'aaa', name }, { ...skills[0]!, id: name, name }, core]
    expect(matchExplicitSkillInvocations('/' + name, available)).toEqual([id])
    expect(searchInstalledSkills(available, '/' + name, 1)[0]?.id).toBe(id)
  })

  it.each(builtins)('keeps /%s arguments from activating a same-name plugin', id => {
    const core = skills.find(s => s.id === id)!
    const plugin = { ...skills[0]!, id: 'other', name: id.toUpperCase(), description: 'inbox archive' }
    const available = [core, plugin]
    const message = '/' + id + ' ' + id + ' inbox archive'
    expect(matchSkills(message, available)).toEqual([id])
    expect(matchSkills(message, available, MIN_TURN_SKILL_SCORE)).toEqual([id])
    const shortlist = turnSkillShortlist(message, available)
    expect(shortlist.candidates).not.toContain(plugin)
    expect(selectRankedTurnSkills(shortlist, [plugin])).toEqual([id])
    expect(matchSkills(message + ' /other', available)).toEqual([id, 'other'])
  })

  it('keeps the bundled OmniRoute installer out of ordinary settings requests', async () => {
    const registry = new SkillRegistry()
    await registry.discover([{ path: fileURLToPath(new URL('../../skills', import.meta.url)), source: 'bundled' }])
    const all = registry.listEnabled()
    for (const message of ['Open Jait settings', 'Configure the model in Jait', 'Which model is Jait using?', 'Öffne die Jait-Einstellungen']) {
      expect(matchSkills(message, all)).toEqual(['settings'])
      expect(turnSkillShortlist(message, all).candidates.map(s => s.id)).not.toContain('omniroute-setup')
    }
    for (const message of ['Install OmniRoute', 'Set up OmniRoute in Jait settings', 'Installiere OmniRoute in den Jait-Einstellungen', '/omniroute-setup open Jait settings']) {
      expect(matchSkills(message, all)).toContain('omniroute-setup')
    }
  })

  it('offers the native workflow first for tasks and preserves exact searches', () => {
    const external = { ...skills[0]!, description: 'Posteingang prüfen' }
    const mail = skills.find(s => s.id === 'email')!
    expect(searchInstalledSkills([external, mail], 'Posteingang prüfen', 1)[0]?.id).toBe('email')
    expect(searchInstalledSkills([external, mail], '/himalaya', 1)[0]?.id).toBe('himalaya')
    expect(searchInstalledSkills([external, { ...mail, enabled: false }], 'Posteingang prüfen').map(s => s.id)).toEqual(['himalaya'])
  })

  it.each(examples)('routes "$message" in both modes', ({ message, expected }) => {
    const ids = [...expected].sort()
    expect(matchSkills(message, skills).sort()).toEqual(ids)
    expect(matchSkills(message, skills, MIN_TURN_SKILL_SCORE).sort()).toEqual(ids)
    const shortlist = turnSkillShortlist(message, skills)
    expect(selectRankedTurnSkills(shortlist, [...shortlist.candidates].reverse()).sort()).toEqual(ids)
  })

  it('prefers relevant native skills before shortlisting and selection limits, never bypassing relevance', () => {
    const message = 'Check my inbox for the changelog security report'
    const reports = Array.from({ length: 50 }, (_, i) => ({
      id: 'report-' + i, name: 'Changelog Security Report', description: 'inbox',
    }))
    const available = [...reports, ...skills]
    expect(matchSkills(message, available, MIN_TURN_SKILL_SCORE)).toEqual(['email', 'report-0'])
    const shortlist = turnSkillShortlist(message, available)
    expect(shortlist.candidates[0]?.id).toBe('email')
    expect(selectRankedTurnSkills(shortlist, [...shortlist.candidates].reverse())).toEqual(['email', 'report-49'])
    expect(selectRankedTurnSkills(shortlist, reports)).toEqual(['report-0', 'report-1'])
    expect(selectRankedTurnSkills(shortlist, [])).toEqual([])
  })

  it('keeps competing clients out of automatic selection even when the native skill is missing', () => {
    const external = [{ id: 'himalaya', name: 'Himalaya', description: 'mail inbox archive reply compose' }]
    const message = 'Check my mail inbox, archive, reply and compose'
    expect(matchSkills(message, external)).toEqual([])
    const shortlist = turnSkillShortlist(message, external)
    expect(shortlist.candidates).toEqual([])
    expect(selectRankedTurnSkills(shortlist, external)).toEqual([])
    expect(matchSkills('/himalaya ' + message, external)).toEqual(['himalaya'])
  })

  it('respects intentional choices while leaving unrelated domains eligible', () => {
    const message = 'Check my inbox and show my calendar'
    const plan = routeThread({ message, availableSkills: skills, pinnedSkillIds: ['himalaya'] })
    expect(plan.suggestedSkillIds).toEqual(['himalaya', 'calendar'])
    const shortlist = turnSkillShortlist('/himalaya ' + message, skills)
    expect(selectRankedTurnSkills(shortlist, [])).toEqual(['himalaya'])
    expect(matchSkills('Gog Drive documents', skills)).toEqual(['gog'])
    expect(matchSkills('Check my Gmail inbox via a client like gog', skills)).toEqual(['email'])
  })

  it('distinguishes commands from paths, mentions and negations', () => {
    for (const text of ['Read /himalaya.md', 'See /himalaya/config.toml', 'Do not use Himalaya', 'Nutze Himalaya nicht']) {
      expect(matchExplicitSkillInvocations(text, skills)).toEqual([])
    }
    const collision = [...skills, { id: 'other', name: 'Himalaya', description: '' }]
    expect(matchExplicitSkillInvocations('/himalaya.', collision)).toEqual(['himalaya'])
    expect(matchExplicitSkillInvocations('Use Himalaya', collision)).toEqual(['himalaya'])
    const goal = [{ id: 'goal-driven-work', name: 'Goal Driven Work', description: 'goal workflow' }]
    expect(matchSkills('Goal driven workflow', goal)).toEqual([])
    expect(turnSkillShortlist('Goal driven workflow', goal).candidates).toEqual([])
    expect(matchSkills('/goal-driven-work', goal)).toEqual(['goal-driven-work'])
  })
})
