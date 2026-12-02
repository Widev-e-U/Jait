import { ArrowUpCircle, Loader2 as SpinnerIcon } from 'lucide-react'

import { cn } from '@/lib/utils'
import { Button } from '@/components/ui/button'
import { PatchNotesTooltip } from '@/components/settings/PatchNotesTooltip'
import type { ReleaseNote, UpdateInfo } from '@/components/settings/SettingsPage'

interface UpdateButtonProps {
  appPlatform: 'web' | 'desktop' | 'capacitor'
  updateInfo: UpdateInfo | null | undefined
  releases: ReleaseNote[] | null | undefined
  updateApplying: boolean
  desktopUpdateLabel?: string | null
  updateAwaitingRestart: boolean
  onApplyUpdate: () => Promise<unknown>
  collapsed?: boolean
}

export function UpdateButton({ appPlatform, updateInfo, releases, updateApplying, desktopUpdateLabel, updateAwaitingRestart, onApplyUpdate, collapsed = false }: UpdateButtonProps) {
  if (!updateInfo?.hasUpdate) return null

  const busy = updateApplying || (appPlatform === 'web' && updateAwaitingRestart)
  const busyLabel = desktopUpdateLabel ?? 'Updating...'

  return (
    <PatchNotesTooltip targetVersion={updateInfo.latestVersion} notes={releases} side="right">
      <Button
        onClick={() => { void onApplyUpdate() }}
        variant="outline"
        size="sm"
        disabled={busy || (appPlatform === 'capacitor' && !updateInfo.downloadUrl)}
        aria-label={busy ? busyLabel : `Update to v${updateInfo.latestVersion}`}
        className={cn(
          collapsed ? 'h-9 w-full px-0' : 'h-8 px-2',
          'shrink-0 border-amber-500/30 bg-amber-500/10 text-amber-700 hover:bg-amber-500/15 hover:text-amber-800 dark:text-amber-300',
          desktopUpdateLabel && 'disabled:opacity-100',
        )}
      >
        {busy ? <SpinnerIcon className="h-3.5 w-3.5 motion-safe:animate-spin" /> : <ArrowUpCircle className="h-3.5 w-3.5" />}
        {!collapsed && <span className="hidden sm:inline">{busy ? busyLabel : `v${updateInfo.latestVersion}`}</span>}
      </Button>
    </PatchNotesTooltip>
  )
}
