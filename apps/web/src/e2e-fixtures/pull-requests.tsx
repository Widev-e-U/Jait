import { createRoot } from 'react-dom/client'
import { PullRequestsPage } from '@/components/pull-requests/PullRequestsPage'
import { ConfirmDialogProvider } from '@/components/ui/confirm-dialog'
import { TooltipProvider } from '@/components/ui/tooltip'
import '@/index.css'

createRoot(document.getElementById('root')!).render(
  <TooltipProvider>
    <ConfirmDialogProvider>
      <div className="h-dvh">
        <PullRequestsPage repositories={[{
          id: 'release-tools',
          name: 'Release Tools',
          defaultBranch: 'main',
          localPath: '/workspace/release-tools',
          forgeUrl: 'https://github.com/sample/release-tools',
          source: 'local',
        }]} />
      </div>
    </ConfirmDialogProvider>
  </TooltipProvider>,
)
