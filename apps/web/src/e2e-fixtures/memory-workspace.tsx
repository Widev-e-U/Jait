import { createRoot } from 'react-dom/client'
import { MemoryPage } from '@/components/reminders/RemindersPage'
import { TooltipProvider } from '@/components/ui/tooltip'
import { AuthProvider } from '@/hooks/useAuth'
import '@/index.css'

createRoot(document.getElementById('root')!).render(
  <AuthProvider>
    <TooltipProvider>
      <main className="h-dvh overflow-y-auto">
        <MemoryPage />
      </main>
    </TooltipProvider>
  </AuthProvider>,
)
