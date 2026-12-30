import { describe, expect, it } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'

import {
  AssistantMarkdown,
  getCodeHighlightDelay,
  highlightCodeHtml,
} from './assistant-markdown'
import { MessageResponse } from '@/components/ai-elements/message'
import { formatOpenUIActionMessage } from './openui-block'

describe('AssistantMarkdown', () => {
  it('keeps streaming assistant content formatted as Markdown', () => {
    const markup = renderToStaticMarkup(
      <AssistantMarkdown content={'## Result\n\n- first\n- second'} isStreaming />,
    )

    expect(markup).toContain('<h2>Result</h2>')
    expect(markup).toContain('<li>first</li>')
    expect(markup).not.toContain('data-streaming-text')
  })

  it.each([false, true])('renders OpenUI alongside Markdown (streaming: %s)', (isStreaming) => {
    const content = 'Before\n\n```openui\nroot = Panel("Status", [metric, tasks])\nmetric = Metric("Done", "3", "of 5")\ntasks = Checklist("Next", ["Review", "Test"])\n```\n\nAfter'
    const html = renderToStaticMarkup(<AssistantMarkdown content={content} isStreaming={isStreaming} />)
    expect(html).toContain('Before')
    expect(html).toContain('After')
    expect(html).toContain('Status')
    expect(html).toContain('Done')
    expect(html).toContain('Review')
    expect(html).toContain('type="checkbox"')
    expect(html).not.toContain('language-openui')
  })

  it('renders OpenUI in the message flow unless the Panel asks for a card', () => {
    const block = (variant: string) => `Intro\n\n\`\`\`openui\nroot = Panel("Summary", [metric]${variant})\nmetric = Metric("Done", "3")\n\`\`\``
    const flow = renderToStaticMarkup(<AssistantMarkdown content={block('')} />)
    const card = renderToStaticMarkup(<AssistantMarkdown content={block(', "card"')} />)
    expect(flow).toContain('data-openui-variant="flow"')
    expect(flow).not.toContain('bg-card')
    expect(card).toContain('data-openui-variant="card"')
    expect(card).toContain('bg-card')
    for (const html of [flow, card]) {
      expect(html.indexOf('Intro')).toBeLessThan(html.indexOf('Summary'))
      expect(html).toContain('Done')
    }
  })

  it('renders an unfinished OpenUI fence as it streams', () => {
    const html = renderToStaticMarkup(<AssistantMarkdown isStreaming content={'```openui\nroot = Panel("Live", [metric])\nmetric = Metric("Count", "2", "items")'} />)
    expect(html).toContain('Live')
    expect(html).toContain('Count')
  })

  it('keeps malformed OpenUI source and HTML out of the response', () => {
    const html = renderToStaticMarkup(<AssistantMarkdown content={'```openui\n<script>alert(1)</script>\n```'} />)
    expect(html).not.toContain('OpenUI source')
    expect(html).not.toContain('alert(1)')
    expect(html).not.toContain('<script>')
  })

  it('renders rich OpenUI layouts, charts, tables, tabs, badges, callouts, and forms', () => {
    const content = [
      '```openui',
      'root = Panel("Release Overview", [badges, stats, notice, prog, kv, tbl, bar, line, tabs, form, actions])',
      'badges = Row([b1, b2])',
      'b1 = Badge("Healthy", "success")',
      'b2 = Badge("v1.2", "info")',
      'stats = Grid(2, [m1, m2])',
      'm1 = Metric("Latency", "42ms", "p95")',
      'm2 = Metric("Errors", "0")',
      'notice = Callout("warning", "Heads up", "Staging only")',
      'prog = Progress("Rollout", 75, 100, "75% complete")',
      'kv = KeyValue([kv1])',
      'kv1 = KV("Host", "movable-base")',
      'tbl = Table(["Service", "Status"], [["Gateway", "OK"], ["Worker", "OK"]], "Services")',
      'bar = BarChart("Throughput", ["API", "DB"], [120, 85], "req/s")',
      'line = LineChart("CPU Trend", ["10:00", "10:05", "10:10"], [22, 35, 29], "%")',
      'tabs = Tabs([tab1, tab2])',
      'tab1 = Tab("Summary", [t1])',
      't1 = Text("All checks green")',
      'tab2 = Tab("Logs", [t2])',
      't2 = Text("No warnings")',
      'form = Form("deploy", "Deploy Options", [f1, f2, f3], "Confirm")',
      'f1 = Input("env", "Environment", "staging", "staging")',
      'f2 = Select("region", "Region", ["eu-central", "us-east"], "eu-central")',
      'f3 = Toggle("dryRun", "Dry run", true)',
      'actions = Row([btn])',
      'btn = ActionButton("Run checks", "Run healthcheck now", "default")',
      '```',
    ].join('\n')
    const html = renderToStaticMarkup(<AssistantMarkdown content={content} onOpenUIAction={() => {}} />)
    expect(html).toContain('Release Overview')
    expect(html).toContain('Healthy')
    expect(html).toContain('42ms')
    expect(html).toContain('Heads up')
    expect(html).toContain('75% complete')
    expect(html).toContain('movable-base')
    expect(html).toContain('Gateway')
    expect(html).toContain('120 req/s')
    expect(html).toContain('CPU Trend')
    expect(html).toContain('All checks green')
    expect(html).toContain('Deploy Options')
    expect(html).toContain('eu-central')
    expect(html).toContain('Run checks')
  })

  it('formats OpenUI action and form submission replies cleanly', () => {
    expect(formatOpenUIActionMessage({ humanFriendlyMessage: 'Run tests' })).toBe('Run tests')
    expect(formatOpenUIActionMessage({
      type: 'openui_form_submit',
      formName: 'deploy',
      params: {
        title: 'Deploy Options',
        fieldLabels: { env: 'Environment', dryRun: 'Dry run' },
      },
      formState: {
        deploy: {
          env: { value: 'staging' },
          dryRun: { value: true },
        },
      },
    })).toBe('Submitted "Deploy Options":\n- Environment: staging\n- Dry run: Yes')
  })

  it('keeps Jait pages and external file URLs out of the project file opener', () => {
    const html = renderToStaticMarkup(<AssistantMarkdown
      content="[Todo](/todo?q=fix) [Web](https://example.com/readme.md) [File](/home/jakob/jait/README.md:3)"
      onOpenPath={() => {}} />)
    expect(html).toContain('href="/todo?q=fix"')
    expect(html).toContain('href="https://example.com/readme.md"')
    expect(html).toContain('target="_blank"')
    expect(html).toContain('README.md')
    expect(html).toContain('L3')
  })

  it('renders relative file links with their line reference', () => {
    const html = renderToStaticMarkup(<AssistantMarkdown
      content="[Feedback](Rueckmeldungen.md:12) [Unsafe](javascript:123)"
      onOpenPath={() => {}} />)
    expect(html).toContain('href="./Rueckmeldungen.md:12"')
    expect(html).toContain('L12')
    expect(html).not.toContain('href="javascript:')
  })

  it('offers downloads only for explicit download links', () => {
    const html = renderToStaticMarkup(<AssistantMarkdown
      content="[Download report.pdf](/api/project/download?path=%2Fproject%2Freport.pdf) [Source](/project/readme.md:3)"
      onOpenPath={() => {}} />)
    expect(html).toContain('download="report.pdf"')
    expect(html).toContain('aria-label="Download report.pdf"')
    expect(html).not.toContain('aria-label="Download readme.md"')
    expect(html).toContain('L3')
  })

  it('keeps linked images and consent buttons outside links, including formatted references', () => {
    const content = [
      '[**![Diagram][source]**][guide]',
      '[![Other](https://other.test/chart.png) Read **more**](https://docs.test/details)',
      '[source]: https://images.test/diagram.png',
      '[guide]: https://docs.test/guide',
    ].join('\n\n')
    const html = renderToStaticMarkup(<AssistantMarkdown content={content} />)
    expect(html).toContain('images.test')
    expect(html).toContain('other.test')
    expect(html).not.toContain('<img')
    expect(html).toContain('href="https://docs.test/guide"')
    expect(html).toContain('Open link</a>')
    expect(html).toContain('Read <strong>more</strong></a>')
    expect(html).not.toMatch(/<a [^>]+>(?:(?!<\/a>).)*<button/)
  })

  it('keeps Markdown images disabled on surfaces that suppress media', () => {
    const content = '[![Photo](https://images.test/card.png)](https://docs.test/guide)'
    const allowed = renderToStaticMarkup(<MessageResponse>{content}</MessageResponse>)
    expect(allowed).toContain('aria-label="Expand image Photo"')
    expect(allowed).toContain('href="https://docs.test/guide"')
    const blocked = renderToStaticMarkup(<MessageResponse allowImages={false}>{content}</MessageResponse>)
    expect(blocked).not.toContain('<img')
    expect(blocked).not.toContain('images.test')
    expect(blocked).not.toContain('Expand image')
  })

  it('highlights completed code without a debounce delay', () => {
    expect(getCodeHighlightDelay(false)).toBe(0)
    expect(getCodeHighlightDelay(true)).toBeGreaterThan(0)
  })

  it('produces token colors for fenced TypeScript code', async () => {
    const highlighted = await highlightCodeHtml(
      'const answer: number = 42',
      'ts',
      'github-dark',
    )

    expect(highlighted).toContain('style="color:')
    expect(highlighted).toContain('answer')
  })
})
