import type { PlanTemplate } from '@jait/shared'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'

import { PlanTemplateForm } from './PlanTemplatePicker'

const noop = () => {}

function textOf(html: string): string {
  return html.replace(/<!--.*?-->/g, '').replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ')
}

const templates: PlanTemplate[] = [
  {
    id: 'research-report',
    title: 'Research a question and write a sourced report',
    description: 'Gather sources from the web and draft a report.',
    parameters: [
      { name: 'question', description: 'The research question' },
      { name: 'report', description: 'Path of the report', default: 'docs/research/report.md' },
    ],
    tasks: [
      { id: 'sources', title: 'Gather sources', description: '', verification: [] },
      { id: 'draft', title: 'Draft', description: '', verification: [] },
    ],
  },
]

describe('PlanTemplateForm', () => {
  it('lists the template, its tasks and parameters, marks required ones, and says tasks need approval', () => {
    const html = textOf(renderToStaticMarkup(
      <PlanTemplateForm
        templates={templates}
        templateId="research-report"
        values={{ question: 'Which queues are exactly-once?' }}
        busy={false}
        onTemplateChange={noop}
        onValueChange={noop}
        onSubmit={noop}
        onCancel={noop}
      />,
    ))
    expect(html).toContain('Research a question and write a sourced report')
    expect(html).toContain('sources')
    expect(html).toContain('question (required)')
    expect(html).not.toContain('report (required)')
    expect(html).toContain('approve each one before you run the plan')
  })
})
