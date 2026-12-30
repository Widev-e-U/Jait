import { emailSanitizer } from './email-content'
import { useMemo, useRef } from 'react'
import { Bold, Italic, List, Underline } from 'lucide-react'
import { Button } from '@/components/ui/button'

// Keep mail styles and inline image references inside a scriptless, offline document.
function editableDocument(source: string) {
  const clean = emailSanitizer.sanitize(source, {
    WHOLE_DOCUMENT: true, USE_PROFILES: { html: true },
    FORBID_TAGS: ['form', 'input', 'textarea', 'button', 'select', 'video', 'audio', 'link', 'meta', 'base'],
    FORBID_ATTR: ['autofocus', 'contenteditable', 'srcset'],
    RETURN_DOM: true,
  })
  const styles = Array.from(clean.querySelectorAll('head style'), node => node.outerHTML).join('')
  const content = clean.querySelector('body')?.innerHTML ?? ''
  return {
    styles,
    srcDoc: `<!doctype html><html><head><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:; form-action 'none'; base-uri 'none'">${styles}<style>body{margin:0;padding:12px;font:16px/1.5 system-ui;color:#171717;overflow-wrap:anywhere;outline:none;min-height:calc(100vh - 24px)}img,table{max-width:100%}pre{white-space:pre-wrap}p:first-child{margin-top:0}</style></head><body contenteditable="true" role="textbox" aria-label="Message">${content}</body></html>`,
  }
}

export function DraftBody({ source, onChange }: { source: string; onChange: (value: string) => void }) {
  const frame = useRef<HTMLIFrameElement>(null)
  const { styles, srcDoc } = useMemo(() => editableDocument(source), [source])
  return <div className="flex min-h-64 flex-1 flex-col overflow-hidden rounded-lg border">
    <div className="flex flex-wrap gap-1 bg-muted/40 p-1">
      {([['Bold', 'bold', Bold], ['Italic', 'italic', Italic], ['Underline', 'underline', Underline], ['Bullets', 'insertUnorderedList', List]] as const).map(([label, command, Icon]) =>
        <Button key={command} aria-label={label} variant="ghost" size="panel-icon"
          onMouseDown={event => event.preventDefault()} onClick={() => {
            frame.current?.contentWindow?.focus()
            frame.current?.contentDocument?.execCommand(command)
          }}><Icon /></Button>)}
    </div>
    <iframe ref={frame} title="Edit message" sandbox="allow-same-origin" className="w-full flex-1 bg-white" srcDoc={srcDoc}
      onLoad={event => {
        const doc = event.currentTarget.contentDocument
        if (!doc?.body) return
        doc.onclick = e => { if ((e.target as Element).closest('a')) e.preventDefault() }
        doc.ondrop = e => e.preventDefault()
        doc.oninput = () => onChange(`<html><head>${styles}</head><body>${doc.body.innerHTML}</body></html>`)
      }} />
  </div>
}
