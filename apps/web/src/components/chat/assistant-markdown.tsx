import { useEffect, useMemo, useState, memo, useDeferredValue, type ComponentProps } from 'react'
import ReactMarkdown, { defaultUrlTransform, type Components } from 'react-markdown'
import remarkGfm from 'remark-gfm'
import {
  CodeBlock,
  CodeBlockActions,
  CodeBlockCopyButton,
  CodeBlockFilename,
  CodeBlockHeader,
  CodeBlockTitle,
} from '@/components/ai-elements/code-block'
import { cn } from '@/lib/utils'
import { FileIcon } from '@/components/icons/file-icons'
import { parseInlinePathCandidate, parseProjectLinkTarget } from '@/lib/project-links'
import { getChatImageSource, resolveChatImageUrl } from '@/lib/chat-image-url'
import { useGatewayImage } from '@/hooks/useGatewayImage'
import { safeNotificationLink } from '@jait/shared'
import { parseFileDownloadLink } from '@/components/ui/file-download-link'
import { MessageLink } from '@/components/ui/message-link'
import { TooltipHint } from '@/components/ui/tooltip'
import { ChatImageConsent } from './chat-image-consent'
import { OpenUIBlock } from './openui-block'
import { LoadingIndicator } from '@/components/ui/loading-state'

/**
 * Shared assistant-markdown renderer: syntax-highlighted code blocks, project
 * file links, and image previews. Used by both the main chat feed and any
 * tool-call surface (e.g. sub-agent output) that should render markdown
 * identically to a normal assistant reply.
 */

function ChatMarkdownImage({ src, sessionId, ...props }: ComponentProps<'img'> & { sessionId?: string | null }) {
  const image = typeof src === 'string' ? getChatImageSource(resolveChatImageUrl(src, undefined, sessionId)) : null
  return <ChatImagePreview key={image?.src} source={image?.src ?? null} externalHost={image?.externalHost} {...props} />
}

function ChatImagePreview({ source, externalHost, alt, ...props }: Omit<ComponentProps<'img'>, 'src'> & {
  source: string | null
  externalHost?: string
}) {
  const [requested, setRequested] = useState(false)
  const [unavailable, setUnavailable] = useState(false)
  const { src: displaySrc, failed } = useGatewayImage(externalHost && !requested ? null : source)
  if (externalHost && !requested) {
    return <ChatImageConsent host={externalHost} alt={alt} onLoad={() => setRequested(true)} />
  }
  if (!source || failed || unavailable) {
    return <span className="inline-flex rounded-md border border-dashed border-border/70 px-2 py-1 text-xs text-muted-foreground">image unavailable</span>
  }
  if (!displaySrc) {
    return <span role="status" className="inline-flex items-center gap-2 text-xs text-muted-foreground"><LoadingIndicator /> Loading image…</span>
  }
  return (
    <a href={displaySrc} target="_blank" rel="noreferrer" className="not-prose block overflow-hidden rounded-xl border border-border/60 bg-muted/20 no-underline">
      <img {...props} src={displaySrc} alt={alt ?? 'Chat image'} loading="lazy" referrerPolicy="no-referrer" className="max-h-[28rem] w-full object-contain bg-background/80" onError={() => setUnavailable(true)} />
    </a>
  )
}

export type OnOpenPath = (path: string, line?: number, column?: number) => Promise<void> | void

// Long agent chats routinely contain hundreds of code blocks. Evicting at 120
// made every scroll back into older messages re-run full shiki tokenization
// (heavy per-block work), which is a large part of why long chats lagged.
const CODE_HIGHLIGHT_CACHE_LIMIT = 600
const STREAMING_HIGHLIGHT_DELAY_MS = 150
const codeHighlightCache = new Map<string, string | null>()
const CODE_HTML_MATCHER = /<pre[^>]*><code>([\s\S]*)<\/code><\/pre>/

type CodeHighlightTheme = 'github-dark' | 'github-light'

function normalizeCodeLanguage(language: string): string {
  const normalized = language.toLowerCase()
  const aliases: Record<string, string> = {
    'c#': 'csharp',
    'c++': 'cpp',
    docker: 'dockerfile',
    js: 'javascript',
    md: 'markdown',
    plain: 'txt',
    plaintext: 'txt',
    py: 'python',
    rb: 'ruby',
    sh: 'bash',
    shell: 'bash',
    ts: 'typescript',
    yml: 'yaml',
    zsh: 'bash',
  }
  return (aliases[normalized] ?? normalized) || 'txt'
}

function getCodeHighlightCacheKey(code: string, language: string, theme: string): string {
  return `${theme}\0${normalizeCodeLanguage(language)}\0${code}`
}

function rememberHighlightedCode(key: string, value: string | null) {
  if (codeHighlightCache.size >= CODE_HIGHLIGHT_CACHE_LIMIT) {
    const oldestKey = codeHighlightCache.keys().next().value
    if (oldestKey) codeHighlightCache.delete(oldestKey)
  }
  codeHighlightCache.set(key, value)
}

function getCurrentCodeTheme(): CodeHighlightTheme {
  if (typeof document === 'undefined') return 'github-light'
  return document.documentElement.classList.contains('dark') ? 'github-dark' : 'github-light'
}

function useCodeHighlightTheme(): CodeHighlightTheme {
  const [theme, setTheme] = useState<CodeHighlightTheme>(getCurrentCodeTheme)

  useEffect(() => {
    setTheme(getCurrentCodeTheme())
    if (typeof MutationObserver === 'undefined') return

    const observer = new MutationObserver(() => setTheme(getCurrentCodeTheme()))
    observer.observe(document.documentElement, { attributeFilter: ['class'] })
    return () => observer.disconnect()
  }, [])

  return theme
}

export function getCodeHighlightDelay(isStreaming: boolean): number {
  return isStreaming ? STREAMING_HIGHLIGHT_DELAY_MS : 0
}

export async function highlightCodeHtml(
  code: string,
  language: string,
  theme: CodeHighlightTheme,
): Promise<string | null> {
  const cacheKey = getCodeHighlightCacheKey(code, language, theme)
  if (codeHighlightCache.has(cacheKey)) {
    return codeHighlightCache.get(cacheKey) ?? null
  }

  const shiki = await import('shiki/bundle/web').catch(() => null)
  if (!shiki) return null

  const render = async (lang: string) => {
    const html = await shiki.codeToHtml(code, { lang: lang as any, theme })
    return html.match(CODE_HTML_MATCHER)?.[1] ?? null
  }

  try {
    const highlighted = await render(normalizeCodeLanguage(language))
    rememberHighlightedCode(cacheKey, highlighted)
    return highlighted
  } catch {
    try {
      const highlighted = await render('txt')
      rememberHighlightedCode(cacheKey, highlighted)
      return highlighted
    } catch {
      rememberHighlightedCode(cacheKey, null)
      return null
    }
  }
}

function HighlightedCode({
  code,
  language,
  className,
  isStreaming,
}: {
  code: string
  language: string
  className?: string
  isStreaming: boolean
}) {
  const theme = useCodeHighlightTheme()
  const cacheKey = getCodeHighlightCacheKey(code, language, theme)
  const [highlightedResult, setHighlightedResult] = useState<{
    cacheKey: string
    html: string | null
  } | null>(null)
  const highlightedHtml = highlightedResult?.cacheKey === cacheKey
    ? highlightedResult.html
    : null

  useEffect(() => {
    let cancelled = false
    let timeoutId: ReturnType<typeof setTimeout> | undefined

    const highlight = async () => {
      const html = await highlightCodeHtml(code, language, theme)
      if (!cancelled) setHighlightedResult({ cacheKey, html })
    }

    const delay = getCodeHighlightDelay(isStreaming)
    if (delay > 0) {
      timeoutId = setTimeout(() => void highlight(), delay)
    } else {
      void highlight()
    }

    return () => {
      cancelled = true
      if (timeoutId) clearTimeout(timeoutId)
    }
  }, [cacheKey, code, isStreaming, language, theme])

  if (!highlightedHtml) {
    return <code className={cn(className, 'whitespace-pre')}>{code}</code>
  }

  return <code className={cn(className, 'whitespace-pre')} dangerouslySetInnerHTML={{ __html: highlightedHtml }} />
}

/** Agent text uses the composer's and user messages' 0.9rem size; the 1.5 line height is what text-base gave before. */
export function proseClassName(_compact?: boolean) {
  return 'prose dark:prose-invert max-w-none break-words [overflow-wrap:anywhere] prose-pre:bg-muted prose-pre:border prose-pre:max-w-full prose-pre:overflow-x-auto prose-code:before:content-none prose-code:after:content-none prose-p:leading-relaxed leading-normal [font-size:0.9rem]'
}

function getFileLinkLabel(path: string): string {
  const normalized = path.replace(/\\/g, '/')
  const parts = normalized.split('/')
  return parts[parts.length - 1] ?? normalized
}

function ProjectPathLink({
  href,
  target,
  onOpenPath,
}: {
  href?: string
  target: NonNullable<ReturnType<typeof parseProjectLinkTarget>>
  onOpenPath: OnOpenPath
}) {
  const fileName = getFileLinkLabel(target.path)
  const location = target.line
    ? `L${target.line}${target.column ? `:${target.column}` : ''}`
    : null

  return (
    <TooltipHint content={target.path}>
    <a
      href={href}
      className={cn(
        'not-prose inline-flex max-w-full items-center gap-1.5 rounded-md border border-border/70 bg-muted/45 px-2 py-1 align-middle text-xs font-medium leading-normal text-foreground no-underline transition-colors hover:bg-muted focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2',
      )}
      onClick={(event) => {
        event.preventDefault()
        void onOpenPath(target.path, target.line, target.column)
      }}
    >
      <FileIcon filename={fileName} className="h-3.5 w-3.5 shrink-0" />
      <span className="-my-0.5 max-w-[220px] truncate py-0.5">{fileName}</span>
      {location ? (
        <span className="shrink-0 rounded bg-background/80 px-1 py-0.5 text-2xs text-muted-foreground">
          {location}
        </span>
      ) : null}
    </a>
    </TooltipHint>
  )
}

export function buildMarkdownComponents(
  onOpenPath?: OnOpenPath,
  isStreaming = false,
  onOpenUIAction?: (message: string) => void,
  sessionId?: string | null,
): Components | undefined {
  return {
    pre: ({ children }) => <>{children}</>,
    code: ({ node, className, children, ref: _ref, ...props }: any) => {
      const inline = node?.position?.start.line === node?.position?.end.line && !className
      if (!inline) {
        const language = typeof className === 'string'
          ? className.replace(/^language-/, '').split(' ')[0] || 'text'
          : 'text'
        const code = String(children ?? '').replace(/\n$/, '')
        if (language.toLowerCase() === 'openui') {
          return <OpenUIBlock code={code} isStreaming={isStreaming} onSendReply={onOpenUIAction} onOpenPath={onOpenPath} />
        }
        return (
          <CodeBlock code={code} language={language}>
            <CodeBlockHeader>
              <CodeBlockTitle>
                <CodeBlockFilename>{language}</CodeBlockFilename>
              </CodeBlockTitle>
              <CodeBlockActions>
                <CodeBlockCopyButton />
              </CodeBlockActions>
            </CodeBlockHeader>
            <div className="overflow-x-auto px-3 py-2 text-sm">
              <HighlightedCode code={code} language={language} className={className} isStreaming={isStreaming} />
            </div>
          </CodeBlock>
        )
      }

      const codeClassName = cn(
        'not-prose inline-flex max-w-full items-baseline rounded-md border border-border/70 bg-muted/45 px-2 py-1 align-middle font-mono text-xs font-medium leading-normal text-foreground',
        'shadow-[inset_0_1px_0_hsl(var(--background)/0.55)]',
      )
      const pathTarget = onOpenPath ? parseInlinePathCandidate(String(children ?? '')) : null
      if (pathTarget && onOpenPath) {
        return (
          <TooltipHint content={`Open ${pathTarget.path}`}>
            <button
              type="button"
              data-chat-path={pathTarget.path}
              className={cn(codeClassName, 'cursor-pointer items-center gap-1 hover:border-primary/50 hover:bg-muted hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring')}
              onClick={(event) => {
                event.preventDefault()
                void onOpenPath(pathTarget.path, pathTarget.line, pathTarget.column)
              }}
            >
              <FileIcon filename={getFileLinkLabel(pathTarget.path)} className="h-3 w-3 shrink-0 self-center" />
              <span className="-my-0.5 max-w-[32rem] truncate py-0.5 sm:max-w-[40rem]">{children}</span>
            </button>
          </TooltipHint>
        )
      }

      return (
        <code className={codeClassName} {...props}>
          <span className="-my-0.5 max-w-[32rem] truncate py-0.5 sm:max-w-[40rem]">{children}</span>
        </code>
      )
    },
    a: ({ href, ref: _ref, ...props }) => {
      if (parseFileDownloadLink(href)) return <MessageLink href={href} {...props} />
      // Resolve Jait pages before absolute project paths. Web URLs remain web URLs,
      // even when their pathname ends in a file extension.
      const target = onOpenPath && !safeNotificationLink(href) && !/^(?:https?:)?\/\//i.test(href ?? '')
        ? parseProjectLinkTarget(href) : null
      if (!target || !onOpenPath) return <MessageLink href={href} {...props} />

      return <ProjectPathLink href={href} target={target} onOpenPath={onOpenPath} />
    },
    table: ({ children, ref: _ref, node: _node, ...props }) => (
      <div className="my-0 w-full max-w-full overflow-x-auto">
        <table
          className={cn(props.className, 'w-max min-w-full')}
          {...props}
        >
          {children}
        </table>
      </div>
    ),
    img: ({ node: _node, ref: _ref, ...props }) => <ChatMarkdownImage {...props} sessionId={sessionId} />,
  }
}

// Keep the expensive parser behind a memo boundary: an urgent render with
// unchanged deferred content must reuse its tree instead of parsing it again.
const MarkdownTree = memo(function MarkdownTree({
  content,
  components,
}: {
  content: string
  components: Components | undefined
}) {
  return (
    <ReactMarkdown
      remarkPlugins={[remarkGfm]}
      components={components}
      urlTransform={(url, key) => {
        const safeUrl = defaultUrlTransform(url)
        // A bare filename with a line suffix looks like a URL scheme to Markdown.
        if (!safeUrl && key === 'href' && /^[^:/\\?#]+:\d+(?::\d+)?$/.test(url)) {
          const relativeUrl = `./${url}`
          if (parseProjectLinkTarget(relativeUrl)) return relativeUrl
        }
        return safeUrl
      }}
    >
      {content}
    </ReactMarkdown>
  )
})

function StaticMarkdown({
  content,
  compact,
  isStreaming,
  onOpenPath,
  onOpenUIAction,
  sessionId,
}: {
  content: string
  compact?: boolean
  isStreaming: boolean
  onOpenPath?: OnOpenPath
  onOpenUIAction?: (message: string) => void
  sessionId?: string | null
}) {
  const components = useMemo(
    () => buildMarkdownComponents(onOpenPath, isStreaming, onOpenUIAction, sessionId),
    [isStreaming, onOpenPath, onOpenUIAction, sessionId],
  )
  // A streaming assistant message re-parses its entire markdown on every token
  // flush, and that cost grows with message length — in long chats it starts
  // competing with scroll/input. `useDeferredValue` lets each flush paint with
  // the previous parsed tree immediately, then re-parses at lower priority.
  // The deferred value always converges to the latest content, so the final
  // render is exact; during streaming it just stops blocking the main thread.
  const deferredContent = useDeferredValue(content)
  return (
    <div className={proseClassName(compact)}>
      <MarkdownTree content={deferredContent} components={components} />
    </div>
  )
}

/** Renders markdown exactly like a normal assistant chat reply — syntax-highlighted code blocks, project file links, image previews. */
export const AssistantMarkdown = memo(function AssistantMarkdown({
  content,
  compact,
  isStreaming = false,
  onOpenPath,
  onOpenUIAction,
  sessionId,
}: {
  content: string
  compact?: boolean
  isStreaming?: boolean
  preferLlmUi?: boolean
  onOpenPath?: OnOpenPath
  onOpenUIAction?: (message: string) => void
  sessionId?: string | null
}) {
  return (
    <StaticMarkdown
      content={content}
      compact={compact}
      isStreaming={isStreaming}
      onOpenPath={onOpenPath}
      onOpenUIAction={onOpenUIAction}
      sessionId={sessionId}
    />
  )
})
AssistantMarkdown.displayName = 'AssistantMarkdown'
