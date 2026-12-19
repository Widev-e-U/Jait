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
  desktopUpdatePercent?: number | null
  updateAwaitingRestart: boolean
  onApplyUpdate: () => Promise<unknown>
  collapsed?: boolean
}

const RING_RADIUS = 14
const RING_CIRCUMFERENCE = 2 * Math.PI * RING_RADIUS

export function UpdateButton({ appPlatform, updateInfo, releases, updateApplying, desktopUpdateLabel, desktopUpdatePercent, updateAwaitingRestart, onApplyUpdate, collapsed }: UpdateButtonProps) {
  if (!updateInfo?.hasUpdate) return null

  const busy = updateApplying || (appPlatform === 'web' && updateAwaitingRestart)
  const busyLabel = desktopUpdateLabel ?? 'Updating...'
  const inSidebar = typeof collapsed === 'boolean'
  const percent = busy && desktopUpdatePercent != null && Number.isFinite(desktopUpdatePercent)
    ? Math.min(100, Math.max(0, Math.floor(desktopUpdatePercent)))
    : null
  // In the collapsed rail the "Downloading NN%" text is hidden, so carry the
  // percent inside the circular progress ring that replaces the spinner.
  const showPercentRing = inSidebar && collapsed && percent !== null

  return (
    <PatchNotesTooltip targetVersion={updateInfo.latestVersion} notes={releases} side="right">
      <Button
        onClick={() => { void onApplyUpdate() }}
        variant="outline"
        size="sm"
        disabled={busy || (appPlatform === 'capacitor' && !updateInfo.downloadUrl)}
        aria-label={busy ? busyLabel : `Update to v${updateInfo.latestVersion}`}
        className={cn(
          inSidebar ? 'h-9 w-full justify-start gap-0 overflow-hidden px-0' : 'h-8 px-2',
          'shrink-0 border-amber-500/30 bg-amber-500/10 text-amber-700 hover:bg-amber-500/15 hover:text-amber-800 dark:text-amber-300',
          desktopUpdateLabel && 'disabled:opacity-100',
        )}
      >
        {inSidebar ? (
          <>
            <span className="flex w-[37px] shrink-0 items-center justify-center">
              {showPercentRing ? (
                <span data-testid="sidebar-update-progress-ring" aria-hidden="true" className="relative size-8 shrink-0 p-[3px]">
                  <svg className="block h-full w-full" style={{ width: '100%', height: '100%' }} viewBox="0 0 32 32" aria-hidden="true">
                    <circle cx="16" cy="16" r={RING_RADIUS} fill="none" stroke="currentColor" strokeWidth="3" opacity="0.25" />
                    <circle cx="16" cy="16" r={RING_RADIUS} fill="none" stroke="currentColor" strokeWidth="3" strokeLinecap="round" strokeDasharray={RING_CIRCUMFERENCE} strokeDashoffset={RING_CIRCUMFERENCE * (1 - (percent ?? 0) / 100)} transform="rotate(-90 16 16)" className="transition-[stroke-dashoffset] duration-200 ease-out motion-reduce:transition-none" />
                  </svg>
                  <span className={`absolute inset-[3px] flex translate-y-[0.5px] items-center justify-center px-0.5 font-semibold leading-none tabular-nums ${percent === 100 ? 'text-[5.5px]' : 'text-[6.5px]'}`}>{percent}%</span>
                </span>
              ) : busy ? <SpinnerIcon className="h-3.5 w-3.5 motion-safe:animate-spin" /> : <ArrowUpCircle className="h-3.5 w-3.5" />}
            </span>
            <span aria-hidden={collapsed || undefined} className={cn('w-[168px] shrink-0 truncate pr-3 text-left transition-opacity duration-150 ease-out motion-reduce:transition-none', collapsed ? 'pointer-events-none opacity-0' : 'opacity-100')}>
              {busy ? busyLabel : `v${updateInfo.latestVersion}`}
            </span>
          </>
        ) : (
          <>
            {busy ? <SpinnerIcon className="h-3.5 w-3.5 motion-safe:animate-spin" /> : <ArrowUpCircle className="h-3.5 w-3.5" />}
            <span className="hidden sm:inline">{busy ? busyLabel : `v${updateInfo.latestVersion}`}</span>
          </>
        )}
      </Button>
    </PatchNotesTooltip>
  )
}
