import { useCallback, type RefObject } from 'react'

import { toggleDesktopProjectTreeVisibility } from '@/components/project/project-panel-layout'
import {
  collapseMobileProject,
  showMobileProjectPane,
  toggleMobileProjectPane,
} from '@/lib/mobile-project-layout'

interface UsePanelControllersOptions {
  activeProject: any
  activeSessionId: string | null
  closeProjectPanelRef: RefObject<(() => void) | null>
  consumeSuppressedUiSync: (key: string) => boolean
  isMobile: boolean
  prevProjectPanelPayloadRef: RefObject<string | null>
  sendUIState: any
  setMobileTreeTab: (tab: 'files' | 'git') => void
  setSavedProject: any
  setSavedScreenShare: any
  setSavedTerminal: any
  setShowProject: (show: boolean) => void
  setShowScreenShare: (show: boolean) => void
  setShowTerminal: (show: boolean) => void
  setTerminalFullscreen: (fullscreen: boolean) => void
  showProjectEditor: boolean
  showProjectRef: RefObject<boolean>
  showProjectTree: boolean
  applyProjectLayout: (layout: { tree: boolean; editor: boolean }, options?: { immediateSync?: boolean }) => void
}

export function usePanelControllers({
  activeProject,
  activeSessionId,
  closeProjectPanelRef,
  consumeSuppressedUiSync,
  isMobile,
  prevProjectPanelPayloadRef,
  sendUIState,
  setMobileTreeTab,
  setSavedProject,
  setSavedScreenShare,
  setSavedTerminal,
  setShowProject,
  setShowScreenShare,
  setShowTerminal,
  setTerminalFullscreen,
  showProjectEditor,
  showProjectRef,
  showProjectTree,
  applyProjectLayout,
}: UsePanelControllersOptions) {
  const openScreenSharePanel = useCallback(() => {
    setShowScreenShare(true)
    setSavedScreenShare({ open: true })
    if (consumeSuppressedUiSync('screen-share.panel')) return
    sendUIState('screen-share.panel', { open: true }, activeSessionId)
  }, [setSavedScreenShare, sendUIState, activeSessionId, consumeSuppressedUiSync, setShowScreenShare])

  const closeScreenSharePanel = useCallback(() => {
    setShowScreenShare(false)
    setSavedScreenShare(null)
    if (consumeSuppressedUiSync('screen-share.panel')) return
    sendUIState('screen-share.panel', null, activeSessionId)
  }, [setSavedScreenShare, sendUIState, activeSessionId, consumeSuppressedUiSync, setShowScreenShare])

  const openTerminalPanel = useCallback(() => {
    setShowTerminal(true)
    setSavedTerminal({ open: true }, { immediate: isMobile })
    if (consumeSuppressedUiSync('terminal.panel')) return
    sendUIState('terminal.panel', { open: true }, activeSessionId)
  }, [setSavedTerminal, sendUIState, activeSessionId, consumeSuppressedUiSync, isMobile, setShowTerminal])

  const closeTerminalPanel = useCallback(() => {
    setShowTerminal(false)
    setTerminalFullscreen(false)
    setSavedTerminal(null, { immediate: isMobile })
    if (consumeSuppressedUiSync('terminal.panel')) return
    sendUIState('terminal.panel', null, activeSessionId)
  }, [setSavedTerminal, sendUIState, activeSessionId, consumeSuppressedUiSync, isMobile, setShowTerminal, setTerminalFullscreen])

  const closeProjectPanel = useCallback(() => {
    showProjectRef.current = false
    setShowProject(false)
    const nextPanel = activeProject
      ? {
          open: false,
          remotePath: activeProject.projectRoot,
          surfaceId: activeProject.surfaceId,
          nodeId: activeProject.nodeId,
        }
      : null
    prevProjectPanelPayloadRef.current = JSON.stringify(nextPanel)
    if (isMobile) {
      const collapsedLayout = collapseMobileProject()
      applyProjectLayout(collapsedLayout, { immediateSync: true })
    }
    if (nextPanel) {
      setSavedProject(nextPanel, { immediate: true })
    }
  }, [activeProject, applyProjectLayout, isMobile, setSavedProject, setShowProject, showProjectRef, prevProjectPanelPayloadRef])
  closeProjectPanelRef.current = closeProjectPanel

  const toggleProjectTree = useCallback(() => {
    if (isMobile) {
      const nextLayout = toggleMobileProjectPane({ tree: showProjectTree, editor: showProjectEditor }, 'tree')
      applyProjectLayout(nextLayout, { immediateSync: true })
      return
    }
    const nextLayout = toggleDesktopProjectTreeVisibility({ tree: showProjectTree, editor: showProjectEditor })
    applyProjectLayout(nextLayout, { immediateSync: true })
  }, [applyProjectLayout, isMobile, showProjectTree, showProjectEditor])

  const toggleProjectEditor = useCallback(() => {
    if (isMobile) {
      const nextLayout = toggleMobileProjectPane({ tree: showProjectTree, editor: showProjectEditor }, 'editor')
      applyProjectLayout(nextLayout, { immediateSync: true })
      return
    }
    applyProjectLayout({ tree: showProjectTree, editor: !showProjectEditor }, { immediateSync: true })
  }, [applyProjectLayout, isMobile, showProjectTree, showProjectEditor])

  const showMobileProjectTreeTab = useCallback((tab: 'files' | 'git') => {
    setMobileTreeTab(tab)
    const nextLayout = showMobileProjectPane('tree')
    applyProjectLayout(nextLayout, { immediateSync: true })
  }, [applyProjectLayout, setMobileTreeTab])

  const showMobileProjectEditorTab = useCallback(() => {
    const nextLayout = showMobileProjectPane('editor')
    applyProjectLayout(nextLayout, { immediateSync: true })
  }, [applyProjectLayout])

  return {
    closeProjectPanel,
    closeScreenSharePanel,
    closeTerminalPanel,
    openScreenSharePanel,
    openTerminalPanel,
    showMobileProjectEditorTab,
    showMobileProjectTreeTab,
    toggleProjectEditor,
    toggleProjectTree,
  }
}
