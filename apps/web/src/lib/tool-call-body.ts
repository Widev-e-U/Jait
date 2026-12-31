import { decodeLegacyJaitMcpToolName, parseJaitMcpToolReference, readJaitMcpToolWrapper } from '@jait/shared'
import { isSecurityToolName } from './security-tool-results'

export interface ToolCallBodyInput {
  tool: string
  args: Record<string, unknown>
  status: 'pending' | 'running' | 'success' | 'error'
  displayOutput: string
  snapshotText: string | null
  screenshotPath: string | null
  imageDataUri?: string | null
}

export type ToolCallBodyKind =
  | 'pending'
  | 'terminal'
  | 'codeMode'
  | 'browserActivity'
  | 'browserSnapshot'
  | 'browserScreenshot'
  | 'imageView'
  | 'emailView'
  | 'editDiff'
  | 'subagent'
  | 'threadList'
  | 'todoList'
  | 'questionAnswers'
  | 'output'
  | 'security'
  | 'mermaidDiagram'
  | 'jaitLink'
  | 'runningHint'
  | 'none'

function firstNonEmptyString(...values: unknown[]): string | undefined {
  for (const value of values) {
    if (typeof value === 'string' && value.trim()) return value
  }
  return undefined
}

function firstObject(...values: unknown[]): Record<string, unknown> | undefined {
  for (const value of values) {
    if (value && typeof value === 'object' && !Array.isArray(value)) return value as Record<string, unknown>
  }
  return undefined
}

function parseJsonObject(value: unknown): Record<string, unknown> | undefined {
  if (typeof value !== 'string') return undefined
  try {
    const parsed = JSON.parse(value) as unknown
    if (parsed && typeof parsed === 'object' && !Array.isArray(parsed)) {
      return parsed as Record<string, unknown>
    }
  } catch {
    // ignore malformed provider payloads
  }
  return undefined
}

function truncate(value: string, max = 80): string {
  const trimmed = value.trim()
  if (trimmed.length <= max) return trimmed
  return `${trimmed.slice(0, max - 1)}…`
}

function summarizeArgumentValue(value: unknown): string | undefined {
  if (typeof value === 'string') {
    const trimmed = value.trim()
    return trimmed ? truncate(trimmed, 48) : undefined
  }
  if (typeof value === 'number' || typeof value === 'boolean') {
    return String(value)
  }
  if (Array.isArray(value)) {
    return `${value.length} item${value.length === 1 ? '' : 's'}`
  }
  if (value && typeof value === 'object') {
    return 'object'
  }
  return undefined
}

function humanizeArgumentKey(key: string): string {
  return key
    .replace(/_/g, ' ')
    .replace(/([a-z])([A-Z])/g, '$1 $2')
    .trim()
    .toLowerCase()
}

function extractPathLikeString(value: string): string | null {
  const trimmed = value.trim()
  if (!trimmed) return null

  const directPathMatch = trimmed.match(/(?:^|[\s:(['"`])((?:\/|\.\/|\.\.\/)?(?:[\w.@-]+\/)+[\w.@-]+(?:\.[\w-]+)?)/)
  if (directPathMatch?.[1]) return directPathMatch[1]

  const fileOnlyMatch = trimmed.match(/(?:^|[\s:(['"`])((?:\/|\.\/|\.\.\/)?[\w.@-]+(?:\/[\w.@-]+)*\.[\w-]+)/)
  if (fileOnlyMatch?.[1]) return fileOnlyMatch[1]

  return null
}

function extractPathLikeStrings(value: string): string[] {
  const paths = new Set<string>()
  const pattern = /(?:^|[\s:(['"`])((?:\/|\.\/|\.\.\/)?(?:[\w.@-]+\/)+[\w.@-]+(?:\.[\w-]+)?|(?:\/|\.\/|\.\.\/)?[\w.@-]+(?:\/[\w.@-]+)*\.[\w-]+)/g
  for (const match of value.matchAll(pattern)) {
    if (match[1]?.trim()) paths.add(match[1].trim())
  }
  return [...paths]
}

function isFileReadToolName(normalizedTool: string): boolean {
  return normalizedTool === 'read' || normalizedTool === 'file.read'
}

function isImagePath(value: string): boolean {
  return /\.(?:png|jpe?g|gif|webp)$/i.test(value.trim())
}

function firstPathFromChanges(value: unknown): string | undefined {
  return pathsFromChanges(value)[0]
}

function pathsFromChanges(value: unknown): string[] {
  if (!Array.isArray(value)) return []
  const paths: string[] = []
  for (const entry of value) {
    if (!entry || typeof entry !== 'object') continue
    const path = firstNonEmptyString(
      (entry as Record<string, unknown>).path,
      (entry as Record<string, unknown>).file_path,
      (entry as Record<string, unknown>).filePath,
      (entry as Record<string, unknown>).file,
      (entry as Record<string, unknown>).filename,
    )
    if (path) paths.push(path)
  }
  return [...new Set(paths)]
}

function pathsFromUnknown(value: unknown, depth = 0): string[] {
  if (depth > 4 || value == null) return []
  if (typeof value === 'string') return extractPathLikeStrings(value)
  if (Array.isArray(value)) {
    return [...new Set(value.flatMap((entry) => pathsFromUnknown(entry, depth + 1)))]
  }
  if (typeof value !== 'object') return []

  const record = value as Record<string, unknown>
  const direct = firstNonEmptyString(
    record.path,
    record.file_path,
    record.filePath,
    record.file,
    record.filename,
    record.target_file,
    record.targetFile,
    record.relative_path,
  )
  const nestedKeys = ['changes', 'files', 'edits', 'modifiedFiles', 'modified_files', 'diffs', 'result', 'data', 'output']
  const nested = nestedKeys.flatMap((key) => pathsFromUnknown(record[key], depth + 1))
  return [...new Set([direct, ...nested].filter((path): path is string => typeof path === 'string' && path.trim().length > 0))]
}

function getInvocationObject(
  args: Record<string, unknown>,
  resultData?: Record<string, unknown>,
): Record<string, unknown> | undefined {
  return firstObject(
    args.action,
    args.input,
    args.arguments,
    args.Arguments,
    parseJsonObject(args.action),
    parseJsonObject(args.input),
    parseJsonObject(args.arguments),
    parseJsonObject(args.Arguments),
    resultData?.result,
    resultData,
    resultData?.input,
    resultData?.arguments,
    resultData?.Arguments,
    parseJsonObject(resultData?.input),
    parseJsonObject(resultData?.arguments),
    parseJsonObject(resultData?.Arguments),
    firstObject(resultData?.result)?.input,
    firstObject(resultData?.result)?.arguments,
    firstObject(resultData?.result)?.Arguments,
    parseJsonObject(firstObject(resultData?.result)?.input),
    parseJsonObject(firstObject(resultData?.result)?.arguments),
    parseJsonObject(firstObject(resultData?.result)?.Arguments),
  )
}

export function summarizeToolArguments(
  args: Record<string, unknown>,
  options?: { excludeKeys?: string[]; maxEntries?: number },
): string | null {
  const exclude = new Set(['arguments', 'Arguments', 'toolSummary', 'kind', 'password', 'secret', 'token', 'apiKey', 'api_key', 'passphrase', 'credentials', 'authToken', 'auth_token', 'secretKey', 'secret_key', ...(options?.excludeKeys ?? [])])
  const maxEntries = options?.maxEntries ?? 3
  const parts = Object.entries(args)
    .filter(([key, value]) => !exclude.has(key) && value !== undefined && value !== null && value !== '')
    .slice(0, maxEntries)
    .flatMap(([key, value]) => {
      const summary = summarizeArgumentValue(value)
      return summary ? [`${humanizeArgumentKey(key)}: ${summary}`] : []
    })

  return parts.length > 0 ? parts.join(' • ') : null
}

export function getMcpToolLabel(
  args: Record<string, unknown>,
  resultData?: Record<string, unknown>,
): { title: string | null; details: string | null } {
  const nested = getInvocationObject(args, resultData)
  const title = firstNonEmptyString(
    args.displayName,
    args.display_name,
    args.recipient_name,
    args.recipientName,
    args.title,
    args.tool,
    args.toolName,
    args.ToolName,
    args.name,
    nested?.recipient_name,
    nested?.recipientName,
    nested?.tool,
    nested?.toolName,
    nested?.ToolName,
    nested?.name,
  ) ?? null

  const detailsSource = nested ?? args
  // Identity/wrapper fields are already conveyed by the card header + icon, so
  // never repeat them inside the details line (no "tool:" / "server:" noise).
  const excludes = ['displayName', 'display_name', 'recipient_name', 'recipientName', 'tool', 'toolName', 'ToolName', 'name', 'server', 'ServerName', 'serverId', 'server_id']
  // Drop a redundant `title` that just echoes the tool identity (e.g. an MCP
  // wrapper name like "mcp.jait.file_patch"), but keep titles that carry real
  // content (e.g. a thread title the agent is creating).
  const titleValue = detailsSource.title
  if (
    detailsSource === args
    || (typeof titleValue === 'string' && (titleValue === title || isMcpToolName(titleValue)))
  ) {
    excludes.push('title')
  }
  const details = summarizeToolArguments(detailsSource, {
    excludeKeys: excludes,
    maxEntries: 4,
  })

  return { title, details }
}

export function getStoredJaitMcpWrapper(args?: Record<string, unknown>) {
  // Ordinary tool arguments can also contain server and tool fields.
  const isAntigravityMcpTitle = typeof args?.title === 'string' && args.title.startsWith('MCP Tool ')
  if (
    args?.title !== 'mcp'
    && !isAntigravityMcpTitle
    && args?.arguments == null
    && args?.Arguments == null
    && args?.args == null
    && args?.input == null
  ) return undefined
  return readJaitMcpToolWrapper(args)
}

export function getJaitMcpToolArgs(args: Record<string, unknown>): Record<string, unknown> {
  if (!getStoredJaitMcpWrapper(args)) return args
  const invocation = args.arguments ?? args.Arguments ?? args.args ?? args.input
  return firstObject(invocation) ?? parseJsonObject(invocation) ?? {}
}

export function isMcpToolName(tool: string): boolean {
  return tool === 'mcp-tool' || tool.startsWith('mcp.')
}

export function getToolFilePath(
  tool: string,
  args: Record<string, unknown>,
  resultData?: unknown,
  resultMessage?: string | null,
): string | null {
  return getToolFilePaths(tool, args, resultData, resultMessage)[0] ?? null
}

export function getToolFilePaths(
  tool: string,
  args: Record<string, unknown>,
  resultData?: unknown,
  resultMessage?: string | null,
): string[] {
  const normalizedTool = normalizeToolName(tool)
  if (normalizedTool !== 'edit' && normalizedTool !== 'file.write' && normalizedTool !== 'file.patch' && normalizedTool !== 'read' && normalizedTool !== 'file.read') {
    return []
  }

  const resultRecord = resultData && typeof resultData === 'object' && !Array.isArray(resultData)
    ? resultData as Record<string, unknown>
    : undefined
  const normalizedArgs = normalizeToolArgs(normalizedTool, args, resultRecord)
  const paths: string[] = []
  const push = (value: unknown) => {
    if (typeof value !== 'string') return
    const trimmed = value.trim()
    if (trimmed && !paths.includes(trimmed)) paths.push(trimmed)
  }

  const directPath = firstNonEmptyString(
    normalizedArgs.path,
    normalizedArgs.file_path,
    normalizedArgs.filePath,
    normalizedArgs.file,
    normalizedArgs.filename,
    normalizedArgs.target_file,
    normalizedArgs.targetFile,
    normalizedArgs.relative_path,
    normalizedArgs.name,
    normalizedArgs.title,
    firstPathFromChanges(normalizedArgs.changes),
  )
  push(directPath)

  if ((normalizedTool === 'read' || normalizedTool === 'file.read') && directPath) {
    return paths
  }

  const nested = getInvocationObject(args, resultRecord)
  const nestedPath = firstNonEmptyString(
    nested?.path,
    nested?.file_path,
    nested?.filePath,
    nested?.file,
    nested?.filename,
    nested?.target_file,
    nested?.targetFile,
    nested?.relative_path,
    nested?.name,
    nested?.title,
    firstPathFromChanges(nested?.changes),
  )
  push(nestedPath)

  for (const path of pathsFromUnknown(resultData)) push(path)
  if (resultMessage) {
    for (const path of extractPathLikeStrings(resultMessage)) push(path)
    push(extractPathLikeString(resultMessage))
  }

  return paths
}

export function getToolImagePath(
  tool: string,
  args: Record<string, unknown>,
  resultData?: Record<string, unknown>,
  resultMessage?: string | null,
): string | null {
  const normalizedTool = normalizeToolName(tool)
  // Metadata checks echo the image path without producing a preview.
  if (normalizedTool === 'file.stat') return null

  const normalizedArgs = normalizeToolArgs(normalizedTool, args, resultData)
  const nested = getInvocationObject(args, resultData)

  const directPath = firstNonEmptyString(
    resultData?.path,
    firstObject(resultData?.result)?.path,
    normalizedArgs.path,
    normalizedArgs.file_path,
    normalizedArgs.filePath,
    normalizedArgs.file,
    normalizedArgs.filename,
    nested?.path,
    nested?.file_path,
    nested?.filePath,
    nested?.file,
    nested?.filename,
  )
  if (directPath && isImagePath(directPath)) return directPath

  const outputPath = firstNonEmptyString(
    resultData?.output,
    resultData?.content,
    firstObject(resultData?.result)?.output,
    firstObject(resultData?.result)?.content,
  )
  if (outputPath && isImagePath(outputPath)) return outputPath

  const messagePath = resultMessage ? extractPathLikeString(resultMessage) : null
  if (messagePath && isImagePath(messagePath)) return messagePath

  return null
}

export function getToolImageDataUri(
  tool: string,
  _args: Record<string, unknown>,
  resultData?: Record<string, unknown>,
): string | null {
  const normalizedTool = normalizeToolName(tool)
  if (normalizedTool !== 'image.view') return null

  const dataUri = resultData?.dataUri
  if (typeof dataUri === 'string' && dataUri.startsWith('data:image/')) return dataUri

  const base64 = resultData?.base64
  if (typeof base64 === 'string' && base64.trim()) {
    const mimeType = typeof resultData?.mimeType === 'string' ? resultData.mimeType : 'image/png'
    return `data:${mimeType};base64,${base64}`
  }

  return null
}

/** Presentation only: execution names and persisted tool identities stay intact. */
export function humanizeToolName(name: string): string {
  const words = name.replace(/^(?:functions[._]|default_api:)/i, '').replace(/^mcp(?:__|[_./])/i, '')
    .replace(/([a-z0-9])([A-Z])/g, '$1 $2').replace(/[._-]+/g, ' ').trim()
  const acronyms: Record<string, string> = { ssh: 'SSH', api: 'API', url: 'URL', mcp: 'MCP', dns: 'DNS', tls: 'TLS', http: 'HTTP', github: 'GitHub', jait: 'Jait' }
  return words.split(/\s+/).map(word => acronyms[word.toLowerCase()] ?? word.charAt(0).toUpperCase() + word.slice(1)).join(' ') || 'Tool'
}

export function normalizeToolName(name: string): string {
  const reference = parseJaitMcpToolReference(name)
  if (reference) return decodeLegacyJaitMcpToolName(reference.name)
  const raw = name.replace(/^(?:functions[._]|default_api:)/i, '')
  const alias = raw.replace(/^run\s+/i, '').toLowerCase()
  if (/^mcp__.+?__diagram_render$/i.test(raw)) return 'diagram.render'
  if (alias === 'spawn_agent' || alias === 'invoke_subagent' || alias === 'task') return 'agent.spawn'
  if (alias === 'wait_agent') return 'agent.wait'
  if (alias === 'close_agent') return 'agent.close'
  if (alias === 'resume_agent') return 'agent.resume'
  if (alias === 'send_input') return 'agent.send'
  if (alias === 'run_subagent') return 'agent.run'
  if (alias === 'search_subagent') return 'agent.search'
  if (alias === 'update_steps' || alias === 'todo_write' || alias === 'todowrite' || alias === 'write_todos') return 'todo'
  if (alias === 'browser_sandbox_start') return 'browser.sandbox.start'
  if (alias === 'windows_sandbox_start') return 'windows.sandbox.start'
  if (alias === 'windows_sandbox_stop') return 'windows.sandbox.stop'
  if (alias === 'linux_desktop_sandbox_start') return 'linux.desktop.sandbox.start'
  if (alias === 'linux_desktop_sandbox_stop') return 'linux.desktop.sandbox.stop'
  if (alias === 'run_ssh') return 'run.ssh'
  if (alias === 'tools.execute') return 'execute'
  if (alias === 'run_command' || alias === 'execute_command' || alias === 'run_shell_command' || alias === 'bash' || alias === 'shell') return 'execute'
  if (alias === 'read_file' || alias === 'view_file' || alias === 'read_text_file') return 'file.read'
  if (alias === 'write_file' || alias === 'write_to_file' || alias === 'write_text_file' || alias === 'create_file') return 'file.write'
  if (alias === 'patch_file') return 'file.patch'
  if (alias === 'list_dir' || alias === 'list_directory' || alias === 'ls') return 'file.list'
  if (alias === 'edit_file' || alias === 'str_replace' || alias === 'str_replace_editor' || alias === 'apply_patch' || alias === 'multi_edit' || alias === 'replace_string_in_file' || alias === 'insert_edit_into_file' || alias === 'multiedit') return 'edit'
  if (alias === 'grep_search' || alias === 'find_by_name' || alias === 'glob' || alias === 'grep' || alias === 'ripgrep' || alias === 'search_files' || alias === 'codebase_search') return 'search'
  if (alias === 'search_web' || alias === 'web_search') return 'web.search'
  if (alias === 'fetch_url' || alias === 'web_fetch') return 'web.fetch'
  if (alias === 'ssh_session_start') return 'ssh.session.start'
  if (alias === 'ssh_session_run') return 'ssh.session.run'
  if (alias === 'ssh_session_close') return 'ssh.session.close'
  if (raw.startsWith('security_')) return raw.replace(/_/g, '.')
  if (raw.includes('.')) return raw
  const idx = raw.indexOf('_')
  return idx === -1 ? raw : raw.slice(0, idx) + '.' + raw.slice(idx + 1)
}

export function isAgentToolName(tool: string): boolean {
  const normalized = normalizeToolName(tool)
  return normalized === 'agent' || (normalized.startsWith('agent.') && !normalized.startsWith('agent.profiles'))
}

export function normalizeToolArgs(
  tool: string,
  args: Record<string, unknown>,
  resultData?: Record<string, unknown>,
): Record<string, unknown> {
  const normalizedTool = normalizeToolName(tool)
  const merged = { ...args }
  const nested = getInvocationObject(args, resultData)

  if (normalizedTool === 'edit' || normalizedTool === 'file.write' || normalizedTool === 'file.patch' || normalizedTool === 'read' || normalizedTool === 'file.read') {
    merged.path = firstNonEmptyString(
      merged.path,
      merged.Path,
      merged.file_path,
      merged.filePath,
      merged.file,
      merged.filename,
      merged.target_file,
      merged.targetFile,
      merged.TargetFile,
      merged.AbsolutePath,
      merged.relative_path,
      merged.name,
      merged.title,
      nested?.path,
      nested?.Path,
      nested?.file_path,
      nested?.filePath,
      nested?.file,
      nested?.filename,
      nested?.target_file,
      nested?.targetFile,
      nested?.TargetFile,
      nested?.AbsolutePath,
      nested?.relative_path,
      nested?.name,
      nested?.title,
      firstPathFromChanges(merged.changes),
      firstPathFromChanges(nested?.changes),
      pathsFromUnknown(merged)[0],
      resultData ? pathsFromUnknown(resultData)[0] : undefined,
    ) ?? merged.path
  }

  if (normalizedTool === 'edit' || normalizedTool === 'file.patch') {
    merged.search = firstNonEmptyString(
      merged.search,
      merged.Target,
      merged.old_string,
      merged.oldString,
      merged.OldString,
      merged.old_text,
      merged.oldText,
      merged.old_str,
      merged.oldStr,
      nested?.search,
      nested?.Target,
      nested?.old_string,
      nested?.oldString,
      nested?.OldString,
      nested?.old_text,
      nested?.oldText,
      nested?.old_str,
      nested?.oldStr,
    ) ?? merged.search
    merged.replace = firstNonEmptyString(
      merged.replace,
      merged.Replacement,
      merged.new_string,
      merged.newString,
      merged.NewString,
      merged.new_text,
      merged.newText,
      merged.new_str,
      merged.newStr,
      merged.replacement,
      nested?.replace,
      nested?.Replacement,
      nested?.new_string,
      nested?.newString,
      nested?.NewString,
      nested?.new_text,
      nested?.newText,
      nested?.new_str,
      nested?.newStr,
      nested?.replacement,
    ) ?? merged.replace
    merged.content = firstNonEmptyString(
      merged.content,
      merged.Content,
      merged.new_file_contents,
      merged.newFileContents,
      merged.writtenContent,
      nested?.content,
      nested?.Content,
      nested?.new_file_contents,
      nested?.newFileContents,
      nested?.writtenContent,
    ) ?? merged.content
    if (merged.search == null && merged.replace == null) {
      const rawEdits = Array.isArray(merged.Edits)
        ? merged.Edits
        : Array.isArray(merged.edits)
          ? merged.edits
          : Array.isArray(nested?.Edits)
            ? nested.Edits
            : Array.isArray(nested?.edits)
              ? nested.edits
              : null
      if (rawEdits && rawEdits.length > 0) {
        const searchParts: string[] = []
        const replaceParts: string[] = []
        for (const entry of rawEdits) {
          if (!entry || typeof entry !== 'object' || Array.isArray(entry)) continue
          const editRecord = entry as Record<string, unknown>
          const target = firstNonEmptyString(
            editRecord.Target,
            editRecord.target,
            editRecord.search,
            editRecord.old_string,
            editRecord.oldString,
            editRecord.old_text,
            editRecord.oldText,
          )
          const replacement = typeof editRecord.Replacement === 'string'
            ? editRecord.Replacement
            : typeof editRecord.replacement === 'string'
              ? editRecord.replacement
              : typeof editRecord.replace === 'string'
                ? editRecord.replace
                : typeof editRecord.new_string === 'string'
                  ? editRecord.new_string
                  : typeof editRecord.newString === 'string'
                    ? editRecord.newString
                    : typeof editRecord.new_text === 'string'
                      ? editRecord.new_text
                      : typeof editRecord.newText === 'string'
                        ? editRecord.newText
                        : undefined
          if (target != null && replacement != null) {
            searchParts.push(target)
            replaceParts.push(replacement)
          }
        }
        if (searchParts.length > 0) {
          merged.search = searchParts.join('\n')
          merged.replace = replaceParts.join('\n')
        }
      }
    }
  }

  if (normalizedTool.startsWith('terminal.') || normalizedTool === 'jait.terminal' || normalizedTool === 'execute'
    || normalizedTool.startsWith('ssh.') || normalizedTool === 'run.ssh' || normalizedTool === 'elevated.run') {
    merged.command = firstNonEmptyString(
      merged.command,
      merged.CommandLine,
      merged.Command,
      merged.cmd,
      merged.shellCommand,
      nested?.command,
      nested?.CommandLine,
      nested?.Command,
      nested?.cmd,
      nested?.shellCommand,
    ) ?? merged.command
  }

  if (normalizedTool === 'web' || normalizedTool === 'web.search' || normalizedTool === 'browser.search' || normalizedTool === 'browser.fetch' || normalizedTool === 'web.fetch') {
    merged.query = firstNonEmptyString(
      merged.query,
      merged.Query,
      merged.search_query,
      merged.searchQuery,
      merged.q,
      nested?.query,
      nested?.Query,
      nested?.search_query,
      nested?.searchQuery,
      nested?.q,
    ) ?? merged.query
    merged.url = firstNonEmptyString(
      merged.url,
      merged.Url,
      merged.uri,
      merged.href,
      nested?.url,
      nested?.Url,
      nested?.uri,
      nested?.href,
    ) ?? merged.url
  }

  if (normalizedTool === 'search') {
    merged.query = firstNonEmptyString(
      merged.query,
      merged.Query,
      merged.pattern,
      merged.Pattern,
      merged.q,
      nested?.query,
      nested?.Query,
      nested?.pattern,
      nested?.Pattern,
      nested?.q,
    ) ?? merged.query
  }

  if (normalizedTool === 'tools.search') {
    if (!Array.isArray(merged.queries) && Array.isArray(nested?.queries)) {
      merged.queries = nested.queries
    }
    merged.query = firstNonEmptyString(
      merged.query,
      merged.q,
      nested?.query,
      nested?.q,
    ) ?? merged.query
  }

  return merged
}

/**
 * Code Mode `execute` tools (Codex/OpenCode ACP) share the name `execute` with
 * Jait's builtin shell tool, but carry JavaScript in `args.code` instead of a
 * shell `args.command`. Treating them as terminal calls left their cards with
 * an empty `$` header and a blank terminal body, so detect them explicitly.
 */
export function getCodeModeExecuteCode(args: Record<string, unknown>): string | null {
  const nested = getInvocationObject(args)
  return firstNonEmptyString(args.code, args.Code, nested?.code, nested?.Code) ?? null
}

export function isCodeModeExecute(tool: string, args: Record<string, unknown>): boolean {
  if (normalizeToolName(tool) !== 'execute') return false
  if (!getCodeModeExecuteCode(args)) return false
  const command = firstNonEmptyString(normalizeToolArgs('execute', args).command)
  return !command
}

interface CodeModeInnerCall {
  tool: string
  input?: Record<string, unknown>
}

function codeModeInnerCallsFromValue(value: unknown, depth = 0): CodeModeInnerCall[] {
  if (depth > 4 || value == null) return []
  const record = typeof value === 'string'
    ? parseJsonObject(value)
    : value && typeof value === 'object' && !Array.isArray(value)
      ? value as Record<string, unknown>
      : undefined
  if (!record) return []

  const calls: CodeModeInnerCall[] = []
  const rawCalls = record.toolCalls ?? (record.metadata && typeof record.metadata === 'object' && !Array.isArray(record.metadata)
    ? (record.metadata as Record<string, unknown>).toolCalls
    : undefined)
  if (Array.isArray(rawCalls)) {
    for (const entry of rawCalls) {
      if (!entry || typeof entry !== 'object' || Array.isArray(entry)) continue
      const entryRecord = entry as Record<string, unknown>
      const tool = firstNonEmptyString(entryRecord.tool, entryRecord.name, entryRecord.toolName)
      if (!tool) continue
      const inputRaw = entryRecord.input ?? entryRecord.args ?? entryRecord.arguments
      const input = firstObject(inputRaw) ?? parseJsonObject(inputRaw)
      calls.push({ tool, input })
    }
  }
  if (calls.length > 0) return calls
  return [
    ...codeModeInnerCallsFromValue(record.result, depth + 1),
    ...codeModeInnerCallsFromValue(record.data, depth + 1),
    ...codeModeInnerCallsFromValue(record.metadata, depth + 1),
  ]
}

function shortCodeModeToolName(tool: string): string {
  const stripped = tool
    .replace(/^(?:tools|jait_core|jait|mcp_core|core)\./i, '')
    .replace(/^jait_/i, '')
  const last = stripped.split('.').pop() ?? stripped
  return last.replace(/[_-]+/g, ' ').trim() || 'tool'
}

function codeModeInnerCallDetail(input: Record<string, unknown> | undefined): { detail: string; isCommand: boolean } {
  if (!input) return { detail: '', isCommand: false }
  const command = firstNonEmptyString(input.command, input.CommandLine, input.cmd)
  if (command) return { detail: command, isCommand: true }
  const detail = firstNonEmptyString(input.query, input.path, input.file_path, input.pattern, input.url, input.action, input.title)
  return { detail: detail ?? '', isCommand: false }
}

function unescapeCodeLiteral(value: string): string {
  return value
    .replace(/\\n/g, '\n')
    .replace(/\\t/g, '\t')
    .replace(/\\r/g, '\r')
    .replace(/\\(["'`\\])/g, '$1')
}

function extractCodeModeCommands(code: string): string[] {
  const commands: string[] = []
  const pattern = /\bcommand\s*:\s*(["'`])((?:\\.|(?!\1)[^\\])*)\1/g
  for (const match of code.matchAll(pattern)) {
    const command = unescapeCodeLiteral(match[2] ?? '').trim()
    if (command && !commands.includes(command)) commands.push(command)
  }
  return commands
}

const CODE_MODE_NON_TOOL_CALLS = new Set([
  'all', 'any', 'await', 'catch', 'for', 'if', 'parse', 'push', 'race', 'stringify', 'switch', 'while',
])

function extractCodeModeInvocationNames(code: string): string[] {
  const names: string[] = []
  const pattern = /(?:^|[^\w$.])([A-Za-z_$][\w$]*(?:\.[A-Za-z_$][\w$]*)*)\s*\(/g
  for (const match of code.matchAll(pattern)) {
    const last = (match[1] ?? '').split('.').pop() ?? ''
    if (!last || CODE_MODE_NON_TOOL_CALLS.has(last)) continue
    const short = shortCodeModeToolName(last)
    if (short && !names.includes(short)) names.push(short)
  }
  return names
}

export function summarizeCodeModeExecuteCode(code: string): string {
  const commands = extractCodeModeCommands(code)
  if (commands.length > 0) return truncate(commands.join(' • '), 160)
  const names = extractCodeModeInvocationNames(code)
  if (names.length > 0) return truncate(names.join(' • '), 160)
  const firstLine = code.split('\n').map((line) => line.trim()).find(Boolean)?.replace(/\s+/g, ' ') ?? ''
  return truncate(firstLine, 120)
}

/**
 * One-line summary for a Code Mode `execute` call: the inner tool calls it ran
 * (from the result `metadata.toolCalls` envelope when available, otherwise
 * recovered from the JS source), e.g. `todo • bun run deploy:local --plan`.
 */
export function summarizeCodeModeExecute(
  args: Record<string, unknown>,
  resultData?: unknown,
  resultMessage?: string | null,
): string {
  // Providers persist the same envelope in both `data.metadata.toolCalls` and
  // the JSON `message`, so dedupe identical inner calls before summarizing.
  const seen = new Set<string>()
  const innerCalls = [...codeModeInnerCallsFromValue(resultData), ...codeModeInnerCallsFromValue(resultMessage)]
    .filter((call) => {
      const key = `${call.tool}:${JSON.stringify(call.input ?? {})}`
      if (seen.has(key)) return false
      seen.add(key)
      return true
    })
  if (innerCalls.length > 0) {
    const parts = innerCalls.map((call) => {
      const { detail, isCommand } = codeModeInnerCallDetail(call.input)
      if (!detail) return shortCodeModeToolName(call.tool)
      return isCommand ? detail : `${shortCodeModeToolName(call.tool)}: ${detail}`
    })
    return truncate(parts.join(' • '), 200)
  }
  const code = getCodeModeExecuteCode(args)
  return code ? summarizeCodeModeExecuteCode(code) : ''
}

export function canRenderEditDiff(tool: string, args: Record<string, unknown>): boolean {
  const normalizedTool = normalizeToolName(tool)
  const normalizedArgs = normalizeToolArgs(normalizedTool, args)

  if (normalizedTool === 'file.write') {
    return normalizedArgs.content != null
  }

  if (normalizedTool === 'file.patch') {
    return normalizedArgs.search != null && normalizedArgs.replace != null
  }

  if (normalizedTool === 'edit') {
    return normalizedArgs.content != null || (normalizedArgs.search != null && normalizedArgs.replace != null)
  }

  return false
}

export function getToolCallBodyKind(input: ToolCallBodyInput): ToolCallBodyKind {
  const normalizedTool = normalizeToolName(input.tool)
  const isTerminal = normalizedTool.startsWith('terminal.') || normalizedTool === 'jait.terminal' || normalizedTool === 'execute'
    || normalizedTool.startsWith('ssh.') || normalizedTool === 'run.ssh' || normalizedTool === 'elevated.run'

  if (normalizedTool === 'user.ask') return 'questionAnswers'
  if (input.status === 'pending') return 'pending'
  // Code Mode `execute` carries JS in `args.code`, not a shell command: it must
  // not borrow the terminal body (which rendered a blank xterm replay).
  if (isCodeModeExecute(normalizedTool, input.args)) return 'codeMode'
  if (isTerminal) return 'terminal'
  if (input.status === 'success' && (normalizedTool === 'email.read' || (normalizedTool === 'email.view' && input.args.action === 'open'))) return 'emailView'
  if (normalizedTool === 'diagram.render' && input.status === 'success') return 'mermaidDiagram'
  if (normalizedTool === 'jait.link' && input.status === 'success') return 'jaitLink'
  if (isSecurityToolName(normalizedTool) && input.displayOutput) return 'security'
  if (['browser.navigate', 'browser.snapshot', 'browser.inspect', 'browser.click', 'browser.type', 'browser.scroll', 'browser.select', 'browser.wait', 'browser.screenshot'].includes(normalizedTool)) return 'browserActivity'
  if (['browser.open', 'browser.status', 'browser.restart', 'preview.open', 'preview.status', 'preview.restart', 'preview.inspect'].includes(normalizedTool) || (normalizedTool === 'surfaces.start' && input.args.type === 'browser')) return 'browserActivity'
  // `image.view` owns its card. `getToolImagePath` reports image paths too, so
  // without this branch an image view was handed to the browser-screenshot
  // viewer, which ignores the inline data URI and fails with a
  // screenshot-specific error instead of showing the image.
  if (
    normalizedTool === 'image.view'
    && input.status === 'success'
    && (input.imageDataUri || input.screenshotPath)
  ) return 'imageView'
  // Reading an image file is not a browser capture: show it as an image with
  // its own path instead of the "Captured page" screenshot card.
  if (input.screenshotPath && input.status === 'success' && isFileReadToolName(normalizedTool)) return 'imageView'
  if (input.screenshotPath) return 'browserScreenshot'
  if (isAgentToolName(normalizedTool)) return 'subagent'
  if (normalizedTool === 'thread.control' && (input.args.action === 'create_many' || input.args.action === 'create')) return 'threadList'
  if (
    normalizedTool === 'todo'
    && (
      Array.isArray(input.args.todoList)
      || Array.isArray(firstObject(input.args.todoList)?.items)
      || Array.isArray(input.args.steps)
      || Array.isArray(input.args.todos)
    )
  ) return 'todoList'
  if ((input.status === 'success' || input.status === 'running') && canRenderEditDiff(normalizedTool, input.args)) return 'editDiff'
  if (input.displayOutput) return 'output'
  if (input.status === 'running') return 'runningHint'
  return 'none'
}
