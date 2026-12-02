/**
 * Creates a draft plan from a built-in template. The gateway fills the
 * template's placeholders and validates the result; every task arrives as
 * proposed, so the owner still approves each one before a run can start.
 */
import { useEffect, useState } from 'react'
import type { AutomationPlan, PlanTemplate } from '@jait/shared'
import { Loader2 } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { agentsApi } from '@/lib/agents-api'

export interface PlanTemplateFormProps {
  templates: readonly PlanTemplate[]
  templateId: string
  values: Readonly<Record<string, string>>
  busy: boolean
  onTemplateChange: (templateId: string) => void
  onValueChange: (name: string, value: string) => void
  onSubmit: () => void
  onCancel: () => void
}

/** The form alone, without gateway calls, so it can be rendered and checked in tests. */
export function PlanTemplateForm({
  templates, templateId, values, busy, onTemplateChange, onValueChange, onSubmit, onCancel,
}: PlanTemplateFormProps) {
  const template = templates.find((entry) => entry.id === templateId)
  return (
    <div className="space-y-2 border-b px-4 py-3 text-xs">
      <label className="flex flex-col gap-1">
        <span className="font-medium">Template</span>
        <select
          aria-label="Plan template"
          className="h-9 rounded border bg-background px-2 text-xs"
          value={templateId}
          onChange={(event) => onTemplateChange(event.target.value)}
        >
          {templates.map((entry) => <option key={entry.id} value={entry.id}>{entry.title}</option>)}
        </select>
      </label>
      {template && (
        <>
          <p className="text-muted-foreground">{template.description}</p>
          <ul className="list-inside list-disc text-muted-foreground">
            {template.tasks.map((task) => <li key={task.id}><span className="font-mono">{task.id}</span></li>)}
          </ul>
          {template.parameters.map((parameter) => (
            <label key={parameter.name} className="flex flex-col gap-1">
              <span>
                <span className="font-mono">{parameter.name}</span>
                {parameter.default === undefined ? ' (required)' : ''} · {parameter.description}
              </span>
              <Input
                aria-label={parameter.name}
                className="h-8 text-xs"
                placeholder={parameter.default ?? ''}
                value={values[parameter.name] ?? ''}
                onChange={(event) => onValueChange(parameter.name, event.target.value)}
              />
            </label>
          ))}
        </>
      )}
      <p className="text-muted-foreground">The draft's tasks are proposed. Review and approve each one before you run the plan.</p>
      <div className="flex gap-2">
        <Button size="sm" className="h-8 text-xs" disabled={busy || !template} onClick={onSubmit}>Create draft</Button>
        <Button size="sm" variant="outline" className="h-8 text-xs" disabled={busy} onClick={onCancel}>Cancel</Button>
      </div>
    </div>
  )
}

export function PlanTemplatePicker({
  repoId, onCreated, onCancel,
}: {
  repoId: string
  onCreated: (plan: AutomationPlan) => void
  onCancel: () => void
}) {
  const [templates, setTemplates] = useState<PlanTemplate[] | null>(null)
  const [templateId, setTemplateId] = useState('')
  const [values, setValues] = useState<Record<string, string>>({})
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    let cancelled = false
    agentsApi.listPlanTemplates()
      .then((list) => {
        if (cancelled) return
        setTemplates(list)
        setTemplateId(list[0]?.id ?? '')
      })
      .catch((err: unknown) => {
        if (!cancelled) setError(err instanceof Error ? err.message : String(err))
      })
    return () => { cancelled = true }
  }, [])

  const submit = async () => {
    setBusy(true)
    setError(null)
    try {
      const params = Object.fromEntries(Object.entries(values).filter(([, value]) => value.trim() !== ''))
      const filled = await agentsApi.instantiatePlanTemplate(templateId, params)
      onCreated(await agentsApi.createPlan(repoId, { title: filled.title, tasks: filled.tasks }))
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      setBusy(false)
    }
  }

  if (!templates) {
    return (
      <div className="border-b px-4 py-3 text-xs">
        {error ? <p className="text-destructive">{error}</p> : <Loader2 className="h-3.5 w-3.5 animate-spin text-muted-foreground" />}
      </div>
    )
  }
  return (
    <>
      <PlanTemplateForm
        templates={templates}
        templateId={templateId}
        values={values}
        busy={busy}
        onTemplateChange={(id) => { setTemplateId(id); setValues({}) }}
        onValueChange={(name, value) => setValues((previous) => ({ ...previous, [name]: value }))}
        onSubmit={() => void submit()}
        onCancel={onCancel}
      />
      {error && <p className="px-4 pb-2 text-xs text-destructive">{error}</p>}
    </>
  )
}
