import { createRoot } from 'react-dom/client'
import { ArchitectureWorkspace } from '@/components/project/architecture-workspace'
import '@/index.css'

createRoot(document.getElementById('root')!).render(
  <main className="mx-auto my-6 h-[28rem] max-w-lg overflow-hidden rounded-lg border">
    <ArchitectureWorkspace projectRoot="/repo" theme="dark" />
  </main>,
)
