import {
  getIconForFile,
  getIconForFolder,
  DEFAULT_FILE,
  DEFAULT_FOLDER,
  DEFAULT_FOLDER_OPENED,
} from 'vscode-icons-js'
import iconNames from './vscode-file-icon-names.json'

// The packaged app uses a relative Vite base and serves public assets from the app origin.
const appBase = import.meta.env.BASE_URL
const iconDirectory = `${appBase.startsWith('/') ? appBase : '/'}vscode-file-icons/`
const availableIcons = new Set(iconNames)

function bundledIconUrl(icon: string | undefined, fallback: string): string {
  return iconDirectory + (icon && availableIcons.has(icon) ? icon : fallback)
}

export function fileIconUrl(filename: string): string {
  return bundledIconUrl(getIconForFile(filename), DEFAULT_FILE)
}

export function folderIconUrl(name: string, open = false): string {
  const icon = getIconForFolder(name)
  if (!open) return bundledIconUrl(icon, DEFAULT_FOLDER)
  return bundledIconUrl(typeof icon === 'string' ? icon.replace(/\.svg$/, '_opened.svg') : undefined, DEFAULT_FOLDER_OPENED)
}

/**
 * Renders the appropriate vscode-icons file icon for a given filename.
 */
export function FileIcon({
  filename,
  className,
}: {
  filename: string
  className?: string
}) {
  return (
    <img
      src={fileIconUrl(filename)}
      alt=""
      className={className}
      loading="lazy"
      decoding="async"
      draggable={false}
    />
  )
}

/**
 * Renders a folder icon (closed or open) for a given folder name.
 */
export function FolderIcon({
  name,
  open = false,
  className,
}: {
  name: string
  open?: boolean
  className?: string
}) {
  return (
    <img
      src={folderIconUrl(name, open)}
      alt=""
      className={className}
      loading="lazy"
      decoding="async"
      draggable={false}
    />
  )
}
