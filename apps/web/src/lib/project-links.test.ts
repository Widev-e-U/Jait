import { describe, expect, it } from 'vitest'
import {
  getProjectRootForPath,
  isAbsoluteProjectPath,
  isPathWithinProject,
  parseInlinePathCandidate,
  parseProjectLinkTarget,
  resolveProjectPath,
} from './project-links'

describe('parseInlinePathCandidate', () => {
  it('recognizes relative and absolute file paths, with line and column', () => {
    expect(parseInlinePathCandidate('src/hooks/useChat.ts')).toEqual({ path: 'src/hooks/useChat.ts' })
    expect(parseInlinePathCandidate('./shots/a.png')).toEqual({ path: './shots/a.png' })
    expect(parseInlinePathCandidate('docs/guide.md:12')).toEqual({ path: 'docs/guide.md', line: 12 })
    expect(parseInlinePathCandidate('/home/x/app.ts:3:7')).toEqual({ path: '/home/x/app.ts', line: 3, column: 7 })
    expect(parseInlinePathCandidate('README.md')).toEqual({ path: 'README.md' })
  })

  it('leaves code that only looks a bit like a path alone', () => {
    for (const text of ['useChat()', 'e.g.', 'v1.2', 'foo.bar', 'npm run dev', 'https://x.dev/a.ts', 'a//b.ts', 'src/', 'Array.prototype.map']) {
      expect(parseInlinePathCandidate(text), text).toBeNull()
    }
  })
})

describe('resolveProjectPath', () => {
  it('joins relative paths onto the project root and keeps absolute ones', () => {
    expect(resolveProjectPath('./src/a.ts', '/p/app/')).toBe('/p/app/src/a.ts')
    expect(resolveProjectPath('/abs/b.ts', '/p/app')).toBe('/abs/b.ts')
    expect(resolveProjectPath('c.ts', null)).toBe('c.ts')
  })
})

describe('project-links', () => {
  it('detects Windows and Unix absolute project paths', () => {
    expect(isAbsoluteProjectPath('E:/Jait/apps/web/src/App.tsx')).toBe(true)
    expect(isAbsoluteProjectPath('/project/Jait/apps/web/src/App.tsx')).toBe(true)
    expect(isAbsoluteProjectPath('https://example.com')).toBe(false)
    expect(isAbsoluteProjectPath('apps/web/src/App.tsx')).toBe(false)
  })

  it('parses project link targets with optional line and column info', () => {
    expect(parseProjectLinkTarget('E:/Jait/apps/web/src/App.tsx#L58C4')).toEqual({
      path: 'E:/Jait/apps/web/src/App.tsx',
      line: 58,
      column: 4,
    })
    expect(parseProjectLinkTarget('/project/Jait/apps/web/src/App.tsx#L10')).toEqual({
      path: '/project/Jait/apps/web/src/App.tsx',
      line: 10,
    })
    expect(parseProjectLinkTarget('https://example.jait.dev/home/user/project/apps/web/src/components/chat/message.tsx#L116')).toEqual({
      path: '/home/user/project/apps/web/src/components/chat/message.tsx',
      line: 116,
    })
    expect(parseProjectLinkTarget('E:/Jait/apps/web/src/App.tsx:58:4')).toEqual({
      path: 'E:/Jait/apps/web/src/App.tsx',
      line: 58,
      column: 4,
    })
    expect(parseProjectLinkTarget('/project/Jait/apps/web/src/App.tsx:10')).toEqual({
      path: '/project/Jait/apps/web/src/App.tsx',
      line: 10,
    })
    expect(parseProjectLinkTarget('https://example.jait.dev/home/user/project/apps/web/src/components/chat/message.tsx:116')).toEqual({
      path: '/home/user/project/apps/web/src/components/chat/message.tsx',
      line: 116,
    })
    expect(parseProjectLinkTarget('file:///project/Jait/apps/web/src/App.tsx#L10')).toEqual({
      path: '/project/Jait/apps/web/src/App.tsx',
      line: 10,
    })
    expect(parseProjectLinkTarget('file:///C:/Jait/apps/web/src/App.tsx#L58C4')).toEqual({
      path: 'C:/Jait/apps/web/src/App.tsx',
      line: 58,
      column: 4,
    })
    expect(parseProjectLinkTarget('https://example.com')).toBeNull()
  })

  it('recognizes relative Markdown destinations with escaped filenames and locations', () => {
    expect(parseProjectLinkTarget('Rueckmeldungen.md')).toEqual({ path: 'Rueckmeldungen.md' })
    expect(parseProjectLinkTarget('docs/R%C3%BCckmeldung%20Entwurf.md#L12C4')).toEqual({
      path: 'docs/Rückmeldung Entwurf.md', line: 12, column: 4,
    })
    expect(parseProjectLinkTarget('./R%C3%BCckmeldung%20%231.md:12:4')).toEqual({
      path: './Rückmeldung #1.md', line: 12, column: 4,
    })
    expect(parseProjectLinkTarget('../R%C3%BCckmeldung.md')).toEqual({ path: '../Rückmeldung.md' })
  })

  it('leaves fragments, relative routes with queries, and non-file schemes out of file handling', () => {
    for (const href of ['#L12', 'settings', 'settings?q=guide.md', 'mailto:team@example.com', 'javascript:123', 'data:image/png;base64,test.png', 'file%00.md']) {
      expect(parseProjectLinkTarget(href), href).toBeNull()
    }
  })

  it('returns null for malformed percent-encoded paths instead of throwing', () => {
    expect(parseProjectLinkTarget('/project/Jait/apps/web/src/%E0%A4%A.tsx#L10')).toBeNull()
    expect(parseProjectLinkTarget('https://example.jait.dev/project/%E0%A4%A.tsx#L10')).toBeNull()
  })

  it('does not misread numeric path suffixes as line numbers for non-file paths', () => {
    expect(parseProjectLinkTarget('/project/Jait/releases/2026')).toEqual({
      path: '/project/Jait/releases/2026',
    })
  })

  it('checks whether a path is inside the current project', () => {
    expect(isPathWithinProject('E:/Jait/apps/web/src/App.tsx', 'E:/Jait')).toBe(true)
    expect(isPathWithinProject('E:/Other/App.tsx', 'E:/Jait')).toBe(false)
    expect(isPathWithinProject('/project/Jait/apps/web/src/App.tsx', '/project/Jait')).toBe(true)
    expect(isPathWithinProject('apps/web/src/App.tsx', '/project/Jait')).toBe(true)
    expect(isPathWithinProject('../Other/App.tsx', '/project/Jait')).toBe(false)
  })

  it('derives a fallback project root from a file path', () => {
    expect(getProjectRootForPath('E:/Jait/apps/web/src/App.tsx')).toBe('E:/Jait/apps/web/src')
    expect(getProjectRootForPath('/project/Jait/apps/web/src/App.tsx')).toBe('/project/Jait/apps/web/src')
  })
})
