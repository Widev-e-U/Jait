import { defineConfig } from 'vite'
import { resolve } from 'node:path'
import base from './vite.config'

// Component browser checks need React and their fixture, not App startup or a gateway.
export default defineConfig({
  ...base,
  cacheDir: base.cacheDir || resolve(__dirname, '../../.jait/artifacts/vite-ui-cache'),
  optimizeDeps: {
    ...base.optimizeDeps,
    entries: [
      // The guide exercises lazy pages in the full app. Discover dependencies up front
      // so later chunks never import a second copy of React during the first visit.
      'src/main.tsx',
      'src/e2e-fixtures/device-naming.tsx',
      'src/e2e-fixtures/chat-column-alignment.tsx',
      'src/e2e-fixtures/chat-loop.tsx',
      'src/e2e-fixtures/composer-approval.tsx',
      'src/e2e-fixtures/email-workspace.tsx',
      'src/e2e-fixtures/browser-controls.tsx',
      'src/e2e-fixtures/messenger-tools.tsx',
      'src/e2e-fixtures/agent-controls.tsx',
      'src/e2e-fixtures/agent-composer-lurk.tsx',
      'src/e2e-fixtures/team-chat.tsx',
      'src/e2e-fixtures/voice-controls.tsx',
      'src/e2e-fixtures/agent-github-connection.tsx',
      'src/e2e-fixtures/agents-graph-layout.tsx',
      'src/e2e-fixtures/sidebar-overflow.tsx',
      'src/e2e-fixtures/meeting-recording.tsx',
      'src/e2e-fixtures/session-selector-show-more.tsx',
      'src/e2e-fixtures/session-question-order.tsx',
      'src/e2e-fixtures/message-attachment-regressions.tsx',
      'src/e2e-fixtures/message-send-status.tsx',
      'src/e2e-fixtures/persona-message-bubble.tsx',
      'src/e2e-fixtures/queue-edit-workspace.tsx',
      'src/e2e-fixtures/queue-selection.tsx',
      'src/e2e-fixtures/queued-attachments.tsx',
      'src/e2e-fixtures/usage-prefetch.tsx',
    ],
    include: ['react', 'react-dom/client', 'react/jsx-runtime'],
  },
  server: { ...base.server, host: '127.0.0.1', port: Number(process.env.PORT ?? 3150), hmr: false },
})
