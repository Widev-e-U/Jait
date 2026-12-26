import { describe, expect, it } from 'vitest'
import {
  extractTabularJson,
  isCompactPrimitiveArray,
  isMachineIdentifier,
  parseToolJsonOutput,
  summarizeJsonShape,
  tryParseNestedJsonString,
} from './tool-json-output'

describe('parseToolJsonOutput', () => {
  it('parses complete JSON objects and arrays with pretty raw output', () => {
    const parsed = parseToolJsonOutput('{"ok":true,"count":3,"tags":["alpha","beta"]}')
    expect(parsed).toEqual({
      kind: 'complete',
      value: { ok: true, count: 3, tags: ['alpha', 'beta'] },
      rawJsonText: JSON.stringify({ ok: true, count: 3, tags: ['alpha', 'beta'] }, null, 2),
    })

    const arr = parseToolJsonOutput('[{"id":1,"name":"One"},{"id":2,"name":"Two"}]')
    expect(arr?.kind).toBe('complete')
    expect(arr?.value).toEqual([{ id: 1, name: 'One' }, { id: 2, name: 'Two' }])
  })

  it('unwraps JSON read from files with Showing lines and no-newline wrappers', () => {
    const output = [
      'Showing lines 1-1 of 1',
      '{"name":"jait_terminal","description":"Run a command","parameters":{"required":["command"],"type":"object"}}',
      '(no newline at end of file)',
    ].join('\n')

    const parsed = parseToolJsonOutput(output)
    expect(parsed?.kind).toBe('prefixed')
    expect(parsed?.sourceLabel).toBe('Lines 1–1 of 1')
    expect(parsed?.value).toEqual({
      name: 'jait_terminal',
      description: 'Run a command',
      parameters: { required: ['command'], type: 'object' },
    })
  })

  it('unwraps line-numbered JSON read with Read text file header', () => {
    const output = [
      'Read text file `/home/jakob/jait/packages/gateway-rust/native-coverage.json`.',
      '1|{',
      '2|  "format": 1,',
      '3|  "inventory": "tests/contract/coverage.json"',
      '4|}',
    ].join('\n')

    const parsed = parseToolJsonOutput(output)
    expect(parsed?.kind).toBe('prefixed')
    expect(parsed?.sourceLabel).toBe('native-coverage.json')
    expect(parsed?.value).toEqual({
      format: 1,
      inventory: 'tests/contract/coverage.json',
    })
  })

  it('recovers suffix-truncated JSON previews cleanly', () => {
    const truncated = '{"columns":["id","name"],"rows":[{"id":"1","name":"Alpha"},{"id":"2","name":"Be'
    const parsed = parseToolJsonOutput(truncated)
    expect(parsed?.kind).toBe('partial')
    expect(parsed?.truncatedEnd).toBe(true)
    expect(parsed?.value).toEqual({
      columns: ['id', 'name'],
      rows: [
        { id: '1', name: 'Alpha' },
        { id: '2', name: 'Be…' },
      ],
    })
  })

  it('drops incomplete trailing keys and primitives when repairing suffix-truncated JSON', () => {
    const cutKey = '{"status":"healthy","latencyMs":42,"unfinishedK'
    expect(parseToolJsonOutput(cutKey)?.value).toEqual({ status: 'healthy', latencyMs: 42 })

    const cutBool = '{"status":"healthy","enabled":tru'
    expect(parseToolJsonOutput(cutBool)?.value).toEqual({ status: 'healthy' })
  })

  it('recovers mid-slice context.read JSON excerpts without losing nested structure', () => {
    const slice = 'tio":0.1033125},"contextAccounting":{"promptTokens":14200,"usageSummary":{"durationMs":1840}}}'
    const parsed = parseToolJsonOutput(slice)
    expect(parsed?.kind).toBe('partial')
    expect(parsed?.truncatedStart).toBe(true)
    expect(parsed?.value).toEqual({
      '…tio': 0.1033125,
      contextAccounting: {
        promptTokens: 14200,
        usageSummary: { durationMs: 1840 },
      },
    })
  })

  it('recovers mid-slice JSON starting inside a cut-off string value and truncated at the end', () => {
    const slice = 'e7a17ae4d","tool":"context.read","originalChars":49304,"data":{"truncated":true,"preview":"hi'
    const parsed = parseToolJsonOutput(slice)
    expect(parsed?.kind).toBe('partial')
    expect(parsed?.truncatedStart).toBe(true)
    expect(parsed?.truncatedEnd).toBe(true)
    expect(parsed?.value).toEqual({
      tool: 'context.read',
      originalChars: 49304,
      data: { truncated: true, preview: 'hi…' },
    })
  })

  it('never misclassifies plain text, file lists, SQL messages, logs, or source code as JSON', () => {
    expect(parseToolJsonOutput('Returned 30 row(s) from the session database.')).toBeNull()
    expect(parseToolJsonOutput('📁 components\n📄 tool-call-body.ts')).toBeNull()
    expect(parseToolJsonOutput('Showing lines 1-3 of 3\nexport function foo() {\n  return { a: 1 }\n}')).toBeNull()
    expect(parseToolJsonOutput('const config = { "port": 3000 }; console.log(config)')).toBeNull()
    expect(parseToolJsonOutput('some prose text, "key": "value"')).toBeNull()
    // Bare fragment with no complete key-value pair stays raw text
    expect(parseToolJsonOutput('tio":0.1033125},"contextAccounting":')).toBeNull()
  })
})

describe('tabular and structural JSON helpers', () => {
  it('detects explicit { columns, rows } tabular JSON with scalar metadata', () => {
    const table = extractTabularJson({
      columns: ['provider', 'sessions'],
      rows: [
        { provider: 'codex', sessions: 177 },
        { provider: 'antigravity', sessions: 24 },
      ],
      rowCount: 2,
      truncated: false,
    })
    expect(table).toEqual({
      columns: ['provider', 'sessions'],
      rows: [
        { provider: 'codex', sessions: 177 },
        { provider: 'antigravity', sessions: 24 },
      ],
      meta: { rowCount: 2, truncated: false },
    })
    expect(summarizeJsonShape({
      columns: ['provider', 'sessions'],
      rows: [{ provider: 'codex', sessions: 177 }],
    })).toBe('1 row · 2 cols')
  })

  it('detects uniform arrays of flat objects as tables while keeping tool_reference arrays as cards', () => {
    const table = extractTabularJson([
      { name: 'gateway', port: 3001, healthy: true },
      { name: 'web', port: 5173, healthy: true },
    ])
    expect(table?.columns).toEqual(['name', 'port', 'healthy'])
    expect(table?.rows).toHaveLength(2)

    expect(extractTabularJson([
      { type: 'tool_reference', tool_name: 'mcp__jait__ssh_run' },
      { type: 'other', tool_name: 'raw_name' },
    ])).toBeNull()
  })

  it('recognizes compact primitive arrays, nested JSON strings, and machine identifiers', () => {
    expect(isCompactPrimitiveArray(['command', 'timeout', 'isBackground'])).toBe(true)
    expect(isCompactPrimitiveArray([{ a: 1 }])).toBe(false)

    expect(tryParseNestedJsonString('{"provider":"codex","active":true}')?.value).toEqual({
      provider: 'codex',
      active: true,
    })
    expect(tryParseNestedJsonString('plain text')).toBeNull()

    expect(isMachineIdentifier('c323d8fbb7ea623b7ad1acfdeb021c181f1f0477dba43ca964f576e2f03a4daa')).toBe(true)
    expect(isMachineIdentifier('term-01a2a302-acb8-79c1-92db-0a8684038c29')).toBe(true)
    expect(isMachineIdentifier('apps/web/src/lib/tool-json-output.ts')).toBe(true)
    expect(isMachineIdentifier('Returned 30 row(s)')).toBe(false)
  })
})
