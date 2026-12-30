import { expect, it } from 'vitest'

import { agentTemplates } from './agent-templates'
import { agentTaskPrompt, newPersonaAgentDraft } from './persona-agents'

it('offers unique editable profiles without granting access or scheduling jobs', () => {
  expect(new Set(agentTemplates.map(item => item.name)).size).toBe(agentTemplates.length)
  for (const profile of agentTemplates) {
    expect(Object.keys(profile).sort()).toEqual(['name', 'paused', 'persona', 'role'])
    expect(profile.persona).toContain('current permissions')
    expect(profile.role.trim()).toBeTruthy()
  }
})

it('includes the lifetime role and assigned specialist in a task', () => {
  const lead = { ...newPersonaAgentDraft(), ...agentTemplates[0] }
  const specialist = { ...newPersonaAgentDraft(), ...agentTemplates[1], reportsToId: lead.id }
  expect(lead.paused).toBe(true)
  expect(specialist.paused).toBe(false)
  const prompt = agentTaskPrompt(lead, 'Check updates', [lead, specialist])
  expect(prompt).toContain('Jait Lifetime Agent')
  expect(prompt).toContain('Verify their results')
  expect(prompt).toContain('Your direct reports: Device Update Coordinator')
  expect(agentTaskPrompt(lead, 'Check updates')).not.toContain(specialist.name)
})
