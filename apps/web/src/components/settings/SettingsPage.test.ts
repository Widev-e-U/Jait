import { createElement, Fragment } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'

import { shouldShowProviderLoginAction } from './provider-account-actions'
import { getBackendInstanceDrafts, getJaitProviderModelRequirements, mergeApiSettingsDraft, settingsSaveErrorMessage } from './SettingsPage'
import { highlightSearchMatchHtml } from './settings-search-highlight'
import { Input } from '@/components/ui/input'

describe('highlightSearchMatch', () => {
  it('wraps matching settings search text in mark tags', () => {
    const markup = renderToStaticMarkup(
      createElement('span', {
        dangerouslySetInnerHTML: { __html: highlightSearchMatchHtml('OPENAI_API_KEY', 'openai') },
      }),
    )

    expect(markup).toContain('<mark')
    expect(markup).toContain('>OPENAI</mark>_API_KEY')
  })

  it('returns plain text when there is no match', () => {
    const markup = renderToStaticMarkup(
      createElement(Fragment, null, highlightSearchMatchHtml('Session archive', 'token')),
    )

    expect(markup).toBe('Session archive')
  })
})

describe('mergeApiSettingsDraft', () => {
  it('saves and clears the System One key and model without touching backends', () => {
    const saved = mergeApiSettingsDraft({ JAIT_BACKEND_INSTANCES: '[]' }, { JEV_API_KEY: 'user-key', JEV_MODEL: 'jev-latest' })
    expect(saved).toEqual({ JAIT_BACKEND_INSTANCES: '[]', JEV_API_KEY: 'user-key', JEV_MODEL: 'jev-latest' })
    expect(mergeApiSettingsDraft(saved, { JEV_API_KEY: '', JEV_MODEL: '' }).JEV_API_KEY).toBe('')
  })

  it('preserves named backend instances and legacy backend values', () => {
    const instances = '[{"id":"current"}]'
    expect(mergeApiSettingsDraft({
      JAIT_BACKEND_INSTANCES: instances,
      OPENAI_BASE_URL: 'http://legacy-openai.test/v1',
      OLLAMA_URL: 'http://legacy-ollama.test',
      OPENAI_API_KEY: 'old-key',
    }, {
      OPENAI_API_KEY: 'new-key',
    })).toEqual({
      JAIT_BACKEND_INSTANCES: instances,
      OPENAI_BASE_URL: 'http://legacy-openai.test/v1',
      OLLAMA_URL: 'http://legacy-ollama.test',
      OPENAI_API_KEY: 'new-key',
    })
  })
})

describe('getBackendInstanceDrafts', () => {
  it('migrates legacy Ollama settings into an editable instance', () => {
    expect(getBackendInstanceDrafts({
      OLLAMA_URL: 'http://gpu-server:11434',
      OLLAMA_MODEL: 'qwen3:32b',
      OLLAMA_NUM_CTX: '65536',
    }, 'ollama')).toEqual([
      {
        id: 'legacy-ollama',
        type: 'ollama',
        name: 'Local Ollama',
        baseUrl: 'http://gpu-server:11434',
        apiKey: '',
        model: 'qwen3:32b',
        numCtx: '65536',
      },
    ])
  })

  it('keeps multiple saved instances of the same backend type', () => {
    const drafts = getBackendInstanceDrafts({
      JAIT_BACKEND_INSTANCES: JSON.stringify([
        { id: 'one', type: 'ollama', name: 'One', baseUrl: 'http://one:11434' },
        { id: 'two', type: 'ollama', name: 'Two', baseUrl: 'http://two:11434' },
      ]),
    }, 'openai')

    expect(drafts.map((instance) => instance.id)).toEqual(['one', 'two'])
  })
})

describe('getJaitProviderModelRequirements', () => {
  it('reports both models as unconfigured when nothing is set', () => {
    const requirements = getJaitProviderModelRequirements({})
    expect(requirements.map((requirement) => requirement.key)).toEqual(['system-two', 'system-one'])
    expect(requirements.every((requirement) => !requirement.configured)).toBe(true)
  })

  it('counts System Two from saved backend instances or the live draft count', () => {
    expect(getJaitProviderModelRequirements({ JAIT_BACKEND_INSTANCES: '[{"id":"a"}]' })[0].configured).toBe(true)
    expect(getJaitProviderModelRequirements({}, 2)[0].configured).toBe(true)
    // Invalid JSON does not count as a configured backend.
    expect(getJaitProviderModelRequirements({ JAIT_BACKEND_INSTANCES: 'not-json' })[0].configured).toBe(false)
  })

  it('accepts any System One endpoint, including keyless local servers', () => {
    const [, systemOne] = getJaitProviderModelRequirements({ SYSTEM_ONE_BASE_URL: 'http://localhost:11434/v1' })
    expect(systemOne.configured).toBe(true)
  })

  it('falls back to the legacy Jev key for the System One model', () => {
    const [, systemOne] = getJaitProviderModelRequirements({ JEV_API_KEY: 'legacy-key' })
    expect(systemOne.configured).toBe(true)
  })

  it('prefers the explicit System One endpoint and reports what was chosen', () => {
    const [, systemOne] = getJaitProviderModelRequirements({
      SYSTEM_ONE_BASE_URL: 'https://api.openai.com/v1',
      SYSTEM_ONE_MODEL: 'gpt-4o-mini',
      JEV_API_KEY: 'legacy-key',
    })
    expect(systemOne.configured).toBe(true)
    expect(systemOne.detail).toBe('gpt-4o-mini @ https://api.openai.com/v1')
  })
})

describe('shouldShowProviderLoginAction', () => {
  it('hides login for an authenticated Codex account that supports login', () => {
    expect(shouldShowProviderLoginAction({
      login: true,
      logout: true,
      deviceCode: false,
      authenticated: true,
    })).toBe(false)
  })

  it('shows login for a signed-out account that supports login', () => {
    expect(shouldShowProviderLoginAction({
      login: true,
      logout: false,
      deviceCode: false,
      authenticated: false,
    })).toBe(true)
  })

  it('hides login while a provider refresh is running so it cannot flash on load', () => {
    const signedOut = { login: true, logout: false, deviceCode: false, authenticated: false }
    expect(shouldShowProviderLoginAction(signedOut, true)).toBe(false)
    expect(shouldShowProviderLoginAction(
      { login: true, logout: false, deviceCode: false, authenticated: null },
      true,
    )).toBe(false)
    expect(shouldShowProviderLoginAction(signedOut, false)).toBe(true)
  })
})

describe('settings input password-manager safeguards', () => {
  it('opts in to the major password-manager ignore attributes', () => {
    const markup = renderToStaticMarkup(createElement(Input, { ignorePasswordManagers: true }))

    expect(markup).toMatch(/autocomplete="off"/i)
    expect(markup).toContain('data-lpignore="true"')
    expect(markup).toContain('data-1p-ignore="true"')
    expect(markup).toContain('data-bwignore="true"')
    expect(markup).toContain('data-form-type="other"')
  })

  it('keeps intentional autocomplete values and leaves other inputs unchanged', () => {
    const intentional = renderToStaticMarkup(createElement(Input, {
      ignorePasswordManagers: true,
      autoComplete: 'current-password',
    }))
    const ordinary = renderToStaticMarkup(createElement(Input, {}))

    expect(intentional).toMatch(/autocomplete="current-password"/i)
    expect(ordinary).not.toContain('data-bwignore')
    expect(ordinary).not.toMatch(/autocomplete=/i)
  })
})

describe('settingsSaveErrorMessage', () => {
  it('keeps the gateway reason and tells the user their edits are preserved', () => {
    expect(settingsSaveErrorMessage(new Error('HTTP 500: database is locked'))).toBe(
      'Could not save API settings. HTTP 500: database is locked. Your edits are preserved.',
    )
  })

  it('offers a useful fallback when no reason is available', () => {
    expect(settingsSaveErrorMessage(null)).toContain('Check the gateway connection and try again')
  })
})
