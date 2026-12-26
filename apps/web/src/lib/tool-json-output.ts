/**
 * Detection, tolerant recovery, and structural classification of JSON payloads
 * inside tool call outputs so every provider renders JSON in a consistent,
 * UI-friendly view without misclassifying code, logs, or prose.
 */

export interface ParsedToolJsonOutput {
  value: unknown
  /**
   * - `complete`: exact JSON object or array
   * - `prefixed`: exact JSON unwrapped from a read header / line-number gutter
   * - `partial`: recovered from a suffix-truncated or mid-slice JSON excerpt
   */
  kind: 'complete' | 'prefixed' | 'partial'
  /** Optional header caption stripped before JSON (e.g. "Lines 1–1 of 1") */
  sourceLabel?: string
  /** True when the excerpt begins mid-JSON (e.g. context.read offset slice) */
  truncatedStart?: boolean
  /** True when the excerpt ends mid-JSON (e.g. truncated preview or page end) */
  truncatedEnd?: boolean
  /** Pretty-printed JSON for complete/prefixed payloads, or raw text for partial excerpts */
  rawJsonText: string
}

export interface TabularJsonData {
  columns: string[]
  rows: Array<Record<string, unknown>>
  /** Optional extra scalar metadata fields from a `{ columns, rows, ... }` wrapper */
  meta?: Record<string, unknown>
}

const READ_SHOWING_LINES_RE = /^Showing lines\s+(\d+)\s*-\s*(\d+)\s+of\s+(\d+)\s*$/i
const READ_FILE_HEADER_RE = /^Read text file\s+`([^`]+)`\.?\s*$/i
const LINES_ABOVE_RE = /^\(\d+\s+line\(s\)\s+above\)\s*$/i
const TRAILING_NOTE_RE = /^(?:\(no newline at end of file\)|\(\d+\s+line\(s\)\s+below\)|…\s*\[truncated[^\]]*\]|\.\.\.\s*\[truncated[^\]]*\])$/i
const LINE_GUTTER_PIPE_RE = /^\s*\d+\|/
const LINE_GUTTER_COLON_RE = /^\s*\d+:\s?/
const TRAILING_TRUNCATION_MARKER_RE = /(?:\s*(?:…|\.\.\.)\s*\[truncated[^\]]*\]|\s*\[truncated[^\]]*\])\s*$/i

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
}

function isJsonContainer(value: unknown): value is Record<string, unknown> | unknown[] {
  return value !== null && typeof value === 'object'
}

function isNonEmptyContainer(value: unknown): boolean {
  if (Array.isArray(value)) return value.length > 0
  if (isPlainObject(value)) return Object.keys(value).length > 0
  return false
}

function tryParseExactContainer(raw: string): Record<string, unknown> | unknown[] | null {
  const trimmed = raw.trim()
  if (!trimmed) return null
  const first = trimmed[0]
  const last = trimmed[trimmed.length - 1]
  if (!((first === '{' && last === '}') || (first === '[' && last === ']'))) return null
  try {
    const parsed = JSON.parse(trimmed) as unknown
    return isJsonContainer(parsed) ? parsed : null
  } catch {
    return null
  }
}

function baseNameOf(pathValue: string): string {
  const segments = pathValue.split(/[\\/]/)
  return segments[segments.length - 1] || pathValue
}

function stripLineNumbers(lines: string[]): string[] | null {
  const nonEmpty = lines.filter((line) => line.trim().length > 0)
  if (nonEmpty.length === 0) return null
  if (nonEmpty.every((line) => LINE_GUTTER_PIPE_RE.test(line))) {
    return lines.map((line) => line.replace(LINE_GUTTER_PIPE_RE, ''))
  }
  if (nonEmpty.every((line) => LINE_GUTTER_COLON_RE.test(line))) {
    return lines.map((line) => line.replace(LINE_GUTTER_COLON_RE, ''))
  }
  return null
}

function unwrapPrefixedLines(raw: string): {
  body: string
  sourceLabel?: string
  strippedHeader: boolean
} | null {
  const normalized = raw.replace(/\r\n/g, '\n')
  const lines = normalized.split('\n')
  if (lines.length < 2) return null

  let start = 0
  let end = lines.length
  const labels: string[] = []
  let strippedHeader = false

  // Trim blank lines around header/footer
  while (start < end && !lines[start].trim()) start++
  while (end > start && !lines[end - 1].trim()) end--

  // Known file-read headers
  if (start < end) {
    const first = lines[start].trim()
    const showingMatch = READ_SHOWING_LINES_RE.exec(first)
    if (showingMatch) {
      labels.push(`Lines ${showingMatch[1]}–${showingMatch[2]} of ${showingMatch[3]}`)
      start++
      strippedHeader = true
    } else {
      const readFileMatch = READ_FILE_HEADER_RE.exec(first)
      if (readFileMatch) {
        labels.push(baseNameOf(readFileMatch[1]))
        start++
        strippedHeader = true
      }
    }
  }

  if (start < end && LINES_ABOVE_RE.test(lines[start].trim())) {
    start++
    strippedHeader = true
  }

  // Known trailing read/truncation notes
  while (end > start && TRAILING_NOTE_RE.test(lines[end - 1].trim())) {
    end--
    strippedHeader = true
  }

  // Also allow a single concise non-JSON caption line directly before `{` or `[`
  if (!strippedHeader && start + 1 < end) {
    const firstLine = lines[start].trim()
    const secondLine = lines[start + 1].trim()
    const looksLikeLeadIn = firstLine.length <= 160
      && !firstLine.startsWith('{')
      && !firstLine.startsWith('[')
      && (secondLine.startsWith('{') || secondLine.startsWith('['))
      // Exclude code statements / comments that precede a block
      && !/[;{}=()]$/.test(firstLine)
    if (looksLikeLeadIn) {
      labels.push(firstLine.replace(/:\s*$/, ''))
      start++
      strippedHeader = true
    }
  }

  if (!strippedHeader) return null

  const slice = lines.slice(start, end)
  const withoutNumbers = stripLineNumbers(slice)
  const body = (withoutNumbers ?? slice).join('\n').trim()
  if (!body) return null

  return {
    body,
    sourceLabel: labels.length > 0 ? labels.join(' · ') : undefined,
    strippedHeader: true,
  }
}

/**
 * Strictly scan a JSON prefix that starts with `{` or `[` and repair suffix
 * truncation (unclosed string, trailing incomplete key/primitive, trailing
 * comma, unclosed containers). Returns `null` if any non-JSON syntax appears.
 */
function repairSuffixTruncatedJson(raw: string): Record<string, unknown> | unknown[] | null {
  const cleaned = raw.trim().replace(TRAILING_TRUNCATION_MARKER_RE, '').trimEnd()
  if (!cleaned) return null
  if (cleaned[0] !== '{' && cleaned[0] !== '[') return null

  type Container = {
    kind: '{' | '['
    /** Index in `cleaned` right before the current entry/element started (including any preceding comma) */
    entryStart: number
    /** True while expecting a key or `}` inside an object */
    expectKey: boolean
    /** True right after a key string, expecting `:` */
    expectColon: boolean
    /** True when expecting a value (after `[`, `,`, or `:`) */
    expectValue: boolean
    /** True after a complete value, expecting `,` or closer */
    afterValue: boolean
  }

  const stack: Container[] = []
  let i = 0
  const n = cleaned.length

  const skipWs = () => {
    while (i < n && (cleaned[i] === ' ' || cleaned[i] === '\t' || cleaned[i] === '\n' || cleaned[i] === '\r')) i++
  }

  const pushContainer = (kind: '{' | '[', pos: number) => {
    stack.push({
      kind,
      entryStart: pos + 1,
      expectKey: kind === '{',
      expectColon: false,
      expectValue: kind === '[',
      afterValue: false,
    })
  }

  pushContainer(cleaned[0] as '{' | '[', 0)
  i = 1

  let inString = false
  let stringStart = -1
  let stringIsKey = false
  let inPrimitiveStart = -1

  while (i < n) {
    skipWs()
    if (i >= n) break

    const top = stack[stack.length - 1]
    if (!top) {
      // Extra trailing tokens after root closed — not a suffix-truncated JSON document
      return null
    }

    const ch = cleaned[i]

    if (top.kind === '{' && top.expectKey) {
      if (ch === '}') {
        stack.pop()
        i++
        const parent = stack[stack.length - 1]
        if (parent) {
          parent.expectValue = false
          parent.afterValue = true
        }
        continue
      }
      if (ch !== '"') return null
      stringStart = i
      stringIsKey = true
      inString = true
      i++
      while (i < n) {
        const c = cleaned[i]
        if (c === '\\') {
          i += 2
          continue
        }
        if (c === '"') {
          inString = false
          i++
          break
        }
        if (c === '\n' || c === '\r') return null
        i++
      }
      if (inString) break
      top.expectKey = false
      top.expectColon = true
      continue
    }

    if (top.kind === '{' && top.expectColon) {
      if (ch !== ':') return null
      i++
      top.expectColon = false
      top.expectValue = true
      continue
    }

    if (top.afterValue) {
      if (ch === ',') {
        top.entryStart = i
        i++
        top.afterValue = false
        if (top.kind === '{') top.expectKey = true
        else top.expectValue = true
        continue
      }
      if ((top.kind === '{' && ch === '}') || (top.kind === '[' && ch === ']')) {
        stack.pop()
        i++
        const parent = stack[stack.length - 1]
        if (parent) {
          parent.expectValue = false
          parent.afterValue = true
        }
        continue
      }
      return null
    }

    if (top.expectValue) {
      if (top.kind === '[' && ch === ']') {
        stack.pop()
        i++
        const parent = stack[stack.length - 1]
        if (parent) {
          parent.expectValue = false
          parent.afterValue = true
        }
        continue
      }

      if (ch === '{' || ch === '[') {
        pushContainer(ch, i)
        i++
        continue
      }

      if (ch === '"') {
        stringStart = i
        stringIsKey = false
        inString = true
        i++
        while (i < n) {
          const c = cleaned[i]
          if (c === '\\') {
            i += 2
            continue
          }
          if (c === '"') {
            inString = false
            i++
            break
          }
          if (c === '\n' || c === '\r') return null
          i++
        }
        if (inString) break
        top.expectValue = false
        top.afterValue = true
        continue
      }

      // Primitive: number, true, false, null
      if (ch === '-' || (ch >= '0' && ch <= '9') || ch === 't' || ch === 'f' || ch === 'n') {
        const start = i
        while (i < n && !/[\s,\]}]/.test(cleaned[i])) i++
        const token = cleaned.slice(start, i)
        const atEnd = i >= n
        const isComplete = token === 'true'
          || token === 'false'
          || token === 'null'
          || /^-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?$/.test(token)
        if (isComplete) {
          top.expectValue = false
          top.afterValue = true
          continue
        }
        if (atEnd) {
          const isValidPrefix = 'true'.startsWith(token)
            || 'false'.startsWith(token)
            || 'null'.startsWith(token)
            || /^-?(?:\d+\.?|\d*\.\d+|\d+(?:\.\d+)?[eE][+-]?\d*)?$/.test(token)
          if (!isValidPrefix) return null
          inPrimitiveStart = start
          break
        }
        return null
      }

      return null
    }

    return null
  }

  // If stack is empty, complete JSON would already have been parsed by Stage 1
  if (stack.length === 0) return null

  const top = stack[stack.length - 1]
  let repaired: string

  if (inString) {
    if (stringIsKey) {
      // Drop incomplete object key (and preceding comma if any)
      repaired = cleaned.slice(0, top.entryStart)
    } else {
      // Close the open value string cleanly (dropping any trailing lone backslash or incomplete \uXXXX escape)
      let slice = cleaned
      const trailingEscape = /\\(?:u[0-9a-fA-F]{0,3})?$/.exec(slice)
      if (trailingEscape) {
        // Count preceding backslashes to make sure this backslash isn't escaped itself
        const slashStart = slice.length - trailingEscape[0].length
        let backslashes = 0
        for (let k = slashStart - 1; k >= stringStart && slice[k] === '\\'; k--) backslashes++
        if (backslashes % 2 === 0) {
          slice = slice.slice(0, slashStart)
        }
      }
      repaired = `${slice}…"`
    }
  } else if (inPrimitiveStart !== -1) {
    repaired = cleaned.slice(0, top.entryStart)
  } else if (top.kind === '{' && (top.expectColon || top.expectValue)) {
    // Key was written (maybe with `:`), but no value yet — drop that incomplete entry
    repaired = cleaned.slice(0, top.entryStart)
  } else if (top.kind === '{' && top.expectKey) {
    // Trailing comma or empty object start
    repaired = cleaned.slice(0, top.entryStart)
  } else if (top.kind === '[' && top.expectValue) {
    // Trailing comma or empty array start
    repaired = cleaned.slice(0, top.entryStart)
  } else {
    repaired = cleaned
  }

  // Close open containers in reverse order
  let closing = ''
  for (let s = stack.length - 1; s >= 0; s--) {
    closing += stack[s].kind === '{' ? '}' : ']'
  }

  try {
    const parsed = JSON.parse(repaired + closing) as unknown
    return isJsonContainer(parsed) && isNonEmptyContainer(parsed) ? parsed : null
  } catch {
    return null
  }
}

interface ScannedToken<T> {
  value: T
  nextIndex: number
  truncated?: boolean
}

function scanJsonString(raw: string, start: number): ScannedToken<string> | null {
  if (raw[start] !== '"') return null
  let i = start + 1
  const n = raw.length
  while (i < n) {
    const ch = raw[i]
    if (ch === '\\') {
      if (i + 1 >= n) break
      i += 2
      continue
    }
    if (ch === '"') {
      try {
        const parsed = JSON.parse(raw.slice(start, i + 1)) as string
        return { value: parsed, nextIndex: i + 1 }
      } catch {
        return null
      }
    }
    if (ch === '\n' || ch === '\r') return null
    i++
  }
  // Unterminated string at end of slice
  let slice = raw.slice(start)
  slice = slice.replace(/\\(?:u[0-9a-fA-F]{0,3})?$/, '')
  try {
    const parsed = JSON.parse(`${slice}…"`) as string
    return { value: parsed, nextIndex: n, truncated: true }
  } catch {
    return null
  }
}

function scanJsonValue(raw: string, start: number): ScannedToken<unknown> | null {
  const n = raw.length
  let i = start
  while (i < n && /\s/.test(raw[i])) i++
  if (i >= n) return null

  const ch = raw[i]
  if (ch === '"') return scanJsonString(raw, i)

  if (ch === '{' || ch === '[') {
    // Walk to matching closing delimiter (respecting strings)
    const stack: Array<'{' | '['> = [ch]
    let j = i + 1
    let inStr = false
    while (j < n && stack.length > 0) {
      const c = raw[j]
      if (inStr) {
        if (c === '\\') {
          j += 2
          continue
        }
        if (c === '"') inStr = false
        j++
        continue
      }
      if (c === '"') {
        inStr = true
      } else if (c === '{' || c === '[') {
        stack.push(c)
      } else if (c === '}' || c === ']') {
        const open = stack[stack.length - 1]
        if ((open === '{' && c === '}') || (open === '[' && c === ']')) {
          stack.pop()
        } else {
          return null
        }
      }
      j++
    }

    if (stack.length === 0) {
      const parsed = tryParseExactContainer(raw.slice(i, j))
      return parsed ? { value: parsed, nextIndex: j } : null
    }
    // Truncated container at end of slice
    const repaired = repairSuffixTruncatedJson(raw.slice(i))
    return repaired ? { value: repaired, nextIndex: n, truncated: true } : null
  }

  // Primitive: boolean, null, number
  let j = i
  while (j < n && !/[\s,\]}]/.test(raw[j])) j++
  const token = raw.slice(i, j)
  if (token === 'true') return { value: true, nextIndex: j }
  if (token === 'false') return { value: false, nextIndex: j }
  if (token === 'null') return { value: null, nextIndex: j }
  if (/^-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?$/.test(token)) {
    return { value: Number(token), nextIndex: j }
  }
  return null
}

/**
 * Recover structured entries from a mid-slice JSON excerpt (such as a paged
 * `context.read` slice like `tio":0.1033125},"contextAccounting":{"promptTokens":14200}}}`).
 *
 * Strictly validates that every character outside a single leading partial
 * fragment is valid JSON syntax, and requires at least one complete key-value
 * pair or nested JSON container so code/logs/prose are never misclassified.
 */
function parseMidSliceJson(raw: string): ParsedToolJsonOutput | null {
  const cleaned = raw.trim().replace(TRAILING_TRUNCATION_MARKER_RE, '').trimEnd()
  if (cleaned.length < 6) return null

  // Must exhibit quoted-key JSON structure or leading container delimiters
  const hasQuotedKey = /"[^"\\\r\n]{1,120}"\s*:/.test(cleaned)
  if (!hasQuotedKey) return null

  const n = cleaned.length
  let i = 0
  let truncatedStart = false
  let truncatedEnd = false
  let completeEntries = 0
  let hasContainerValue = false
  const result: Record<string, unknown> = {}
  const orderKeys = (key: string) => {
    if (!(key in result)) return key
    let suffix = 2
    while (`${key} (${suffix})` in result) suffix++
    return `${key} (${suffix})`
  }

  // Check for a cut-off leading key (`tio":0.1033125...`) or cut-off unnamed value (`abc123","offset":...`)
  const leadingPartialKey = /^([A-Za-z0-9_.-]{1,64})"\s*:/.exec(cleaned)
  if (leadingPartialKey) {
    truncatedStart = true
    const key = `…${leadingPartialKey[1]}`
    const val = scanJsonValue(cleaned, leadingPartialKey[0].length)
    if (!val) return null
    result[orderKeys(key)] = val.value
    if (isJsonContainer(val.value)) hasContainerValue = true
    if (val.truncated) truncatedEnd = true
    i = val.nextIndex
  } else if (cleaned[0] !== '"' && cleaned[0] !== ',' && cleaned[0] !== '}' && cleaned[0] !== ']' && cleaned[0] !== '{' && cleaned[0] !== '[') {
    // Cut-off leading scalar value before a delimiter like `","nextKey":` or `},"nextKey":`
    const leadMatch = /^((?:\\.|[^"{}[\]\r\n]){1,200}"|[a-z0-9.+-]{1,32})\s*(?=[,}\]])/i.exec(cleaned)
    if (!leadMatch) return null
    truncatedStart = true
    i = leadMatch[0].length
  }

  while (i < n) {
    while (i < n && /[\s,}\]]/.test(cleaned[i])) {
      if (cleaned[i] === '}' || cleaned[i] === ']' || (cleaned[i] === ',' && i === 0)) {
        truncatedStart = true
      }
      i++
    }
    if (i >= n) break

    if (cleaned[i] === '"') {
      const keyToken = scanJsonString(cleaned, i)
      if (!keyToken) return null
      if (keyToken.truncated) {
        truncatedEnd = true
        break
      }
      let j = keyToken.nextIndex
      while (j < n && /\s/.test(cleaned[j])) j++
      if (j >= n) {
        truncatedEnd = true
        break
      }
      if (cleaned[j] !== ':') return null
      j++
      while (j < n && /\s/.test(cleaned[j])) j++
      if (j >= n) {
        // Key followed by `:` right at EOF (e.g. `,"contextAccounting":`)
        truncatedEnd = true
        break
      }
      const valToken = scanJsonValue(cleaned, j)
      if (!valToken) {
        // Trailing incomplete primitive right at EOF (e.g. `,"enabled":tru`)
        const rest = cleaned.slice(j).trim()
        if (rest.length <= 16 && /^[a-z0-9.+-]+$/i.test(rest)) {
          truncatedEnd = true
          break
        }
        return null
      }
      result[orderKeys(keyToken.value)] = valToken.value
      completeEntries++
      if (isJsonContainer(valToken.value)) hasContainerValue = true
      if (valToken.truncated) {
        truncatedEnd = true
        break
      }
      i = valToken.nextIndex
      continue
    }

    // Standalone JSON object/array inside a sliced array (`},{"id":2},...`)
    if (cleaned[i] === '{' || cleaned[i] === '[') {
      const valToken = scanJsonValue(cleaned, i)
      if (!valToken) return null
      if (isPlainObject(valToken.value) && Object.keys(result).length === 0) {
        Object.assign(result, valToken.value)
        completeEntries += Object.keys(valToken.value).length
      } else {
        result[orderKeys(`item_${Object.keys(result).length + 1}`)] = valToken.value
        completeEntries++
      }
      hasContainerValue = true
      if (valToken.truncated) {
        truncatedEnd = true
        break
      }
      i = valToken.nextIndex
      continue
    }

    // Any unexpected non-JSON syntax aborts immediately
    return null
  }

  // Require substantive structured content (at least 1 complete key-value pair,
  // or a nested container, or >= 2 recovered entries)
  const totalEntries = Object.keys(result).length
  if (totalEntries === 0) return null
  if (completeEntries === 0 && !hasContainerValue) return null

  return {
    value: result,
    kind: 'partial',
    truncatedStart: truncatedStart || undefined,
    truncatedEnd: truncatedEnd || undefined,
    rawJsonText: raw,
  }
}

/**
 * Parse a tool output string as JSON when it is:
 * 1. Exact complete JSON (`{...}` or `[...]`)
 * 2. JSON wrapped in a file-read header (`Showing lines 1-1 of 1`, line numbers, etc.)
 * 3. Suffix-truncated JSON (`{"columns":[...],"rows":[...`)
 * 4. A mid-slice JSON excerpt (`tio":0.1033125},"contextAccounting":{...}}}`)
 *
 * Returns `null` for plain text, logs, diffs, file listings, and source code.
 */
export function parseToolJsonOutput(output: string): ParsedToolJsonOutput | null {
  if (!output || !output.trim()) return null

  // 1. Complete JSON object or array
  const exact = tryParseExactContainer(output)
  if (exact) {
    return {
      value: exact,
      kind: 'complete',
      rawJsonText: JSON.stringify(exact, null, 2),
    }
  }

  // 2. Prefixed / line-numbered JSON (e.g. read_file on .json files)
  const unwrapped = unwrapPrefixedLines(output)
  if (unwrapped) {
    const exactBody = tryParseExactContainer(unwrapped.body)
    if (exactBody) {
      return {
        value: exactBody,
        kind: 'prefixed',
        sourceLabel: unwrapped.sourceLabel,
        rawJsonText: JSON.stringify(exactBody, null, 2),
      }
    }
    const suffixBody = repairSuffixTruncatedJson(unwrapped.body)
    if (suffixBody) {
      return {
        value: suffixBody,
        kind: 'partial',
        sourceLabel: unwrapped.sourceLabel,
        truncatedEnd: true,
        rawJsonText: output,
      }
    }
    const midBody = parseMidSliceJson(unwrapped.body)
    if (midBody) {
      return {
        ...midBody,
        sourceLabel: unwrapped.sourceLabel,
        rawJsonText: output,
      }
    }
  }

  // 3. Suffix-truncated JSON
  const repaired = repairSuffixTruncatedJson(output)
  if (repaired) {
    return {
      value: repaired,
      kind: 'partial',
      truncatedEnd: true,
      rawJsonText: output,
    }
  }

  // 4. Mid-slice JSON excerpt (e.g. context.read slices)
  return parseMidSliceJson(output)
}

/**
 * Parse a nested string value inside a JSON structure when that string itself
 * holds a JSON object/array or recoverable JSON excerpt (e.g. `metadata`, `preview`).
 */
export function tryParseNestedJsonString(value: string): ParsedToolJsonOutput | null {
  const trimmed = value.trim()
  if (trimmed.length < 4) return null
  if (trimmed[0] === '{' || trimmed[0] === '[') {
    const exact = tryParseExactContainer(trimmed)
    if (exact && isNonEmptyContainer(exact)) {
      return { value: exact, kind: 'complete', rawJsonText: JSON.stringify(exact, null, 2) }
    }
    const repaired = repairSuffixTruncatedJson(trimmed)
    if (repaired) {
      return { value: repaired, kind: 'partial', truncatedEnd: true, rawJsonText: value }
    }
  }
  return null
}

function isSimpleTableCell(value: unknown): boolean {
  if (value == null || typeof value === 'string' || typeof value === 'number' || typeof value === 'boolean') return true
  if (Array.isArray(value) && value.length <= 4 && value.every((v) => v == null || typeof v !== 'object')) return true
  return false
}

/**
 * Detect tabular JSON shapes that read much better as a compact table than
 * stacked key-value cards:
 * 1. `{ columns: string[], rows: Record<string, unknown>[], ... }` (SQL/tabular results)
 * 2. Uniform array of 2+ flat plain objects (2..8 shared columns)
 */
export function extractTabularJson(value: unknown): TabularJsonData | null {
  // Shape 1: explicit `{ columns, rows }`
  if (isPlainObject(value) && Array.isArray(value.columns) && Array.isArray(value.rows)) {
    const columns = value.columns.filter((col): col is string => typeof col === 'string' && col.trim().length > 0)
    if (columns.length > 0 && columns.length <= 10) {
      const objectRows = value.rows.filter(isPlainObject)
      if (objectRows.length > 0 && objectRows.length === value.rows.length) {
        const metaEntries = Object.entries(value).filter(
          ([key, entry]) => key !== 'columns' && key !== 'rows' && (entry == null || typeof entry !== 'object'),
        )
        return {
          columns,
          rows: objectRows,
          meta: metaEntries.length > 0 ? Object.fromEntries(metaEntries) : undefined,
        }
      }
    }
  }

  // Shape 2: uniform array of 2+ flat plain objects
  if (!Array.isArray(value) || value.length < 2) return null
  if (!value.every(isPlainObject)) return null
  const rows = value as Array<Record<string, unknown>>
  // Preserve special tool_reference rendering (tested separately in StructuredDataView)
  if (rows.some((row) => row.type === 'tool_reference')) return null

  const keyCounts = new Map<string, number>()
  const columnOrder: string[] = []
  for (const row of rows.slice(0, 40)) {
    for (const [key, cell] of Object.entries(row)) {
      if (!isSimpleTableCell(cell)) return null
      if (!keyCounts.has(key)) columnOrder.push(key)
      keyCounts.set(key, (keyCounts.get(key) ?? 0) + 1)
    }
  }

  if (columnOrder.length < 2 || columnOrder.length > 8) return null
  // Require reasonable schema overlap so heterogeneous objects stay as cards
  const sampleCount = Math.min(rows.length, 40)
  const totalCells = sampleCount * columnOrder.length
  const presentCells = [...keyCounts.values()].reduce((sum, count) => sum + count, 0)
  if (presentCells / totalCells < 0.5) return null

  return { columns: columnOrder, rows }
}

/**
 * True when an array consists solely of short scalar values that display
 * cleaner as wrapped inline chips than stacked numbered boxes.
 */
export function isCompactPrimitiveArray(value: unknown[]): boolean {
  if (value.length === 0 || value.length > 24) return false
  return value.every((entry) => {
    if (entry === null || typeof entry === 'number' || typeof entry === 'boolean') return true
    if (typeof entry === 'string') return entry.length <= 48 && !entry.includes('\n')
    return false
  })
}

/**
 * Identify machine identifiers, hashes, UUIDs, and file paths so UI-friendly
 * views style them in monospace while keeping prose in the app UI font.
 */
export function isMachineIdentifier(value: string): boolean {
  const trimmed = value.trim()
  if (!trimmed || /\s/.test(trimmed)) return false
  // UUID or prefixed ID (e.g. term-01a2..., call_1234..., 64-char sha256)
  if (/^[0-9a-f]{16,}$/i.test(trimmed)) return true
  if (/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(trimmed)) return true
  if (/^(?:term|exec|call|msg|session|thread|run)-[0-9a-z_-]{6,}$/i.test(trimmed)) return true
  // File paths (leading /, ./, ../, or path/to/file.ext)
  if (/^(?:\/|\.\/|\.\.\/)[\w./@-]+$/.test(trimmed)) return true
  if (/^[\w.@-]+(?:\/[\w.@-]+)+(?:\.[\w-]+)?$/.test(trimmed)) return true
  return false
}

/** Compact human summary of a parsed JSON shape for the card header. */
export function summarizeJsonShape(value: unknown): string {
  const table = extractTabularJson(value)
  if (table) {
    return `${table.rows.length} ${table.rows.length === 1 ? 'row' : 'rows'} · ${table.columns.length} ${table.columns.length === 1 ? 'col' : 'cols'}`
  }
  if (Array.isArray(value)) {
    return value.length === 0 ? 'Empty list' : `${value.length} ${value.length === 1 ? 'item' : 'items'}`
  }
  if (isPlainObject(value)) {
    const count = Object.keys(value).length
    return count === 0 ? 'Empty object' : `${count} ${count === 1 ? 'field' : 'fields'}`
  }
  return ''
}
