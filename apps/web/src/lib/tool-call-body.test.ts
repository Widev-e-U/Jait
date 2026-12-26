import { describe, expect, it } from 'vitest'
import { canRenderEditDiff, getMcpToolLabel, getToolCallBodyKind, getToolFilePath, getToolFilePaths, getToolImageDataUri, getToolImagePath, isCodeModeExecute, isMcpToolName, normalizeToolArgs, normalizeToolName, summarizeCodeModeExecute, summarizeToolArguments } from './tool-call-body'

describe('tool call body helpers', () => {
  it('normalizes multi-segment tool names used by tool cards', () => {
    expect(normalizeToolName('project.assign_repository')).toBe('project.assign_repository')
    expect(normalizeToolName('Run mcp_jait_core_tools_search')).toBe('tools.search')
    expect(normalizeToolName('Run mcp_other_server_custom_tool')).not.toBe('custom.tool')
    expect(normalizeToolName('ssh_session_start')).toBe('ssh.session.start')
    expect(normalizeToolName('ssh_session_run')).toBe('ssh.session.run')
    expect(normalizeToolName('ssh_session_close')).toBe('ssh.session.close')
    expect(normalizeToolName('read_file')).toBe('file.read')
    expect(normalizeToolName('write_file')).toBe('file.write')
    expect(normalizeToolName('patch_file')).toBe('file.patch')
    expect(normalizeToolName('replace_string_in_file')).toBe('edit')
    expect(normalizeToolName('insert_edit_into_file')).toBe('edit')
    expect(normalizeToolName('create_file')).toBe('file.write')
    expect(normalizeToolName('jait_terminal')).toBe('jait.terminal')
    expect(normalizeToolName('spawn_agent')).toBe('agent.spawn')
    expect(normalizeToolName('functions.spawn_agent')).toBe('agent.spawn')
    expect(normalizeToolName('wait_agent')).toBe('agent.wait')
    expect(normalizeToolName('browser_sandbox_start')).toBe('browser.sandbox.start')
    expect(normalizeToolName('windows_sandbox_start')).toBe('windows.sandbox.start')
    expect(normalizeToolName('windows_sandbox_stop')).toBe('windows.sandbox.stop')
    expect(normalizeToolName('linux_desktop_sandbox_start')).toBe('linux.desktop.sandbox.start')
    expect(normalizeToolName('linux_desktop_sandbox_stop')).toBe('linux.desktop.sandbox.stop')
    expect(normalizeToolName('project_create')).toBe('project.create')
    expect(normalizeToolName('project_assign_repository')).toBe('project.assign_repository')
  })

  it('extracts file paths from ACP-style read/write tool aliases', () => {
    expect(getToolFilePath('read_file', { file_path: 'apps/web/src/App.tsx' })).toBe('apps/web/src/App.tsx')
    expect(getToolFilePath('write_file', { path: 'packages/gateway/src/index.ts' })).toBe('packages/gateway/src/index.ts')
  })

  it('does not force a diff view for codex edit calls that only provide a path', () => {
    expect(canRenderEditDiff('edit', { path: 'apps/web/src/App.tsx' })).toBe(false)
    expect(
      getToolCallBodyKind({
        tool: 'edit',
        args: { path: 'apps/web/src/App.tsx' },
        status: 'success',
        displayOutput: '',
        snapshotText: null,
        screenshotPath: null,
      }),
    ).toBe('none')
  })

  it('keeps web calls without output as compact rows instead of empty expanders', () => {
    expect(
      getToolCallBodyKind({
        tool: 'web',
        args: { query: 'openai codex' },
        status: 'success',
        displayOutput: '',
        snapshotText: null,
        screenshotPath: null,
      }),
    ).toBe('none')
  })

  it('renders thread control create_many calls as thread lists', () => {
    expect(
      getToolCallBodyKind({
        tool: 'thread_control',
        args: {
          action: 'create_many',
          threads: [
            { title: 'Backend' },
            { title: 'Frontend' },
          ],
        },
        status: 'running',
        displayOutput: '',
        snapshotText: null,
        screenshotPath: null,
      }),
    ).toBe('threadList')
  })

  it('renders todo calls as native task lists instead of JSON output', () => {
    expect(getToolCallBodyKind({
      tool: 'todo',
      args: {
        todoList: [
          { id: 1, title: 'Trace rendering', status: 'completed' },
          { id: 2, title: 'Build task card', status: 'in-progress' },
        ],
      },
      status: 'success',
      displayOutput: '{"items":[{"id":1,"title":"Trace rendering","status":"completed"}]}',
      snapshotText: null,
      screenshotPath: null,
    })).toBe('todoList')
  })

  it('renders provider-native agent calls as subagent cards', () => {
    expect(
      getToolCallBodyKind({
        tool: 'spawn_agent',
        args: { agent_type: 'explorer', message: 'Inspect the repo' },
        status: 'running',
        displayOutput: '',
        snapshotText: null,
        screenshotPath: null,
      }),
    ).toBe('subagent')

    expect(
      getToolCallBodyKind({
        tool: 'wait_agent',
        args: { targets: ['agent-1'] },
        status: 'running',
        displayOutput: '',
        snapshotText: null,
        screenshotPath: null,
      }),
    ).toBe('subagent')
  })

  it('renders an edit diff when replacement details are present', () => {
    expect(canRenderEditDiff('edit', { path: 'a.ts', search: 'a', replace: 'b' })).toBe(true)
    expect(
      getToolCallBodyKind({
        tool: 'edit',
        args: { path: 'a.ts', search: 'a', replace: 'b' },
        status: 'success',
        displayOutput: '',
        snapshotText: null,
        screenshotPath: null,
      }),
    ).toBe('editDiff')
  })

  it('normalizes provider-specific edit argument aliases', () => {
    expect(
      normalizeToolArgs('edit', {
        file_path: 'apps/web/src/App.tsx',
        old_string: 'before',
        new_string: 'after',
      }),
    ).toMatchObject({
      path: 'apps/web/src/App.tsx',
      search: 'before',
      replace: 'after',
    })
  })

  it('backfills edit aliases from nested result payloads', () => {
    expect(
      normalizeToolArgs(
        'edit',
        {},
        {
          result: {
            file_path: 'apps/web/src/App.tsx',
            old_string: 'before',
            new_string: 'after',
          },
        },
      ),
    ).toMatchObject({
      path: 'apps/web/src/App.tsx',
      search: 'before',
      replace: 'after',
    })
  })

  it('uses provider title/name fields as edit path fallback', () => {
    expect(
      normalizeToolArgs('edit', {
        title: 'apps/web/src/components/chat/tool-call-card.tsx',
      }),
    ).toMatchObject({
      path: 'apps/web/src/components/chat/tool-call-card.tsx',
    })
  })

  it('parses stringified nested edit input payloads', () => {
    expect(
      normalizeToolArgs('edit', {
        input: JSON.stringify({
          file_path: 'apps/web/src/App.tsx',
          old_string: 'before',
          new_string: 'after',
        }),
      }),
    ).toMatchObject({
      path: 'apps/web/src/App.tsx',
      search: 'before',
      replace: 'after',
    })
  })

  it('normalizes ACP edit aliases and diff fields', () => {
    expect(
      normalizeToolArgs('replace_string_in_file', {
        targetFile: 'packages/gateway/src/providers/acp-provider.ts',
        old_str: 'before',
        new_str: 'after',
      }),
    ).toMatchObject({
      path: 'packages/gateway/src/providers/acp-provider.ts',
      search: 'before',
      replace: 'after',
    })
    expect(canRenderEditDiff('replace_string_in_file', {
      targetFile: 'packages/gateway/src/providers/acp-provider.ts',
      old_str: 'before',
      new_str: 'after',
    })).toBe(true)
  })

  it('normalizes provider-specific web argument aliases', () => {
    expect(
      normalizeToolArgs('web', {
        searchQuery: 'openai codex',
      }),
    ).toMatchObject({
      query: 'openai codex',
    })
  })

  it('builds readable summaries for generic tool arguments', () => {
    expect(
      summarizeToolArguments({
        action: 'create',
        workingDirectory: '/home/user/project',
        start: true,
      }),
    ).toBe('action: create • working directory: /home/user/project • start: true')
  })

  it('omits provider wrapper arguments from generic summaries', () => {
    expect(
      summarizeToolArguments({
        arguments: { action: 'create' },
        status: 'running',
      }),
    ).toBe('status: running')
  })

  it('extracts MCP tool identity and argument details from nested payloads', () => {
    expect(
      getMcpToolLabel({
        recipient_name: 'functions.mcp__jait__thread_control',
        arguments: JSON.stringify({
          action: 'create',
          title: 'Reduce tool cards',
          start: true,
        }),
      }),
    ).toEqual({
      title: 'functions.mcp__jait__thread_control',
      details: 'action: create • title: Reduce tool cards • start: true',
    })
  })

  it('omits redundant MCP wrapper identity fields from top-level details', () => {
    expect(
      getMcpToolLabel({
        recipient_name: 'mcp.jait.terminal.run',
        server: 'jait',
        tool: 'terminal_run',
        title: 'mcp.jait.terminal.run',
      }),
    ).toEqual({
      title: 'mcp.jait.terminal.run',
      details: null,
    })
  })

  it('omits redundant identity fields (tool/server/wrapper title) from nested details', () => {
    expect(
      getMcpToolLabel({
        recipient_name: 'mcp.jait.file_patch',
        arguments: JSON.stringify({
          server: 'jait',
          tool: 'file_patch',
          title: 'mcp.jait.file_patch',
          path: 'apps/web/src/App.tsx',
        }),
      }),
    ).toEqual({
      title: 'mcp.jait.file_patch',
      details: 'path: apps/web/src/App.tsx',
    })
  })

  it('treats direct MCP tool names as MCP cards without wrapper field summaries', () => {
    expect(isMcpToolName('mcp.jait.file.read')).toBe(true)
    expect(
      getMcpToolLabel({
        title: 'mcp.jait.file_read',
        server: 'jait',
        tool: 'file_read',
      }),
    ).toEqual({
      title: 'mcp.jait.file_read',
      details: null,
    })
  })

  it('prefers an MCP-provided display name over the transport identity', () => {
    expect(getMcpToolLabel({
      displayName: 'Terminal',
      recipient_name: 'functions.mcp__jait__jait_terminal',
      command: 'git status',
    })).toEqual({
      title: 'Terminal',
      details: 'command: git status',
    })
  })

  it('extracts edited file paths from result messages when args omit the path', () => {
    expect(
      getToolFilePath('edit', {}, undefined, 'Edited apps/web/src/components/chat/tool-call-card.tsx successfully'),
    ).toBe('apps/web/src/components/chat/tool-call-card.tsx')
  })

  it('extracts ACP content-wrapper paths when args omit the path', () => {
    expect(
      getToolFilePath(
        'read_file',
        {},
        [
          {
            type: 'content',
            content: {
              type: 'text',
              text: 'Read apps/web/src/App.tsx',
            },
          },
        ],
        'Read apps/web/src/App.tsx',
      ),
    ).toBe('apps/web/src/App.tsx')
  })

  it('extracts edited file paths from codex change payloads', () => {
    expect(
      getToolFilePath('edit', {
        path: '',
        changes: [
          {
            path: '/tmp/jait-codex-test/sample.txt',
          },
        ],
      }),
    ).toBe('/tmp/jait-codex-test/sample.txt')
  })

  it('extracts multiple edited file paths from structured result payloads', () => {
    expect(
      getToolFilePaths(
        'edit',
        {},
        {
          changes: [
            { file_path: 'apps/web/src/App.tsx' },
            { path: 'packages/gateway/src/routes/threads.ts' },
          ],
        },
      ),
    ).toEqual([
      'apps/web/src/App.tsx',
      'packages/gateway/src/routes/threads.ts',
    ])
  })

  it('keeps a single explicit read target when result metadata repeats the file', () => {
    expect(
      getToolFilePaths(
        'file.read',
        { path: 'apps/web/src/components/chat/tool-call-card.tsx' },
        { path: '/home/alice/jait/apps/web/src/components/chat/tool-call-card.tsx' },
        'Read tool-call-card.tsx',
      ),
    ).toEqual(['apps/web/src/components/chat/tool-call-card.tsx'])
  })

  it('extracts screenshot paths from structured result payloads', () => {
    expect(
      getToolImagePath(
        'mcp-tool',
        {},
        {
          result: {
            path: '/home/user/project/.tmp/jait-preview-live.png',
          },
        },
      ),
    ).toBe('/home/user/project/.tmp/jait-preview-live.png')
  })

  it('extracts screenshot paths from result messages', () => {
    expect(
      getToolImagePath(
        'browser.screenshot',
        {},
        undefined,
        'Saved screenshot to /home/user/project/.tmp/jait-preview-live.png',
      ),
    ).toBe('/home/user/project/.tmp/jait-preview-live.png')
  })

  it('builds an image data URI from image.view base64 results', () => {
    expect(
      getToolImageDataUri('image.view', { path: 'logo.png' }, {
        base64: 'ABC123',
        mimeType: 'image/png',
      }),
    ).toBe('data:image/png;base64,ABC123')
  })

  it('prefers a pre-built dataUri from image.view results', () => {
    expect(
      getToolImageDataUri('image.view', { path: 'logo.png' }, {
        dataUri: 'data:image/jpeg;base64,XYZ',
        base64: 'ABC123',
        mimeType: 'image/png',
      }),
    ).toBe('data:image/jpeg;base64,XYZ')
  })

  it('falls back to image/png mime type when missing', () => {
    expect(
      getToolImageDataUri('image.view', { path: 'logo.png' }, {
        base64: 'ABC123',
      }),
    ).toBe('data:image/png;base64,ABC123')
  })

  it('returns null for non image.view tools even when base64 is present', () => {
    expect(
      getToolImageDataUri('file.read', { path: 'logo.png' }, {
        base64: 'ABC123',
        mimeType: 'image/png',
      }),
    ).toBeNull()
  })

  it('detects OpenCode Code Mode execute calls (args.code) instead of treating them as shell commands', () => {
    // Shape persisted by OpenCode ACP: tool `execute`, kind `other`, JS in
    // `code` that calls inner Jait tools. These cards used to render as a
    // blank `$` terminal header with no text.
    const args = {
      code: 'await tools.jait_core.todo({todoList:[{id:1,title:"Run deploy",status:"completed"}]});\nconst term = await tools.jait_core.jait_terminal({command:"bun run deploy:local --plan", yieldTimeMs:30000});\nreturn term;',
      locations: [],
      title: 'execute',
      kind: 'other',
    }
    expect(isCodeModeExecute('execute', args)).toBe(true)
    expect(isCodeModeExecute('tools.execute', args)).toBe(true)
    expect(getToolCallBodyKind({
      tool: 'tools.execute',
      args,
      status: 'success',
      displayOutput: '',
      snapshotText: null,
      screenshotPath: null,
    })).toBe('codeMode')
    expect(isCodeModeExecute('execute', { command: 'bun run deploy:local --plan' })).toBe(false)
    expect(isCodeModeExecute('execute', { ...args, command: 'git status' })).toBe(false)
    expect(isCodeModeExecute('jait.terminal', args)).toBe(false)

    expect(getToolCallBodyKind({
      tool: 'execute',
      args,
      status: 'success',
      displayOutput: '{"metadata":{"toolCalls":[]}}',
      snapshotText: null,
      screenshotPath: null,
    })).toBe('codeMode')
    expect(getToolCallBodyKind({
      tool: 'execute',
      args: { command: 'bun run deploy:local --plan' },
      status: 'running',
      displayOutput: '',
      snapshotText: null,
      screenshotPath: null,
    })).toBe('terminal')
  })

  it('summarizes Code Mode execute calls from their inner tool calls or code', () => {
    const args = {
      code: 'await tools.jait_core.todo({todoList:[{id:1,title:"Run deploy",status:"completed"}]});\nconst term = await tools.jait_core.jait_terminal({command:"bun run deploy:local --plan"});\nreturn term;',
    }
    const resultData = {
      metadata: {
        toolCalls: [
          { tool: 'jait_core.todo', status: 'completed', input: { todoList: [{ id: 1, title: 'Run deploy', status: 'completed' }] } },
          { tool: 'jait_core.jait_terminal', status: 'completed', input: { command: 'bun run deploy:local --plan', yieldTimeMs: 30000 } },
        ],
      },
    }
    expect(summarizeCodeModeExecute(args, resultData)).toBe('todo • bun run deploy:local --plan')
    // While running (no result envelope yet) the command is recovered from code.
    expect(summarizeCodeModeExecute(args)).toBe('bun run deploy:local --plan')
    expect(summarizeCodeModeExecute(
      { code: 'return await search({query:"jait catalog terminal deploy", limit:20})' },
      JSON.stringify({ metadata: { toolCalls: [{ tool: 'search', status: 'completed', input: { query: 'jait catalog terminal deploy', limit: 20 } }] } }),
    )).toBe('search: jait catalog terminal deploy')
  })

  it('renders jait.terminal with the terminal body while output streams', () => {
    expect(getToolCallBodyKind({
      tool: 'jait.terminal',
      args: { command: 'bun test' },
      status: 'running',
      displayOutput: 'RUN v3',
      snapshotText: null,
      screenshotPath: null,
      imageDataUri: null,
    })).toBe('terminal')
  })

  it('renders image.view results with a data URI as inline image cards', () => {
    expect(
      getToolCallBodyKind({
        tool: 'image.view',
        args: { path: 'logo.png' },
        status: 'success',
        displayOutput: '',
        snapshotText: null,
        screenshotPath: null,
        imageDataUri: 'data:image/png;base64,ABC123',
      }),
    ).toBe('imageView')
  })

  it('renders image.view results that only carry a path as image cards', () => {
    expect(
      getToolCallBodyKind({
        tool: 'image.view',
        args: { path: 'logo.png' },
        status: 'success',
        displayOutput: 'Displaying image logo.png — 120000 bytes is too large to inline',
        snapshotText: null,
        screenshotPath: 'logo.png',
        imageDataUri: null,
      }),
    ).toBe('imageView')
  })

  it('keeps image.view out of the browser-screenshot card', () => {
    // Image paths used to fall through to the screenshot viewer, which showed
    // "Screenshot unavailable. Capture a new screenshot to try again." instead
    // of the image.
    expect(
      getToolCallBodyKind({
        tool: 'image.view',
        args: { path: '/home/user/project/shot.png' },
        status: 'success',
        displayOutput: '',
        snapshotText: null,
        screenshotPath: '/home/user/project/shot.png',
        imageDataUri: null,
      }),
    ).not.toBe('browserScreenshot')
  })

  it('does not render an image card for image.view without a data URI or path', () => {
    expect(
      getToolCallBodyKind({
        tool: 'image.view',
        args: { path: 'logo.png' },
        status: 'success',
        displayOutput: '',
        snapshotText: null,
        screenshotPath: null,
        imageDataUri: null,
      }),
    ).toBe('none')
  })

  it('still reports image.view failures as output rather than an image card', () => {
    expect(
      getToolCallBodyKind({
        tool: 'image.view',
        args: { path: 'missing.png' },
        status: 'error',
        displayOutput: 'ENOENT: no such file or directory',
        snapshotText: null,
        screenshotPath: null,
        imageDataUri: null,
      }),
    ).toBe('output')
  })
})

it('routes security aliases to their own result body and keeps pending/running states honest', () => {
  const base = { args: {}, displayOutput: 'result', snapshotText: null, screenshotPath: null }
  expect(normalizeToolName('security_results_show')).toBe('security.results.show')
  expect(getToolCallBodyKind({ ...base, tool: 'security_http_check', status: 'success' })).toBe('security')
  expect(getToolCallBodyKind({ ...base, tool: 'security.http.check', status: 'error' })).toBe('security')
  expect(getToolCallBodyKind({ ...base, tool: 'security.scope.create', status: 'pending' })).toBe('pending')
  expect(getToolCallBodyKind({ ...base, displayOutput: '', tool: 'security.http.check', status: 'running' })).toBe('runningHint')
  expect(getToolCallBodyKind({ ...base, tool: 'security.unknown', status: 'success' })).toBe('output')
})


describe('Mermaid chat tool names', () => {
  it.each([
    'diagram.render',
    'diagram_render',
    'mcp__jait__diagram_render',
    'mcp_jait_diagram_render',
    'jait:diagram_render',
    'functions.mcp__jait_core__diagram_render',
  ])('routes %s into inline diagrams', tool => {
    expect(getToolCallBodyKind({ tool, args: {}, status: 'success', displayOutput: 'result', snapshotText: null, screenshotPath: null })).toBe('mermaidDiagram')
    expect(getToolCallBodyKind({ tool, args: {}, status: 'error', displayOutput: 'failed', snapshotText: null, screenshotPath: null })).toBe('output')
  })
})

describe('ACP provider built-in tool parity', () => {
  it('normalizes built-in tool names from Antigravity and other ACP providers', () => {
    expect(normalizeToolName('run_command')).toBe('execute')
    expect(normalizeToolName('edit_file')).toBe('edit')
    expect(normalizeToolName('view_file')).toBe('file.read')
    expect(normalizeToolName('write_to_file')).toBe('file.write')
    expect(normalizeToolName('list_dir')).toBe('file.list')
    expect(normalizeToolName('grep_search')).toBe('search')
    expect(normalizeToolName('search_web')).toBe('web.search')
    expect(normalizeToolName('invoke_subagent')).toBe('agent.spawn')
    expect(normalizeToolName('update_steps')).toBe('todo')
    expect(normalizeToolName('Run update_steps')).toBe('todo')
    expect(normalizeToolName('write_todos')).toBe('todo')
    expect(normalizeToolName('Run invoke_subagent')).toBe('agent.spawn')
    expect(normalizeToolName('Run read_file')).toBe('file.read')
  })

  it('normalizes PascalCase ACP tool arguments for paths, diffs, commands, and queries', () => {
    expect(normalizeToolArgs('run_command', { CommandLine: 'bun test' })).toMatchObject({ command: 'bun test' })
    expect(normalizeToolArgs('edit_file', { Path: '/repo/a.ts', Target: 'old', Replacement: 'new' })).toMatchObject({
      path: '/repo/a.ts',
      search: 'old',
      replace: 'new',
    })
    expect(normalizeToolArgs('edit', {
      Path: '/repo/b.ts',
      Edits: [{ Target: 'const a = 1', Replacement: 'const a = 2' }],
    })).toMatchObject({
      path: '/repo/b.ts',
      search: 'const a = 1',
      replace: 'const a = 2',
    })
    expect(normalizeToolArgs('search_web', { Query: 'jait acp' })).toMatchObject({ query: 'jait acp' })
    expect(normalizeToolArgs('grep_search', { Pattern: 'providerTypeFromId' })).toMatchObject({ query: 'providerTypeFromId' })
    expect(normalizeToolArgs('execute', {
      ServerName: 'jait_core',
      ToolName: 'jait_terminal',
      Arguments: { command: 'git status -sb' },
      title: 'MCP Tool jait_terminal',
    })).toMatchObject({ command: 'git status -sb' })
  })

  it('excludes synthetic Antigravity wrapper fields from summaries and routes steps/todos to todoList', () => {
    expect(summarizeToolArguments({ query: 'usageSummary', toolSummary: 'Inspect usage', kind: 'other' }))
      .toBe('query: usageSummary')
    expect(getToolCallBodyKind({
      tool: 'Run update_steps',
      args: { steps: [{ title: 'Inspect code', status: 'in_progress' }] },
      status: 'success',
      displayOutput: '',
      snapshotText: null,
      screenshotPath: null,
    })).toBe('todoList')
    expect(getToolCallBodyKind({
      tool: 'write_todos',
      args: { todos: [{ text: 'Check Muse', status: 'in_progress' }] },
      status: 'success',
      displayOutput: '',
      snapshotText: null,
      screenshotPath: null,
    })).toBe('todoList')
  })
})
