import { lazy, Suspense, type ComponentType, type ReactNode } from 'react'
import { ErrorBoundary } from '@/components/error-boundary'
import { LoadingState } from '@/components/ui/loading-state'

class ContentLoadError extends Error {
  constructor(cause: unknown) {
    super('Could not load screen code', { cause })
  }
}

export function lazyContent<T extends ComponentType<any>>(load: () => Promise<{ default: T }>) {
  return lazy(async () => {
    try {
      return await load()
    } catch (cause) {
      throw new ContentLoadError(cause)
    }
  })
}

export function LazyContent({
  name,
  resetKeys,
  variant = 'page',
  className,
  children,
}: {
  name: string
  resetKeys?: readonly unknown[]
  variant?: 'section' | 'page'
  className?: string
  children: ReactNode
}) {
  const subject = name.toLowerCase()
  const label = `Loading ${subject}…`
  return (
    <ErrorBoundary
      name={name}
      variant="section"
      className={className}
      resetKeys={resetKeys}
      renderError={(error) => error instanceof ContentLoadError ? (
        <LoadingState
          label={label}
          variant={variant}
          className={className}
          error={`Couldn’t open ${subject}.`}
          retryLabel="Reload page"
          // React and the browser can both cache a failed dynamic import.
          onRetry={() => window.location.reload()}
        />
      ) : null}
    >
      <Suspense fallback={<LoadingState label={label} variant={variant} className={className} />}>
        {children}
      </Suspense>
    </ErrorBoundary>
  )
}
