import { createRoot } from 'react-dom/client'
import { TodoPage } from '@/components/todo/TodoPage'
import { TooltipProvider } from '@/components/ui/tooltip'
import '@/index.css'

createRoot(document.getElementById('root')!).render(
  <TooltipProvider>
    <main className="min-h-dvh bg-background p-6 text-foreground">
      <TodoPage provider="codex" model="fixture-model" />
    </main>
  </TooltipProvider>,
)
