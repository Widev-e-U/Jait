/**
 * Numbered database migrations for Jait.
 *
 * Each migration has an `id` (monotonically increasing) and a `run` function
 * that receives the raw bun:sqlite Database handle.
 *
 * The migration runner (in connection.ts) tracks applied migrations in a
 * `_migrations` table and only runs new ones. This makes updates safe and
 * idempotent — deploy a new version and it picks up from where it left off.
 *
 * Rules for adding migrations:
 *   - Always append to the end of the array.
 *   - Never modify an existing migration's `run` function.
 *   - Use `CREATE TABLE IF NOT EXISTS` and try/catch `ALTER TABLE` for safety.
 *   - Give each migration a short human-readable `name`.
 */
import type { SqliteDatabase } from "./sqlite-shim.js";
import { uuidv7 } from "./uuidv7.js";

export interface Migration {
  id: number;
  name: string;
  run: (db: SqliteDatabase) => void;
}

export const migrations: Migration[] = [
  // ─── 001: Baseline schema ──────────────────────────────────────────
  {
    id: 1,
    name: "baseline_schema",
    run(db) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS sessions (
          id TEXT PRIMARY KEY,
          user_id TEXT,
          name TEXT,
          workspace_path TEXT,
          created_at TEXT NOT NULL,
          last_active_at TEXT NOT NULL,
          status TEXT DEFAULT 'active',
          metadata TEXT
        )
      `);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_sessions_user_status ON sessions(user_id, status, last_active_at DESC)`);

      db.exec(`
        CREATE TABLE IF NOT EXISTS users (
          id TEXT PRIMARY KEY,
          username TEXT NOT NULL UNIQUE,
          password_hash TEXT NOT NULL,
          created_at TEXT NOT NULL,
          updated_at TEXT NOT NULL
        )
      `);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_users_username ON users(username)`);

      db.exec(`
        CREATE TABLE IF NOT EXISTS user_settings (
          user_id TEXT PRIMARY KEY,
          theme TEXT NOT NULL DEFAULT 'system',
          api_keys TEXT,
          stt_provider TEXT NOT NULL DEFAULT 'simulated',
          updated_at TEXT NOT NULL
        )
      `);

      db.exec(`
        CREATE TABLE IF NOT EXISTS audit_log (
          id TEXT PRIMARY KEY,
          timestamp TEXT NOT NULL,
          session_id TEXT,
          surface_type TEXT,
          device_id TEXT,
          action_id TEXT UNIQUE,
          action_type TEXT,
          tool_name TEXT,
          inputs TEXT,
          outputs TEXT,
          side_effects TEXT,
          signature TEXT,
          parent_action_id TEXT,
          status TEXT,
          consent_method TEXT
        )
      `);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_audit_action_id ON audit_log(action_id)`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_audit_session ON audit_log(session_id, timestamp DESC)`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_audit_surface ON audit_log(surface_type, timestamp DESC)`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_audit_device ON audit_log(device_id, timestamp DESC)`);

      db.exec(`
        CREATE TABLE IF NOT EXISTS trust_levels (
          action_type TEXT PRIMARY KEY,
          approved_count INTEGER DEFAULT 0,
          reverted_count INTEGER DEFAULT 0,
          current_level INTEGER DEFAULT 0
        )
      `);

      db.exec(`
        CREATE TABLE IF NOT EXISTS consent_log (
          id TEXT PRIMARY KEY,
          action_id TEXT NOT NULL,
          tool_name TEXT NOT NULL,
          decision TEXT NOT NULL,
          decided_at TEXT NOT NULL,
          decided_via TEXT
        )
      `);

      db.exec(`
        CREATE TABLE IF NOT EXISTS consent_session_approvals (
          session_id TEXT PRIMARY KEY,
          approve_all INTEGER NOT NULL DEFAULT 1,
          updated_at TEXT NOT NULL
        )
      `);

      db.exec(`
        CREATE TABLE IF NOT EXISTS memories (
          id TEXT PRIMARY KEY,
          scope TEXT NOT NULL,
          content TEXT NOT NULL,
          source_type TEXT NOT NULL,
          source_id TEXT NOT NULL,
          source_surface TEXT NOT NULL,
          embedding TEXT NOT NULL,
          created_at TEXT NOT NULL,
          updated_at TEXT NOT NULL,
          expires_at TEXT
        )
      `);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_memories_scope ON memories(scope, created_at)`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_memories_expires ON memories(expires_at)`);

      db.exec(`
        CREATE TABLE IF NOT EXISTS messages (
          id TEXT PRIMARY KEY,
          session_id TEXT NOT NULL,
          role TEXT NOT NULL,
          content TEXT NOT NULL,
          tool_calls TEXT,
          created_at TEXT NOT NULL
        )
      `);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_messages_session ON messages(session_id, created_at)`);

      db.exec(`
        CREATE TABLE IF NOT EXISTS scheduled_jobs (
          id TEXT PRIMARY KEY,
          user_id TEXT,
          name TEXT NOT NULL,
          cron TEXT NOT NULL,
          tool_name TEXT NOT NULL,
          input TEXT,
          session_id TEXT,
          workspace_root TEXT,
          enabled INTEGER NOT NULL DEFAULT 1,
          last_run_at TEXT,
          created_at TEXT NOT NULL,
          updated_at TEXT NOT NULL
        )
      `);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_scheduled_jobs_enabled ON scheduled_jobs(enabled)`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_scheduled_jobs_updated ON scheduled_jobs(updated_at DESC)`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_scheduled_jobs_user_updated ON scheduled_jobs(user_id, updated_at DESC)`);
    },
  },

  // ─── 002: Legacy column migrations (safe re-runs) ─────────────────
  {
    id: 2,
    name: "legacy_column_additions",
    run(db) {
      // These were the old try/catch ALTER TABLEs — now tracked properly
      try { db.exec(`ALTER TABLE sessions ADD COLUMN user_id TEXT`); } catch { /* exists */ }
      try { db.exec(`ALTER TABLE scheduled_jobs ADD COLUMN user_id TEXT`); } catch { /* exists */ }
      try { db.exec(`ALTER TABLE messages ADD COLUMN tool_calls TEXT`); } catch { /* exists */ }
    },
  },

  // ─── 003: disabled_tools in user_settings ──────────────────────────
  {
    id: 3,
    name: "user_settings_disabled_tools",
    run(db) {
      try { db.exec(`ALTER TABLE user_settings ADD COLUMN disabled_tools TEXT`); } catch { /* exists */ }
    },
  },

  // ─── 004: Session state (per-session key-value store) ──────────────
  {
    id: 4,
    name: "session_state_table",
    run(db) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS session_state (
          session_id TEXT NOT NULL,
          key TEXT NOT NULL,
          value TEXT,
          updated_at TEXT NOT NULL,
          PRIMARY KEY (session_id, key)
        )
      `);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_session_state_session ON session_state(session_id)`);
    },
  },
  // ─── 005: stt_provider in user_settings ────────────────────────────
  {
    id: 5,
    name: "user_settings_stt_provider",
    run(db) {
      try { db.exec(`ALTER TABLE user_settings ADD COLUMN stt_provider TEXT NOT NULL DEFAULT 'simulated'`); } catch { /* exists */ }
    },
  },

  // ─── 006: segments column on messages ──────────────────────────────
  {
    id: 6,
    name: "messages_segments_column",
    run(db) {
      try { db.exec(`ALTER TABLE messages ADD COLUMN segments TEXT`); } catch { /* exists */ }
    },
  },

  // ─── 007: Agent threads & activities ───────────────────────────────
  {
    id: 7,
    name: "agent_threads_tables",
    run(db) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS agent_threads (
          id TEXT PRIMARY KEY,
          user_id TEXT,
          session_id TEXT,
          title TEXT NOT NULL,
          provider_id TEXT NOT NULL,
          model TEXT,
          runtime_mode TEXT NOT NULL DEFAULT 'supervised',
          kind TEXT NOT NULL DEFAULT 'delivery',
          working_directory TEXT,
          branch TEXT,
          status TEXT NOT NULL DEFAULT 'idle',
          provider_session_id TEXT,
          error TEXT,
          created_at TEXT NOT NULL,
          updated_at TEXT NOT NULL,
          completed_at TEXT
        )
      `);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_agent_threads_user ON agent_threads(user_id)`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_agent_threads_session ON agent_threads(session_id)`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_agent_threads_status ON agent_threads(status)`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_agent_threads_updated ON agent_threads(updated_at)`);

      db.exec(`
        CREATE TABLE IF NOT EXISTS agent_thread_activities (
          id TEXT PRIMARY KEY,
          thread_id TEXT NOT NULL,
          kind TEXT NOT NULL,
          summary TEXT NOT NULL,
          payload TEXT,
          created_at TEXT NOT NULL
        )
      `);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_agent_thread_activities_thread ON agent_thread_activities(thread_id, created_at)`);
    },
  },

  // ─── 008: Add chat_provider to user_settings ──────────────────────
  {
    id: 8,
    name: "user_settings_chat_provider",
    run(db) {
      try {
        db.exec(`ALTER TABLE user_settings ADD COLUMN chat_provider TEXT NOT NULL DEFAULT 'jait'`);
      } catch { /* column already exists */ }
    },
  },

  // ─── 009: Pull request metadata on agent_threads ──────────────────
  {
    id: 9,
    name: "agent_threads_pr_metadata",
    run(db) {
      try { db.exec(`ALTER TABLE agent_threads ADD COLUMN pr_url TEXT`); } catch { /* exists */ }
      try { db.exec(`ALTER TABLE agent_threads ADD COLUMN pr_number INTEGER`); } catch { /* exists */ }
      try { db.exec(`ALTER TABLE agent_threads ADD COLUMN pr_title TEXT`); } catch { /* exists */ }
      try { db.exec(`ALTER TABLE agent_threads ADD COLUMN pr_state TEXT`); } catch { /* exists */ }
    },
  },

  // ─── 010: Automation repositories table ────────────────────────────
  {
    id: 10,
    name: "automation_repositories_table",
    run(db) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS automation_repositories (
          id TEXT PRIMARY KEY,
          user_id TEXT,
          name TEXT NOT NULL,
          default_branch TEXT NOT NULL DEFAULT 'main',
          local_path TEXT NOT NULL,
          github_token TEXT,
          created_at TEXT NOT NULL,
          updated_at TEXT NOT NULL
        )
      `);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_automation_repos_user ON automation_repositories(user_id)`);
    },
  },

  // ─── 011: Add device_id to automation repositories ──────────────
  {
    id: 11,
    name: "automation_repositories_device_id",
    run(db) {
      try {
        db.exec(`ALTER TABLE automation_repositories ADD COLUMN device_id TEXT`);
      } catch { /* column already exists */ }
    },
  },

  // ─── 012: Add github_url to automation repositories ──────────────
  {
    id: 12,
    name: "automation_repositories_github_url",
    run(db) {
      try {
        db.exec(`ALTER TABLE automation_repositories ADD COLUMN github_url TEXT`);
      } catch { /* column already exists */ }
    },
  },
  {
    id: 13,
    name: "agent_threads_kind",
    run(db) {
      try {
        db.exec(`ALTER TABLE agent_threads ADD COLUMN kind TEXT NOT NULL DEFAULT 'delivery'`);
      } catch { /* exists */ }
      try {
        db.exec(`UPDATE agent_threads SET kind = 'delivery' WHERE kind IS NULL OR kind = ''`);
      } catch { /* best effort */ }
    },
  },

  // ─── 019: Add strategy to automation repositories ────────────────
  {
    id: 19,
    name: "automation_repositories_strategy",
    run(db) {
      try {
        db.exec(`ALTER TABLE automation_repositories ADD COLUMN strategy TEXT`);
      } catch { /* column already exists */ }
    },
  },

  // ─── 014: Automation plans table ─────────────────────────────────
  {
    id: 14,
    name: "automation_plans_table",
    run(db) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS automation_plans (
          id TEXT PRIMARY KEY,
          repo_id TEXT NOT NULL,
          user_id TEXT,
          title TEXT NOT NULL,
          status TEXT NOT NULL DEFAULT 'draft',
          tasks TEXT NOT NULL DEFAULT '[]',
          created_at TEXT NOT NULL,
          updated_at TEXT NOT NULL
        )
      `);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_automation_plans_repo ON automation_plans(repo_id)`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_automation_plans_user ON automation_plans(user_id)`);
    },
  },

  // ─── 016: Scheduled job runs (persistent execution history) ──────
  {
    id: 16,
    name: "scheduled_job_runs_table",
    run(db) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS scheduled_job_runs (
          id TEXT PRIMARY KEY,
          job_id TEXT NOT NULL,
          status TEXT NOT NULL DEFAULT 'running',
          triggered_by TEXT NOT NULL DEFAULT 'schedule',
          output TEXT,
          error TEXT,
          plan_id TEXT,
          started_at TEXT NOT NULL,
          completed_at TEXT
        )
      `);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_job_runs_job ON scheduled_job_runs(job_id)`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_job_runs_started ON scheduled_job_runs(started_at)`);
    },
  },

  // ─── 015: Network hosts table (persistent scan results) ──────────
  {
    id: 17,
    name: "agent_threads_execution_node",
    run(db) {
      try { db.exec(`ALTER TABLE agent_threads ADD COLUMN execution_node_id TEXT`); } catch { /* exists */ }
      try { db.exec(`ALTER TABLE agent_threads ADD COLUMN execution_node_name TEXT`); } catch { /* exists */ }
    },
  },

  {
    id: 15,
    name: "network_hosts_table",
    run(db) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS network_hosts (
          ip TEXT PRIMARY KEY,
          mac TEXT,
          hostname TEXT,
          os_version TEXT,
          open_ports TEXT NOT NULL DEFAULT '[]',
          ssh_reachable INTEGER NOT NULL DEFAULT 0,
          agent_status TEXT NOT NULL DEFAULT 'not-installed',
          providers TEXT,
          first_seen_at TEXT NOT NULL,
          last_seen_at TEXT NOT NULL,
          scanned_at TEXT NOT NULL
        )
      `);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_network_hosts_last_seen ON network_hosts(last_seen_at DESC)`);
    },
  },

  // ─── 018: Persist workspace picker location in user_settings ─────
  {
    id: 18,
    name: "user_settings_workspace_picker_location",
    run(db) {
      try { db.exec(`ALTER TABLE user_settings ADD COLUMN workspace_picker_path TEXT`); } catch { /* exists */ }
      try { db.exec(`ALTER TABLE user_settings ADD COLUMN workspace_picker_node_id TEXT`); } catch { /* exists */ }
    },
  },
  {
    id: 20,
    name: "architecture_diagrams_table",
    run(db) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS architecture_diagrams (
          id TEXT PRIMARY KEY,
          user_id TEXT,
          workspace_root TEXT NOT NULL,
          diagram TEXT NOT NULL,
          created_at TEXT NOT NULL,
          updated_at TEXT NOT NULL
        )
      `);
      db.exec(`CREATE UNIQUE INDEX IF NOT EXISTS idx_architecture_diagrams_user_workspace ON architecture_diagrams(user_id, workspace_root)`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_architecture_diagrams_updated ON architecture_diagrams(updated_at DESC)`);
    },
  },
  {
    id: 21,
    name: "workspaces_and_workspace_state",
    run(db) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS workspaces (
          id TEXT PRIMARY KEY,
          user_id TEXT,
          title TEXT,
          root_path TEXT,
          node_id TEXT,
          created_at TEXT NOT NULL,
          last_active_at TEXT NOT NULL,
          status TEXT DEFAULT 'active',
          metadata TEXT
        )
      `);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_workspaces_user_status ON workspaces(user_id, status, last_active_at DESC)`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_workspaces_user_root ON workspaces(user_id, root_path, node_id)`);

      db.exec(`
        CREATE TABLE IF NOT EXISTS workspace_state (
          workspace_id TEXT NOT NULL,
          key TEXT NOT NULL,
          value TEXT,
          updated_at TEXT NOT NULL,
          PRIMARY KEY (workspace_id, key)
        )
      `);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_workspace_state_workspace ON workspace_state(workspace_id)`);

      try { db.exec(`ALTER TABLE sessions ADD COLUMN workspace_id TEXT`); } catch { /* exists */ }

      type SessionRow = {
        id: string;
        user_id: string | null;
        name: string | null;
        workspace_path: string | null;
        created_at: string;
        last_active_at: string;
        workspace_id: string | null;
      };
      const sessions = db.prepare(`
        SELECT id, user_id, name, workspace_path, created_at, last_active_at, workspace_id
        FROM sessions
        ORDER BY created_at ASC
      `).all() as SessionRow[];

      const existingWorkspaceRows = db.prepare(`
        SELECT id, user_id, root_path, node_id
        FROM workspaces
      `).all() as Array<{ id: string; user_id: string | null; root_path: string | null; node_id: string | null }>;

      const workspaceByRootKey = new Map<string, string>();
      for (const row of existingWorkspaceRows) {
        if (!row.root_path) continue;
        workspaceByRootKey.set(`${row.user_id ?? ""}::${row.node_id ?? "gateway"}::${row.root_path}`, row.id);
      }

      const titleFromPath = (value: string | null, fallback: string) => {
        const normalized = value?.trim();
        if (!normalized) return fallback;
        const parts = normalized.replace(/[\\/]+$/, "").split(/[\\/]/).filter(Boolean);
        return parts[parts.length - 1] || fallback;
      };

      for (const session of sessions) {
        if (session.workspace_id) continue;

        let workspaceId: string | null = null;
        if (session.workspace_path) {
          const key = `${session.user_id ?? ""}::gateway::${session.workspace_path}`;
          workspaceId = workspaceByRootKey.get(key) ?? null;
          if (!workspaceId) {
            workspaceId = uuidv7();
            db.prepare(`
              INSERT INTO workspaces (id, user_id, title, root_path, node_id, created_at, last_active_at, status, metadata)
              VALUES (?, ?, ?, ?, ?, ?, ?, 'active', NULL)
            `).run(
              workspaceId,
              session.user_id,
              titleFromPath(session.workspace_path, session.name?.trim() || "Workspace"),
              session.workspace_path,
              "gateway",
              session.created_at,
              session.last_active_at,
            );
            workspaceByRootKey.set(key, workspaceId);
          }
        } else {
          workspaceId = uuidv7();
          db.prepare(`
            INSERT INTO workspaces (id, user_id, title, root_path, node_id, created_at, last_active_at, status, metadata)
            VALUES (?, ?, ?, NULL, 'gateway', ?, ?, 'active', NULL)
          `).run(
            workspaceId,
            session.user_id,
            session.name?.trim() || "Untitled Workspace",
            session.created_at,
            session.last_active_at,
          );
        }

        db.prepare(`UPDATE sessions SET workspace_id = ? WHERE id = ?`).run(workspaceId, session.id);
      }
    },
  },

  // ─── 022: Jait backend preference & recent models ────────────────
  {
    id: 22,
    name: "user_settings_jait_backend",
    run(db) {
      try { db.exec(`ALTER TABLE user_settings ADD COLUMN jait_backend TEXT NOT NULL DEFAULT 'openai'`); } catch { /* exists */ }
      try { db.exec(`ALTER TABLE user_settings ADD COLUMN recent_models TEXT`); } catch { /* exists */ }
    },
  },

  {
    id: 23,
    name: "assistant_profiles_table",
    run(db) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS assistant_profiles (
          id TEXT PRIMARY KEY,
          user_id TEXT,
          name TEXT NOT NULL,
          description TEXT,
          system_prompt TEXT,
          runtime_mode TEXT,
          tool_profile TEXT,
          enabled_skills TEXT,
          enabled_plugins TEXT,
          is_default INTEGER NOT NULL DEFAULT 0,
          created_at TEXT NOT NULL,
          updated_at TEXT NOT NULL
        )
      `);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_assistant_profiles_user ON assistant_profiles(user_id, updated_at DESC)`);
    },
  },

  // ─── 024: Browser collaboration tables ───────────────────────────
  {
    id: 24,
    name: "browser_collaboration_tables",
    run(db) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS browser_sessions (
          id TEXT PRIMARY KEY,
          name TEXT NOT NULL,
          workspace_root TEXT,
          target_url TEXT,
          preview_url TEXT,
          preview_session_id TEXT,
          browser_id TEXT,
          mode TEXT NOT NULL DEFAULT 'shared',
          origin TEXT NOT NULL DEFAULT 'direct',
          controller TEXT NOT NULL DEFAULT 'agent',
          status TEXT NOT NULL DEFAULT 'ready',
          secret_safe INTEGER NOT NULL DEFAULT 0,
          storage_profile TEXT,
          created_by TEXT,
          created_at TEXT NOT NULL,
          updated_at TEXT NOT NULL
        )
      `);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_browser_sessions_browser ON browser_sessions(browser_id)`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_browser_sessions_preview ON browser_sessions(preview_session_id)`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_browser_sessions_user_updated ON browser_sessions(created_by, updated_at DESC)`);

      db.exec(`
        CREATE TABLE IF NOT EXISTS browser_interventions (
          id TEXT PRIMARY KEY,
          browser_session_id TEXT NOT NULL,
          thread_id TEXT,
          chat_session_id TEXT,
          kind TEXT NOT NULL DEFAULT 'custom',
          reason TEXT NOT NULL,
          instructions TEXT NOT NULL,
          status TEXT NOT NULL DEFAULT 'open',
          secret_safe INTEGER NOT NULL DEFAULT 0,
          allow_user_note INTEGER NOT NULL DEFAULT 1,
          requested_by TEXT,
          resolved_by TEXT,
          user_note TEXT,
          requested_at TEXT NOT NULL,
          resolved_at TEXT
        )
      `);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_browser_interventions_session ON browser_interventions(browser_session_id, requested_at DESC)`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_browser_interventions_status ON browser_interventions(status, requested_at DESC)`);
    },
  },

  // ─── 025: Plugins table ──────────────────────────────────────────
  {
    id: 25,
    name: "plugins_table",
    run(db) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS plugins (
          id TEXT PRIMARY KEY,
          display_name TEXT NOT NULL,
          version TEXT NOT NULL,
          description TEXT,
          author TEXT,
          path TEXT NOT NULL,
          status TEXT NOT NULL DEFAULT 'installed',
          config TEXT NOT NULL DEFAULT '{}',
          error TEXT,
          installed_at TEXT NOT NULL,
          updated_at TEXT NOT NULL
        )
      `);
    },
  },

  // ─── 026: Persist outbound LLM context snapshots ─────────────────
  {
    id: 26,
    name: "messages_context_flow_column",
    run(db) {
      try { db.exec(`ALTER TABLE messages ADD COLUMN context_flow TEXT`); } catch { /* exists */ }
    },
  },
  {
    id: 27,
    name: "agent_threads_pr_base_branch",
    run(db) {
      try { db.exec(`ALTER TABLE agent_threads ADD COLUMN pr_base_branch TEXT`); } catch { /* exists */ }
    },
  },
  {
    id: 28,
    name: "agent_threads_skill_ids",
    run(db) {
      try { db.exec(`ALTER TABLE agent_threads ADD COLUMN skill_ids TEXT`); } catch { /* exists */ }
    },
  },

  // ─── 029: Persist chain-of-thought / reasoning content ────────────
  {
    id: 29,
    name: "messages_thinking_column",
    run(db) {
      try { db.exec(`ALTER TABLE messages ADD COLUMN thinking TEXT`); } catch { /* exists */ }
    },
  },

  // ─── 030: Thread routing plan (auto-orchestration) ────────────────
  {
    id: 30,
    name: "agent_threads_routing_plan",
    run(db) {
      try { db.exec(`ALTER TABLE agent_threads ADD COLUMN routing_plan TEXT`); } catch { /* exists */ }
    },
  },

  // ─── 031: Thread diff stats (persisted changes) ────────────────────
  {
    id: 31,
    name: "agent_threads_diff_stats",
    run(db) {
      try { db.exec(`ALTER TABLE agent_threads ADD COLUMN change_files INTEGER`); } catch { /* exists */ }
      try { db.exec(`ALTER TABLE agent_threads ADD COLUMN change_insertions INTEGER`); } catch { /* exists */ }
      try { db.exec(`ALTER TABLE agent_threads ADD COLUMN change_deletions INTEGER`); } catch { /* exists */ }
    },
  },

  // ─── 032: Repo-scoped thread proposal list ─────────────────────────
  {
    id: 32,
    name: "automation_repo_proposals_table",
    run(db) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS automation_repo_proposals (
          id TEXT PRIMARY KEY,
          repo_id TEXT NOT NULL,
          user_id TEXT,
          message TEXT NOT NULL,
          status TEXT NOT NULL DEFAULT 'open',
          priority TEXT NOT NULL DEFAULT 'normal',
          due_date TEXT,
          tags TEXT NOT NULL DEFAULT '[]',
          source_thread_id TEXT,
          source_thread_title TEXT,
          created_at TEXT NOT NULL,
          updated_at TEXT NOT NULL
        )
      `);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_automation_repo_proposals_repo ON automation_repo_proposals(repo_id, updated_at DESC)`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_automation_repo_proposals_user ON automation_repo_proposals(user_id, updated_at DESC)`);
    },
  },

  // ─── 033: Repo todo metadata ───────────────────────────────────────
  {
    id: 33,
    name: "automation_repo_proposals_todo_metadata",
    run(db) {
      try { db.exec(`ALTER TABLE automation_repo_proposals ADD COLUMN status TEXT NOT NULL DEFAULT 'open'`); } catch { /* exists */ }
      try { db.exec(`ALTER TABLE automation_repo_proposals ADD COLUMN priority TEXT NOT NULL DEFAULT 'normal'`); } catch { /* exists */ }
      try { db.exec(`ALTER TABLE automation_repo_proposals ADD COLUMN due_date TEXT`); } catch { /* exists */ }
      try { db.exec(`ALTER TABLE automation_repo_proposals ADD COLUMN tags TEXT NOT NULL DEFAULT '[]'`); } catch { /* exists */ }
    },
  },

  // ─── 034: Agent reminders table ──────────────────────────────────
  {
    id: 34,
    name: "reminders_table",
    run(db) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS reminders (
          id TEXT PRIMARY KEY,
          user_id TEXT,
          workspace_id TEXT,
          session_id TEXT,
          content TEXT NOT NULL,
          source_type TEXT NOT NULL DEFAULT 'agent',
          source_id TEXT,
          source_surface TEXT NOT NULL DEFAULT 'chat',
          status TEXT NOT NULL DEFAULT 'active',
          tags TEXT NOT NULL DEFAULT '[]',
          created_at TEXT NOT NULL,
          updated_at TEXT NOT NULL
        )
      `);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_reminders_user_status ON reminders(user_id, status, updated_at DESC)`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_reminders_workspace ON reminders(workspace_id, updated_at DESC)`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_reminders_session ON reminders(session_id, updated_at DESC)`);
    },
  },

  // ─── 035: Repo todo completion history ────────────────────────────
  {
    id: 35,
    name: "automation_repo_proposals_completion_history",
    run(db) {
      try { db.exec(`ALTER TABLE automation_repo_proposals ADD COLUMN completed_at TEXT`); } catch { /* exists */ }
      try { db.exec(`ALTER TABLE automation_repo_proposals ADD COLUMN completion_history TEXT NOT NULL DEFAULT '[]'`); } catch { /* exists */ }
      db.exec(`CREATE INDEX IF NOT EXISTS idx_automation_repo_proposals_completed ON automation_repo_proposals(repo_id, completed_at DESC)`);
    },
  },

  // ─── 036: User secret store ───────────────────────────────────────
  {
    id: 36,
    name: "user_secrets_table",
    run(db) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS user_secrets (
          id TEXT PRIMARY KEY,
          user_id TEXT,
          type TEXT NOT NULL,
          key TEXT NOT NULL,
          label TEXT NOT NULL,
          encrypted_value TEXT NOT NULL,
          iv TEXT NOT NULL,
          auth_tag TEXT NOT NULL,
          created_at TEXT NOT NULL,
          updated_at TEXT NOT NULL,
          last_used_at TEXT
        )
      `);
      db.exec(`CREATE UNIQUE INDEX IF NOT EXISTS idx_user_secrets_unique ON user_secrets(user_id, type, key)`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_user_secrets_user_type ON user_secrets(user_id, type, updated_at DESC)`);
    },
  },

  // ─── 037: Rename workspace concept → project ──────────────────────
  // Pure terminology rename: tables, columns, and indexes go from
  // `workspace*` to `project*`. Preserves all existing data.
  {
    id: 37,
    name: "rename_workspace_to_project",
    run(db) {
      function renameTable(from: string, to: string): void {
        const exists = db.prepare("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?").get(from);
        const newExists = db.prepare("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?").get(to);
        if (exists && !newExists) {
          db.exec(`ALTER TABLE "${from}" RENAME TO "${to}"`);
        }
      }
      function renameColumn(table: string, from: string, to: string): void {
        const tableExists = db.prepare("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?").get(table);
        if (!tableExists) return;
        const cols = db.prepare(`PRAGMA table_info(${table})`).all() as { name: string }[];
        const names = new Set(cols.map((c) => c.name));
        if (names.has(from) && !names.has(to)) {
          db.exec(`ALTER TABLE "${table}" RENAME COLUMN "${from}" TO "${to}"`);
        }
      }
      function dropIndex(name: string): void {
        db.exec(`DROP INDEX IF EXISTS "${name}"`);
      }

      // Tables
      renameTable("workspaces", "projects");
      renameTable("workspace_state", "project_state");

      // Columns
      renameColumn("project_state", "workspace_id", "project_id");
      renameColumn("sessions", "workspace_id", "project_id");
      renameColumn("sessions", "workspace_path", "project_path");
      renameColumn("user_settings", "workspace_picker_path", "project_picker_path");
      renameColumn("user_settings", "workspace_picker_node_id", "project_picker_node_id");
      renameColumn("reminders", "workspace_id", "project_id");
      renameColumn("architecture_diagrams", "workspace_root", "project_root");
      renameColumn("scheduled_jobs", "workspace_root", "project_root");
      renameColumn("browser_sessions", "workspace_root", "project_root");

      // Old indexes (drop; recreate under new names below).
      dropIndex("idx_workspaces_user_status");
      dropIndex("idx_workspaces_user_root");
      dropIndex("idx_workspace_state_workspace");
      dropIndex("idx_reminders_workspace");
      dropIndex("idx_architecture_diagrams_user_workspace");

      // New indexes (guarded — tables may not exist on fresh/partial DBs)
      function tableExists(name: string): boolean {
        return !!db.prepare("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?").get(name);
      }
      if (tableExists("projects")) {
        db.exec(`CREATE INDEX IF NOT EXISTS idx_projects_user_status ON projects(user_id, status, last_active_at)`);
        db.exec(`CREATE INDEX IF NOT EXISTS idx_projects_user_root ON projects(user_id, root_path, node_id)`);
      }
      if (tableExists("project_state")) {
        db.exec(`CREATE INDEX IF NOT EXISTS idx_project_state_project ON project_state(project_id)`);
      }
      if (tableExists("reminders")) {
        db.exec(`CREATE INDEX IF NOT EXISTS idx_reminders_project ON reminders(project_id, updated_at DESC)`);
      }
      if (tableExists("architecture_diagrams")) {
        db.exec(`CREATE INDEX IF NOT EXISTS idx_architecture_diagrams_user_project ON architecture_diagrams(user_id, project_root)`);
      }
      if (tableExists("memories")) {
        db.exec(`UPDATE memories SET scope = 'project' WHERE scope = 'workspace'`);
      }
      if (tableExists("project_state")) {
        db.exec(`UPDATE project_state SET key = 'project.ui' WHERE key = 'workspace.ui'`);
        db.exec(`UPDATE project_state SET key = 'project.panel' WHERE key = 'workspace.panel'`);
        db.exec(`UPDATE project_state SET key = 'project.tabs' WHERE key = 'workspace.tabs'`);
        db.exec(`UPDATE project_state SET key = 'project.layout' WHERE key = 'workspace.layout'`);
        db.exec(`UPDATE project_state SET key = 'project.layout.mobile' WHERE key = 'workspace.layout.mobile'`);
      }
      if (tableExists("session_state")) {
        db.exec(`UPDATE session_state SET key = 'project.panel' WHERE key = 'workspace.panel'`);
        db.exec(`UPDATE session_state SET key = 'project.tabs' WHERE key = 'workspace.tabs'`);
        db.exec(`UPDATE session_state SET key = 'project.layout' WHERE key = 'workspace.layout'`);
        db.exec(`UPDATE session_state SET key = 'project.layout.mobile' WHERE key = 'workspace.layout.mobile'`);
      }
    },
  },

  // ─── 038: Memory usage metadata ───────────────────────────────────
  {
    id: 38,
    name: "reminders_usage_metadata",
    run(db) {
      try { db.exec(`ALTER TABLE reminders ADD COLUMN usage_count INTEGER NOT NULL DEFAULT 0`); } catch { /* exists */ }
      try { db.exec(`ALTER TABLE reminders ADD COLUMN last_retrieved_at TEXT`); } catch { /* exists */ }
      db.exec(`CREATE INDEX IF NOT EXISTS idx_reminders_retrieved ON reminders(user_id, last_retrieved_at)`);
    },
  },

  // ─── 039: FTS search over sessions and thread activities ───────────
  {
    id: 39,
    name: "session_search_fts",
    run(db) {
      db.exec(`
        CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
          body,
          role UNINDEXED,
          session_id UNINDEXED,
          message_id UNINDEXED,
          created_at UNINDEXED
        )
      `);

      db.exec(`
        CREATE VIRTUAL TABLE IF NOT EXISTS agent_thread_activities_fts USING fts5(
          body,
          kind UNINDEXED,
          thread_id UNINDEXED,
          activity_id UNINDEXED,
          created_at UNINDEXED
        )
      `);

      db.exec(`DELETE FROM messages_fts`);
      db.exec(`
        INSERT INTO messages_fts(rowid, body, role, session_id, message_id, created_at)
        SELECT rowid, content, role, session_id, id, created_at
        FROM messages
      `);

      db.exec(`DELETE FROM agent_thread_activities_fts`);
      db.exec(`
        INSERT INTO agent_thread_activities_fts(rowid, body, kind, thread_id, activity_id, created_at)
        SELECT
          rowid,
          summary || CASE WHEN payload IS NOT NULL AND payload != '' THEN ' ' || payload ELSE '' END,
          kind,
          thread_id,
          id,
          created_at
        FROM agent_thread_activities
      `);

      db.exec(`
        CREATE TRIGGER IF NOT EXISTS messages_fts_ai
        AFTER INSERT ON messages
        BEGIN
          INSERT INTO messages_fts(rowid, body, role, session_id, message_id, created_at)
          VALUES (new.rowid, new.content, new.role, new.session_id, new.id, new.created_at);
        END
      `);
      db.exec(`
        CREATE TRIGGER IF NOT EXISTS messages_fts_ad
        AFTER DELETE ON messages
        BEGIN
          DELETE FROM messages_fts WHERE rowid = old.rowid;
        END
      `);
      db.exec(`
        CREATE TRIGGER IF NOT EXISTS messages_fts_au
        AFTER UPDATE ON messages
        BEGIN
          DELETE FROM messages_fts WHERE rowid = old.rowid;
          INSERT INTO messages_fts(rowid, body, role, session_id, message_id, created_at)
          VALUES (new.rowid, new.content, new.role, new.session_id, new.id, new.created_at);
        END
      `);

      db.exec(`
        CREATE TRIGGER IF NOT EXISTS agent_thread_activities_fts_ai
        AFTER INSERT ON agent_thread_activities
        BEGIN
          INSERT INTO agent_thread_activities_fts(rowid, body, kind, thread_id, activity_id, created_at)
          VALUES (
            new.rowid,
            new.summary || CASE WHEN new.payload IS NOT NULL AND new.payload != '' THEN ' ' || new.payload ELSE '' END,
            new.kind,
            new.thread_id,
            new.id,
            new.created_at
          );
        END
      `);
      db.exec(`
        CREATE TRIGGER IF NOT EXISTS agent_thread_activities_fts_ad
        AFTER DELETE ON agent_thread_activities
        BEGIN
          DELETE FROM agent_thread_activities_fts WHERE rowid = old.rowid;
        END
      `);
      db.exec(`
        CREATE TRIGGER IF NOT EXISTS agent_thread_activities_fts_au
        AFTER UPDATE ON agent_thread_activities
        BEGIN
          DELETE FROM agent_thread_activities_fts WHERE rowid = old.rowid;
          INSERT INTO agent_thread_activities_fts(rowid, body, kind, thread_id, activity_id, created_at)
          VALUES (
            new.rowid,
            new.summary || CASE WHEN new.payload IS NOT NULL AND new.payload != '' THEN ' ' || new.payload ELSE '' END,
            new.kind,
            new.thread_id,
            new.id,
            new.created_at
          );
        END
      `);
    },
  },

  // ─── 040: External messaging channels (WhatsApp, etc.) ─────────────
  {
    id: 40,
    name: "channels_table",
    run(db) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS channels (
          id TEXT PRIMARY KEY,
          enabled INTEGER NOT NULL DEFAULT 0,
          config TEXT NOT NULL DEFAULT '{}',
          updated_at TEXT NOT NULL
        )
      `);
    },
  },

  // ─── 041: Connected email accounts (Gmail / Outlook) ───────────────
  {
    id: 41,
    name: "email_accounts_table",
    run(db) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS email_accounts (
          id TEXT PRIMARY KEY,
          user_id TEXT,
          provider TEXT NOT NULL,
          email TEXT NOT NULL,
          display_name TEXT NOT NULL DEFAULT '',
          status TEXT NOT NULL DEFAULT 'connected',
          error TEXT,
          created_at TEXT NOT NULL,
          updated_at TEXT NOT NULL
        )
      `);
      db.exec(`CREATE UNIQUE INDEX IF NOT EXISTS idx_email_accounts_unique ON email_accounts(user_id, provider, email)`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_email_accounts_user ON email_accounts(user_id, updated_at DESC)`);
    },
  },

  // ─── 042: Reasoning effort preference ─────────────────────────────
  {
    id: 42,
    name: "user_settings_reasoning_effort",
    run(db) {
      try { db.exec(`ALTER TABLE user_settings ADD COLUMN reasoning_effort TEXT`); } catch { /* exists */ }
    },
  },

  {
    id: 43,
    name: "provider_accounts",
    run(db) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS provider_accounts (
          id TEXT PRIMARY KEY,
          user_id TEXT NOT NULL,
          provider_type TEXT NOT NULL,
          label TEXT NOT NULL,
          created_at TEXT NOT NULL,
          updated_at TEXT NOT NULL
        )
      `);
      db.exec(`CREATE UNIQUE INDEX IF NOT EXISTS idx_provider_accounts_user_type_label ON provider_accounts(user_id, provider_type, label)`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_provider_accounts_user ON provider_accounts(user_id, updated_at DESC)`);
      db.exec(`UPDATE user_settings SET chat_provider = 'jait' WHERE chat_provider = 'codex'`);
      db.exec(`UPDATE session_state SET value = '"jait"' WHERE key = 'chat.provider' AND value = '"codex"'`);
    },
  },

  {
    id: 44,
    name: "provider_accounts_node_scope",
    run(db) {
      try { db.exec(`ALTER TABLE provider_accounts ADD COLUMN node_id TEXT NOT NULL DEFAULT 'gateway'`); } catch { /* exists */ }
      db.exec(`DROP INDEX IF EXISTS idx_provider_accounts_user_type_label`);
      db.exec(`CREATE UNIQUE INDEX IF NOT EXISTS idx_provider_accounts_user_node_type_label ON provider_accounts(user_id, node_id, provider_type, label)`);
    },
  },

  {
    id: 45,
    name: "provider_usage",
    run(db) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS provider_usage (
          account_id TEXT NOT NULL,
          rate_limit_type TEXT NOT NULL,
          provider_type TEXT NOT NULL,
          status TEXT,
          utilization REAL,
          resets_at TEXT,
          is_using_overage INTEGER NOT NULL DEFAULT 0,
          raw_json TEXT NOT NULL,
          updated_at TEXT NOT NULL
        )
      `);
      db.exec(`CREATE UNIQUE INDEX IF NOT EXISTS idx_provider_usage_account_type ON provider_usage(account_id, rate_limit_type)`);
    },
  },

  // ─── 46: Explicit last-selected project/session ────────────────────
  // `/api/projects/last-active` used to derive "what to reopen on reload"
  // from sessions.lastActiveAt, which any activity (including background
  // automation) bumps. That let unrelated activity silently steal the
  // reopened project away from what the user actually last picked. These
  // columns record the explicit pick instead.
  {
    id: 46,
    name: "user_settings_last_selected",
    run(db) {
      try { db.exec(`ALTER TABLE user_settings ADD COLUMN last_selected_project_id TEXT`); } catch { /* exists */ }
      try { db.exec(`ALTER TABLE user_settings ADD COLUMN last_selected_session_id TEXT`); } catch { /* exists */ }
      try { db.exec(`ALTER TABLE user_settings ADD COLUMN last_selected_at TEXT`); } catch { /* exists */ }
    },
  },

  // ─── 47: Repository code graph indexes ────────────────────────────
  {
    id: 47,
    name: "code_graph_indexes",
    run(db) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS code_graph_indexes (
          id TEXT PRIMARY KEY,
          user_id TEXT,
          repository_id TEXT,
          project_root TEXT NOT NULL,
          provider TEXT NOT NULL DEFAULT 'graphify',
          status TEXT NOT NULL DEFAULT 'missing',
          graph_path TEXT,
          graph_version TEXT,
          source_revision TEXT,
          graphify_version TEXT,
          stats TEXT,
          graphrag_status TEXT NOT NULL DEFAULT 'not-prepared',
          graphrag_path TEXT,
          error TEXT,
          created_at TEXT NOT NULL,
          updated_at TEXT NOT NULL
        )
      `);
      db.exec(`CREATE UNIQUE INDEX IF NOT EXISTS idx_code_graph_indexes_user_project ON code_graph_indexes(user_id, project_root)`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_code_graph_indexes_repository ON code_graph_indexes(repository_id, updated_at DESC)`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_code_graph_indexes_status ON code_graph_indexes(status, updated_at DESC)`);
    },
  },

  // ─── 48: Connected Google Calendar accounts ───────────────────────
  {
    id: 48,
    name: "calendar_accounts_table",
    run(db) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS calendar_accounts (
          id TEXT PRIMARY KEY,
          user_id TEXT,
          provider TEXT NOT NULL,
          email TEXT NOT NULL,
          display_name TEXT NOT NULL DEFAULT '',
          status TEXT NOT NULL DEFAULT 'connected',
          error TEXT,
          created_at TEXT NOT NULL,
          updated_at TEXT NOT NULL
        )
      `);
      db.exec(`CREATE UNIQUE INDEX IF NOT EXISTS idx_calendar_accounts_unique ON calendar_accounts(user_id, provider, email)`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_calendar_accounts_user ON calendar_accounts(user_id, updated_at DESC)`);
    },
  },

  {
    id: 49,
    name: "device_calendar_snapshots",
    run(db) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS device_calendar_snapshots (
          account_id TEXT PRIMARY KEY,
          user_id TEXT,
          calendars TEXT NOT NULL DEFAULT '[]',
          events TEXT NOT NULL DEFAULT '[]',
          synced_at TEXT NOT NULL,
          FOREIGN KEY (account_id) REFERENCES calendar_accounts(id) ON DELETE CASCADE
        )
      `);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_device_calendar_snapshots_user ON device_calendar_snapshots(user_id, synced_at DESC)`);
    },
  },

  {
    id: 50,
    name: "mobile_push_registrations",
    run(db) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS mobile_push_registrations (
          device_id TEXT PRIMARY KEY,
          user_id TEXT NOT NULL,
          token TEXT NOT NULL,
          platform TEXT NOT NULL DEFAULT 'android',
          enabled INTEGER NOT NULL DEFAULT 1,
          created_at TEXT NOT NULL,
          updated_at TEXT NOT NULL,
          last_seen_at TEXT NOT NULL
        )
      `);
      db.exec(`CREATE UNIQUE INDEX IF NOT EXISTS idx_mobile_push_token ON mobile_push_registrations(token)`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_mobile_push_user_enabled ON mobile_push_registrations(user_id, enabled, last_seen_at DESC)`);
    },
  },

  // ─── 51: Session read tracking (unread indicator) ────────────────
  {
    id: 51,
    name: "sessions_viewed_at",
    run(db) {
      try { db.exec(`ALTER TABLE sessions ADD COLUMN viewed_at TEXT`); } catch { /* exists */ }
    },
  },

  // ─── 52: Lightweight context-flow metadata ───────────────────────
  {
    id: 52,
    name: "message_context_metadata",
    run(db) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS message_context_metadata (
          message_id TEXT PRIMARY KEY,
          has_memory_provenance INTEGER NOT NULL DEFAULT 0,
          FOREIGN KEY (message_id) REFERENCES messages(id) ON DELETE CASCADE
        )
      `);
      db.exec(`
        INSERT OR IGNORE INTO message_context_metadata (message_id, has_memory_provenance)
        SELECT
          id,
          CASE
            WHEN instr(context_flow, '"injectedIds":[') > 0
              AND instr(context_flow, '"injectedIds":[]') = 0
            THEN 1
            ELSE 0
          END
        FROM messages
        WHERE context_flow IS NOT NULL
      `);
    },
  },

  // ─── 53: Project folders — nesting, context, colour, description ──
  //
  // `kind` names the two things a project row can be, and follows the directory
  // rather than being chosen:
  //   'workspace' — has a root_path: editor, preview, repository
  //   'folder'    — has none: a pure chat category
  //
  // Purely additive. Every column is nullable or defaulted, so existing
  // projects keep their id, title, path, node, sessions and metadata, and come
  // back as top-level rows because parent_id defaults to NULL.
  {
    id: 53,
    name: "project_folders",
    run(db) {
      try { db.exec(`ALTER TABLE projects ADD COLUMN parent_id TEXT`); } catch { /* exists */ }
      try { db.exec(`ALTER TABLE projects ADD COLUMN instructions TEXT`); } catch { /* exists */ }
      try { db.exec(`ALTER TABLE projects ADD COLUMN description TEXT`); } catch { /* exists */ }
      try { db.exec(`ALTER TABLE projects ADD COLUMN color TEXT`); } catch { /* exists */ }
      try { db.exec(`ALTER TABLE projects ADD COLUMN kind TEXT NOT NULL DEFAULT 'workspace'`); } catch { /* exists */ }
      // The DEFAULT above brands every existing row a workspace, but a project
      // could always be created without a path — getOrCreateForRoot allows it.
      // Those rows are folders by definition, and leaving them mislabelled
      // would offer "Project settings" for something that owns no directory.
      db.exec(
        `UPDATE projects SET kind = 'folder'
           WHERE (root_path IS NULL OR TRIM(root_path) = '') AND kind <> 'folder'`,
      );
      db.exec(
        `CREATE INDEX IF NOT EXISTS idx_projects_parent
           ON projects(user_id, parent_id, status, last_active_at)`,
      );
    },
  },

  // Migration IDs 53 and 54 have already been used by released/development
  // databases (53 was project_folders and 54 removed memories.embedding).
  // Never reuse them: the runner keys applied migrations by ID.
  // ─── 054: Drop unused memory embedding column ─────────────────────
  {
    id: 54,
    name: "memories_drop_embedding",
    run(db) {
      // Held a JSON token-count map that memory search no longer reads: ranking is
      // BM25 over `content`, which derives the same statistics at query time and with
      // corpus-wide IDF the column never had. Dropping loses nothing recomputable.
      try { db.exec(`ALTER TABLE memories DROP COLUMN embedding`); } catch { /* already dropped */ }
    },
  },

  // ─── 55: Per-thread reasoning effort ─────────────────────────────
  {
    id: 55,
    name: "agent_threads_reasoning_effort",
    run(db) {
      try { db.exec(`ALTER TABLE agent_threads ADD COLUMN reasoning_effort TEXT`); } catch { /* exists */ }
    },
  },

  // ─── 56: Restore legacy memory-column compatibility ─────────────
  {
    id: 56,
    name: "memories_restore_legacy_embedding",
    run(db) {
      // v0.1.703 selects every column from memories, including embedding. A
      // database may be opened by that installed gateway after a development
      // build has applied migration 54, so retain a harmless compatibility
      // column during rolling/local upgrades. BM25 code does not read it.
      try { db.exec(`ALTER TABLE memories ADD COLUMN embedding TEXT NOT NULL DEFAULT '{}'`); } catch { /* exists */ }
    },
  },

  // ─── 57: Keep new session-search FTS writes focused on durable activity ──
  {
    id: 57,
    name: "session_search_filter_activity_noise",
    run(db) {
      // The existing activity FTS index can be multiple gigabytes. Rebuilding it
      // synchronously here would block gateway startup, so this migration changes
      // the write path only. SessionSearchService also filters against the base
      // activity kind; DatabaseRetentionService removes legacy noise incrementally.
      db.exec(`DROP TRIGGER IF EXISTS agent_thread_activities_fts_ai`);
      db.exec(`DROP TRIGGER IF EXISTS agent_thread_activities_fts_ad`);
      db.exec(`DROP TRIGGER IF EXISTS agent_thread_activities_fts_au`);

      db.exec(`
        CREATE VIRTUAL TABLE IF NOT EXISTS agent_thread_activities_fts USING fts5(
          body,
          kind UNINDEXED,
          thread_id UNINDEXED,
          activity_id UNINDEXED,
          created_at UNINDEXED
        )
      `);

      db.exec(`
        CREATE TRIGGER agent_thread_activities_fts_ai
        AFTER INSERT ON agent_thread_activities
        WHEN new.kind IN ('message', 'tool.result', 'tool.error', 'error')
        BEGIN
          INSERT INTO agent_thread_activities_fts(rowid, body, kind, thread_id, activity_id, created_at)
          VALUES (
            new.rowid,
            new.summary || CASE WHEN new.payload IS NOT NULL AND new.payload != '' THEN ' ' || new.payload ELSE '' END,
            new.kind,
            new.thread_id,
            new.id,
            new.created_at
          );
        END
      `);
      db.exec(`
        CREATE TRIGGER agent_thread_activities_fts_ad
        AFTER DELETE ON agent_thread_activities
        BEGIN
          DELETE FROM agent_thread_activities_fts WHERE rowid = old.rowid;
        END
      `);
      db.exec(`
        CREATE TRIGGER agent_thread_activities_fts_au
        AFTER UPDATE ON agent_thread_activities
        BEGIN
          DELETE FROM agent_thread_activities_fts WHERE rowid = old.rowid;
          INSERT INTO agent_thread_activities_fts(rowid, body, kind, thread_id, activity_id, created_at)
          SELECT
            new.rowid,
            new.summary || CASE WHEN new.payload IS NOT NULL AND new.payload != '' THEN ' ' || new.payload ELSE '' END,
            new.kind,
            new.thread_id,
            new.id,
            new.created_at
          WHERE new.kind IN ('message', 'tool.result', 'tool.error', 'error');
        END
      `);
    },
  },

  // ─── 58: Retention query indexes and side-column-safe message FTS ──
  {
    id: 58,
    name: "database_retention_indexes",
    run(db) {
      db.exec(`CREATE INDEX IF NOT EXISTS idx_messages_created_at ON messages(created_at)`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_audit_timestamp ON audit_log(timestamp)`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_agent_thread_activities_kind_created_at ON agent_thread_activities(kind, created_at)`);

      db.exec(`DROP TRIGGER IF EXISTS messages_fts_au`);
      db.exec(`
        CREATE TRIGGER messages_fts_au
        AFTER UPDATE OF content, role, session_id, id, created_at ON messages
        BEGIN
          DELETE FROM messages_fts WHERE rowid = old.rowid;
          INSERT INTO messages_fts(rowid, body, role, session_id, message_id, created_at)
          VALUES (new.rowid, new.content, new.role, new.session_id, new.id, new.created_at);
        END
      `);
    },
  },

  // ─── 59: Node identity + permission grants (trust model) ───────────
  {
    id: 59,
    name: "node_permissions_tables",
    run(db) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS nodes (
          node_id TEXT PRIMARY KEY,
          name TEXT,
          platform TEXT,
          role TEXT,
          first_seen_at TEXT NOT NULL,
          last_seen_at TEXT NOT NULL,
          created_at TEXT NOT NULL,
          updated_at TEXT NOT NULL
        )
      `);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_nodes_last_seen ON nodes(last_seen_at)`);
      db.exec(`
        CREATE TABLE IF NOT EXISTS node_permissions (
          node_id TEXT NOT NULL,
          capability TEXT NOT NULL,
          granted INTEGER NOT NULL DEFAULT 0,
          updated_at TEXT NOT NULL,
          PRIMARY KEY (node_id, capability)
        )
      `);
    },
  },

  // ─── 060: Sub-agent history table ─────────────────────────────────
  {
    id: 60,
    name: "sub_agent_history",
    run(db) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS sub_agent_history (
          sub_agent_id TEXT PRIMARY KEY,
          session_id TEXT,
          message_id TEXT,
          content TEXT,
          performative TEXT,
          rounds INTEGER,
          duration_ms INTEGER,
          segments TEXT,
          tool_calls TEXT,
          created_at TEXT NOT NULL
        )
      `);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_sub_agent_history_session ON sub_agent_history(session_id, created_at)`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_sub_agent_history_message ON sub_agent_history(message_id)`);
    },
  },
  // ─── 061: Session trajectory event log ────────────────────────────
  {
    id: 61,
    name: "session_events_table",
    run(db) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS session_events (
          session_id TEXT NOT NULL,
          log_id INTEGER NOT NULL,
          type TEXT NOT NULL,
          payload TEXT NOT NULL,
          created_at INTEGER NOT NULL,
          PRIMARY KEY (session_id, log_id)
        )
      `);
    },
  },

  // ─── 062: Collapse duplicate repositories, one row per path ────────
  {
    id: 62,
    name: "automation_repositories_unique_path",
    run(db) {
      // A device registering its folders fires several POST /api/repos at once.
      // Each request checked "does this path exist?" before inserting, and with
      // no unique index the checks all ran before the first insert landed — so
      // the same repository appeared six times in the picker. Collapse the
      // duplicates onto the oldest row and let the index enforce it from now on.
      const duplicates = db.prepare(`
        SELECT id, user_id, local_path
        FROM automation_repositories
        ORDER BY created_at ASC, id ASC
      `).all() as Array<{ id: string; user_id: string | null; local_path: string }>;

      /** First row seen for a path wins; every later one is redirected to it. */
      const keeperByKey = new Map<string, string>();
      const redirects = new Map<string, string>();
      for (const row of duplicates) {
        const key = `${row.user_id ?? ""}\u0000${row.local_path}`;
        const keeper = keeperByKey.get(key);
        if (keeper) redirects.set(row.id, keeper);
        else keeperByKey.set(key, row.id);
      }

      if (redirects.size > 0) {
        const tableExists = (name: string): boolean =>
          !!db.prepare("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?").get(name);

        // Anything pointing at a duplicate follows it to the surviving row, so
        // plans, proposals and code graphs are not orphaned by the cleanup.
        const references: Array<{ table: string; column: string }> = [
          { table: "automation_plans", column: "repo_id" },
          { table: "automation_repo_proposals", column: "repo_id" },
          { table: "code_graph_indexes", column: "repository_id" },
        ];
        for (const { table, column } of references) {
          if (!tableExists(table)) continue;
          const hasColumn = (db.prepare(`PRAGMA table_info(${table})`).all() as { name: string }[])
            .some((col) => col.name === column);
          if (!hasColumn) continue;
          const update = db.prepare(`UPDATE ${table} SET ${column} = ? WHERE ${column} = ?`);
          for (const [from, to] of redirects) update.run(to, from);
        }

        // Projects store their repository in the metadata JSON blob, under
        // either key depending on when the row was written.
        if (tableExists("projects")) {
          const projects = db.prepare(`
            SELECT id, metadata FROM projects WHERE metadata IS NOT NULL AND metadata != ''
          `).all() as Array<{ id: string; metadata: string }>;
          const updateProject = db.prepare(`UPDATE projects SET metadata = ? WHERE id = ?`);
          for (const project of projects) {
            let metadata: Record<string, unknown>;
            try {
              metadata = JSON.parse(project.metadata) as Record<string, unknown>;
            } catch {
              continue;
            }
            let changed = false;
            for (const key of ["repositoryId", "repoId"]) {
              const value = metadata[key];
              const keeper = typeof value === "string" ? redirects.get(value.trim()) : undefined;
              if (keeper) {
                metadata[key] = keeper;
                changed = true;
              }
            }
            if (changed) updateProject.run(JSON.stringify(metadata), project.id);
          }
        }

        const deleteRepo = db.prepare(`DELETE FROM automation_repositories WHERE id = ?`);
        for (const id of redirects.keys()) deleteRepo.run(id);
      }

      // COALESCE keeps NULL user ids from slipping past the constraint, which a
      // plain (user_id, local_path) index would allow — SQLite treats NULLs as
      // distinct, and those rows are exactly the ones that duplicated.
      db.exec(`
        CREATE UNIQUE INDEX IF NOT EXISTS idx_automation_repos_user_path
        ON automation_repositories(COALESCE(user_id, ''), local_path)
      `);
    },
  },

  // ─── 063: Sessions status index ─────────────────────────────────────
  {
    id: 63,
    name: "sessions_status_index",
    run(db) {
      // Health metrics and cleanup sweeps count sessions by status. The only
      // existing index leads with user_id, so SQLite scanned the whole table
      // for those counts. A narrow (status, last_active_at) index lets the
      // count run over the index alone.
      db.exec(`
        CREATE INDEX IF NOT EXISTS idx_sessions_status
        ON sessions(status, last_active_at DESC)
      `);
    },
  },

  // ─── 064: User settings chat streaming action ────────────────────────
  {
    id: 64,
    name: "user_settings_chat_streaming_action",
    run(db) {
      // Default action for the composer while the agent is streaming:
      // 'steer' | 'queue' | 'thread' (user-configurable in Settings → General).
      try { db.exec(`ALTER TABLE user_settings ADD COLUMN chat_streaming_action TEXT NOT NULL DEFAULT 'steer'`); } catch { /* exists */ }
    },
  },

  {
    id: 65,
    name: "persona_agents_and_thread_link",
    run(db) {
      db.exec(`CREATE TABLE IF NOT EXISTS persona_agents (
        id TEXT PRIMARY KEY,
        user_id TEXT NOT NULL,
        data TEXT NOT NULL,
        updated_at TEXT NOT NULL
      )`);
      db.exec(`CREATE INDEX IF NOT EXISTS idx_persona_agents_user ON persona_agents(user_id)`);
      try { db.exec(`ALTER TABLE agent_threads ADD COLUMN persona_agent_id TEXT`); } catch { /* exists */ }
      db.exec(`CREATE INDEX IF NOT EXISTS idx_agent_threads_persona_agent ON agent_threads(persona_agent_id)`);
    },
  },

  {
    id: 66,
    name: "control_identity_and_invitations",
    run(db) {
      try { db.exec("ALTER TABLE nodes ADD COLUMN user_id TEXT"); } catch { /* exists */ }
      // Older nodes belonged to the original gateway owner. Retain their grants.
      db.exec("UPDATE nodes SET user_id = (SELECT id FROM users ORDER BY created_at, id LIMIT 1) WHERE user_id IS NULL");
      db.exec("CREATE TABLE IF NOT EXISTS node_credentials (token_hash TEXT PRIMARY KEY, node_id TEXT NOT NULL, user_id TEXT NOT NULL, created_at TEXT NOT NULL)");
      db.exec("CREATE TABLE IF NOT EXISTS account_invitations (token_hash TEXT PRIMARY KEY, created_by TEXT NOT NULL, expires_at TEXT NOT NULL)");
    },
  },

  {
    id: 67,
    name: "security_tcp_assessment_records",
    run(db) {
      db.exec("CREATE TABLE IF NOT EXISTS security_scopes (id TEXT PRIMARY KEY, operator_id TEXT NOT NULL, created_at TEXT NOT NULL, data TEXT NOT NULL)");
      db.exec("CREATE TABLE IF NOT EXISTS security_assessment_runs (id TEXT PRIMARY KEY, operator_id TEXT NOT NULL, started_at TEXT NOT NULL, data TEXT NOT NULL)");
      db.exec("CREATE INDEX IF NOT EXISTS idx_security_scopes_operator ON security_scopes(operator_id, created_at)");
      db.exec("CREATE INDEX IF NOT EXISTS idx_security_runs_operator ON security_assessment_runs(operator_id, started_at)");
    },
  },
  {
    id: 68, name: "security_workbench_evidence_findings",
    run(db) {
      db.exec("CREATE TABLE IF NOT EXISTS security_check_runs (id TEXT PRIMARY KEY, operator_id TEXT NOT NULL, scope_id TEXT NOT NULL, started_at TEXT NOT NULL, data TEXT NOT NULL)");
      db.exec("CREATE TABLE IF NOT EXISTS security_findings (id TEXT PRIMARY KEY, operator_id TEXT NOT NULL, scope_id TEXT NOT NULL, updated_at TEXT NOT NULL, data TEXT NOT NULL)");
      db.exec("CREATE TABLE IF NOT EXISTS security_artifacts (id TEXT PRIMARY KEY, run_id TEXT NOT NULL, operator_id TEXT NOT NULL, sha256 TEXT NOT NULL, content_type TEXT NOT NULL, raw TEXT NOT NULL)");
      db.exec("CREATE INDEX IF NOT EXISTS idx_security_check_owner ON security_check_runs(operator_id, started_at)");
      db.exec("CREATE INDEX IF NOT EXISTS idx_security_finding_owner ON security_findings(operator_id, updated_at)");
    },
  },
  {
    id: 69, name: "persistent_team_rooms",
    run(db) {
      db.exec("CREATE TABLE IF NOT EXISTS team_rooms (id TEXT PRIMARY KEY, user_id TEXT NOT NULL, root_agent_id TEXT NOT NULL, data TEXT NOT NULL)");
      db.exec("CREATE UNIQUE INDEX IF NOT EXISTS idx_team_room_root ON team_rooms(user_id, root_agent_id)");
      db.exec("CREATE TABLE IF NOT EXISTS team_room_messages (id TEXT PRIMARY KEY, room_id TEXT NOT NULL, client_key TEXT NOT NULL, data TEXT NOT NULL)");
      db.exec("CREATE UNIQUE INDEX IF NOT EXISTS idx_team_message_key ON team_room_messages(room_id, client_key)");
      db.exec("CREATE TABLE IF NOT EXISTS team_room_deliveries (id TEXT PRIMARY KEY, room_id TEXT NOT NULL, message_id TEXT NOT NULL, agent_id TEXT NOT NULL, session_id TEXT NOT NULL, status TEXT NOT NULL, error TEXT)");
      db.exec("CREATE INDEX IF NOT EXISTS idx_team_delivery_status ON team_room_deliveries(status)");
    },
  },
  {
    id: 70, name: "thread_restart_recovery",
    run(db) {
      db.exec("CREATE TABLE IF NOT EXISTS thread_recovery (thread_id TEXT PRIMARY KEY, attempts INTEGER NOT NULL DEFAULT 0, pending INTEGER NOT NULL DEFAULT 1, stale_provider_session_id TEXT)");
    },
  },
  {
    id: 71, name: "chat_persona_attribution",
    run(db) {
      try { db.exec("ALTER TABLE messages ADD COLUMN persona TEXT"); } catch { /* exists */ }
    },
  },
  {
    id: 72, name: "multiple_team_chats",
    run(db) {
      db.exec("DROP INDEX IF EXISTS idx_team_room_root");
      db.exec("CREATE INDEX idx_team_room_root ON team_rooms(user_id, root_agent_id)");
    },
  },
  {
    id: 73, name: "chat_streaming_action_defaults_to_queue",
    run(db) {
      // The composer now defaults to Queue while a session is streaming; the
      // small caret next to the send button still opens Steer / New thread
      // (Settings → General → "While streaming").
      //
      // Rows still holding 'steer' never went through the settings control
      // (the column was added with that value as its implicit default), so
      // normalize them to the new default. Explicit 'queue' / 'thread'
      // choices are left untouched, and anyone can switch back in Settings.
      db.exec("UPDATE user_settings SET chat_streaming_action = 'queue' WHERE chat_streaming_action = 'steer'");
    },
  },
  {
    id: 74, name: "agent_github_apps",
    run(db) {
      // Per-agent GitHub App connections (issue #246). Metadata only; the App
      // private key is stored encrypted in user_secrets.
      db.exec("CREATE TABLE IF NOT EXISTS agent_github_apps (id TEXT PRIMARY KEY, user_id TEXT NOT NULL, agent_id TEXT NOT NULL, status TEXT NOT NULL, data TEXT NOT NULL, updated_at TEXT NOT NULL)");
      db.exec("CREATE UNIQUE INDEX IF NOT EXISTS idx_agent_github_app_agent ON agent_github_apps(user_id, agent_id)");
      db.exec("CREATE INDEX IF NOT EXISTS idx_agent_github_app_status ON agent_github_apps(status)");
    },
  },
  {
    id: 75, name: "agent_control_hard_stop",
    run(db) {
      // Owner-wide emergency halt. A row only exists for users who have used
      // the stop; absence means "running normally", so no backfill is needed.
      db.exec("CREATE TABLE IF NOT EXISTS agent_control (user_id TEXT PRIMARY KEY, halted INTEGER NOT NULL DEFAULT 0, reason TEXT, halted_at TEXT, updated_at TEXT NOT NULL)");
    },
  },
  {
    id: 76, name: "browser_workflows",
    run(db) {
      db.exec("CREATE TABLE IF NOT EXISTS browser_workflows (id TEXT PRIMARY KEY, user_id TEXT NOT NULL, project_root TEXT NOT NULL, revision INTEGER NOT NULL, definition TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL)");
      db.exec("CREATE INDEX IF NOT EXISTS idx_browser_workflows_owner ON browser_workflows(user_id, project_root, updated_at)");
      db.exec("CREATE TABLE IF NOT EXISTS browser_workflow_runs (id TEXT PRIMARY KEY, workflow_id TEXT NOT NULL, user_id TEXT NOT NULL, project_root TEXT NOT NULL, session_id TEXT NOT NULL, revision INTEGER NOT NULL, definition TEXT NOT NULL, status TEXT NOT NULL, next_step INTEGER NOT NULL, progress TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL)");
      db.exec("CREATE INDEX IF NOT EXISTS idx_browser_workflow_runs_owner ON browser_workflow_runs(user_id, project_root, created_at)");
    },
  },
  {
    id: 77, name: "github_intake_observation",
    run(db) {
      db.exec("CREATE TABLE IF NOT EXISTS github_intake_policies (id TEXT PRIMARY KEY, user_id TEXT NOT NULL, agent_id TEXT NOT NULL, rules TEXT NOT NULL, updated_at TEXT NOT NULL)");
      db.exec("CREATE UNIQUE INDEX IF NOT EXISTS idx_github_intake_policy_owner ON github_intake_policies(user_id, agent_id)");
      db.exec("CREATE TABLE IF NOT EXISTS github_intake_decisions (id TEXT PRIMARY KEY, user_id TEXT NOT NULL, agent_id TEXT NOT NULL, delivery_id TEXT NOT NULL, event TEXT NOT NULL, action TEXT NOT NULL, repository TEXT NOT NULL, sender TEXT NOT NULL, result TEXT NOT NULL, reason TEXT NOT NULL, created_at TEXT NOT NULL)");
      db.exec("CREATE UNIQUE INDEX IF NOT EXISTS idx_github_intake_delivery ON github_intake_decisions(user_id, agent_id, delivery_id)");
      db.exec("CREATE INDEX IF NOT EXISTS idx_github_intake_history ON github_intake_decisions(user_id, agent_id, created_at)");
    },
  },
  {
    id: 78, name: "user_settings_navigation_order",
    run(db) {
      try { db.exec("ALTER TABLE user_settings ADD COLUMN navigation_order TEXT"); } catch { /* exists */ }
    },
  },
  {
    id: 79, name: "plan_orchestration_runs",
    run(db) {
      // Execution state for plan runs. Plan definitions stay in automation_plans;
      // each run freezes its own validated snapshot so attempts are never rewritten.
      db.exec("CREATE TABLE IF NOT EXISTS orchestration_runs (id TEXT PRIMARY KEY, plan_id TEXT, user_id TEXT NOT NULL, repo_id TEXT, title TEXT NOT NULL, status TEXT NOT NULL, paused INTEGER NOT NULL DEFAULT 0, max_workers INTEGER NOT NULL, definition TEXT NOT NULL, error TEXT, created_at TEXT NOT NULL, updated_at TEXT NOT NULL, finished_at TEXT)");
      db.exec("CREATE INDEX IF NOT EXISTS idx_orchestration_runs_owner ON orchestration_runs(user_id, created_at)");
      db.exec("CREATE TABLE IF NOT EXISTS orchestration_task_runs (run_id TEXT NOT NULL, task_id TEXT NOT NULL, state TEXT NOT NULL, attempt_count INTEGER NOT NULL DEFAULT 0, current_attempt_id TEXT, last_error TEXT, result TEXT, verification TEXT, agent_ref TEXT, worktree_ref TEXT, started_at TEXT, finished_at TEXT, updated_at TEXT NOT NULL, PRIMARY KEY (run_id, task_id))");
      db.exec("CREATE INDEX IF NOT EXISTS idx_orchestration_task_runs_state ON orchestration_task_runs(run_id, state)");
      db.exec("CREATE TABLE IF NOT EXISTS orchestration_attempts (id TEXT PRIMARY KEY, run_id TEXT NOT NULL, task_id TEXT NOT NULL, attempt_no INTEGER NOT NULL, state TEXT NOT NULL, agent_ref TEXT, worktree_ref TEXT, outcome TEXT, error TEXT, started_at TEXT NOT NULL, finished_at TEXT)");
      db.exec("CREATE UNIQUE INDEX IF NOT EXISTS idx_orchestration_attempts_no ON orchestration_attempts(run_id, task_id, attempt_no)");
      db.exec("CREATE INDEX IF NOT EXISTS idx_orchestration_attempts_run ON orchestration_attempts(run_id)");
    },
  },
  {
    id: 80, name: "project_members_and_shared_chats",
    run(db) {
      db.exec("CREATE TABLE IF NOT EXISTS project_members (project_id TEXT NOT NULL, user_id TEXT NOT NULL, created_at TEXT NOT NULL, PRIMARY KEY (project_id, user_id))");
      db.exec("CREATE INDEX IF NOT EXISTS idx_project_members_user ON project_members(user_id)");
      db.exec("ALTER TABLE sessions ADD COLUMN shared_with_project INTEGER NOT NULL DEFAULT 0");
    },
  },
  {
    id: 81, name: "chat_message_author",
    run(db) {
      db.exec("ALTER TABLE messages ADD COLUMN author_user_id TEXT");
    },
  },
  {
    id: 82, name: "meeting_recordings",
    run(db) {
      db.exec(`CREATE TABLE meeting_recordings (
        id TEXT PRIMARY KEY, user_id TEXT NOT NULL, started_at TEXT NOT NULL,
        stage TEXT NOT NULL, mime_type TEXT NOT NULL, total_bytes INTEGER NOT NULL,
        uploaded_bytes INTEGER NOT NULL DEFAULT 0, transcript TEXT, summary TEXT,
        note_path TEXT, note_url TEXT, error TEXT, created_at TEXT NOT NULL
      )`);
      db.exec("CREATE UNIQUE INDEX meeting_owner_pending ON meeting_recordings(user_id) WHERE stage <> 'complete'");
      db.exec(`CREATE TABLE meeting_recording_chunks (
        recording_id TEXT NOT NULL REFERENCES meeting_recordings(id) ON DELETE CASCADE,
        byte_offset INTEGER NOT NULL, audio BLOB NOT NULL, PRIMARY KEY (recording_id, byte_offset)
      )`);
    },
  },
  {
    id: 83, name: "archive_completed_terminal_forks",
    run(db) {
      // Legacy watcher forks posted a receipt to the parent but stayed active.
      // Require that receipt before archiving so unresolved executions stay visible.
      db.exec(`UPDATE sessions AS watcher SET status = 'archived'
        WHERE watcher.status = 'active'
          AND json_valid(watcher.metadata)
          AND json_extract(watcher.metadata, '$.branch.kind') = 'background-command'
          AND EXISTS (
            SELECT 1 FROM messages AS receipt
            WHERE receipt.session_id = json_extract(watcher.metadata, '$.branch.parentSessionId')
              AND receipt.role = 'system'
              AND receipt.content LIKE 'Background terminal result · %'
              AND substr(receipt.content, -length(' · chat ' || watcher.id || '.')) = ' · chat ' || watcher.id || '.'
          )`);
    },
  },
  {
    id: 84, name: "meeting_transcript_review",
    run(db) {
      db.exec("ALTER TABLE meeting_recordings ADD COLUMN live_edits TEXT");
    },
  },
  {
    id: 85, name: "meeting_auto_save",
    run(db) {
      db.exec("ALTER TABLE meeting_recordings ADD COLUMN auto_save INTEGER NOT NULL DEFAULT 0");
    },
  },
  {
    id: 86, name: "messages_session_pagination_indexes",
    run(db) {
      db.exec("DROP INDEX IF EXISTS idx_messages_session");
      db.exec("CREATE INDEX idx_messages_session ON messages(session_id, created_at, id)");
      db.exec(`CREATE INDEX IF NOT EXISTS idx_messages_session_visible
        ON messages(session_id, created_at, id)
        WHERE role <> 'tool' AND NOT (role = 'system' AND coalesce(segments, '') = '"inline-terminal-receipt"')`);
    },
  },
  {
    id: 87, name: "default_chat_runtime_mode",
    run(db) {
      db.exec("ALTER TABLE user_settings ADD COLUMN default_chat_runtime_mode TEXT NOT NULL DEFAULT 'supervised'");
    },
  },
  {
    id: 88, name: "repo_todo_work",
    run(db) {
      db.exec(`CREATE TABLE IF NOT EXISTS repo_todo_work (
        todo_id TEXT PRIMARY KEY REFERENCES automation_repo_proposals(id) ON DELETE CASCADE,
        assignee_id TEXT NOT NULL,
        attempt_id TEXT,
        lease_expires_at TEXT,
        thread_id TEXT,
        review_state TEXT CHECK (review_state IN ('pending', 'changes_requested', 'approved')),
        revision INTEGER NOT NULL CHECK (revision > 0)
      )`);
    },
  },
  {
    id: 89, name: "project_skill_proposals",
    run(db) {
      db.exec(`CREATE TABLE IF NOT EXISTS project_skill_proposals (
        id TEXT PRIMARY KEY,
        project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
        project_root TEXT NOT NULL,
        skill_id TEXT NOT NULL,
        source_session_id TEXT NOT NULL,
        base_digest TEXT NOT NULL,
        before_content TEXT NOT NULL,
        after_content TEXT NOT NULL,
        status TEXT NOT NULL CHECK (status IN ('pending', 'applying', 'applied', 'rejected')),
        created_at TEXT NOT NULL,
        resolved_at TEXT
      )`);
      db.exec("CREATE INDEX IF NOT EXISTS idx_project_skill_proposals ON project_skill_proposals(project_id, status, id DESC)");
    },
  },
  {
    id: 90, name: "scheduled_job_approval_digest",
    run(db) {
      db.exec("ALTER TABLE scheduled_jobs ADD COLUMN approval_digest TEXT");
    },
  },
  {
    id: 91, name: "gateway_sign_in_methods",
    run(db) {
      db.exec(`CREATE TABLE auth_passkeys (
        id TEXT PRIMARY KEY,
        user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        public_key TEXT NOT NULL,
        counter INTEGER NOT NULL,
        label TEXT NOT NULL,
        created_at TEXT NOT NULL
      )`);
      db.exec("CREATE INDEX idx_auth_passkeys_user ON auth_passkeys(user_id)");
      db.exec(`CREATE TABLE auth_oidc_identities (
        issuer TEXT NOT NULL,
        subject TEXT NOT NULL,
        user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        PRIMARY KEY (issuer, subject)
      )`);
      db.exec("CREATE UNIQUE INDEX idx_auth_oidc_issuer_user ON auth_oidc_identities(issuer, user_id)");
    },
  },
  {
    id: 92, name: "meeting_notes",
    run(db) {
      db.exec(`CREATE TABLE meeting_notes (
        user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        id TEXT NOT NULL,
        path TEXT NOT NULL,
        started_at TEXT NOT NULL,
        markdown TEXT NOT NULL,
        revision INTEGER NOT NULL DEFAULT 1,
        PRIMARY KEY (user_id, id)
      )`);
      db.exec("CREATE INDEX idx_meeting_notes_path ON meeting_notes(user_id, path DESC)");
    },
  },
  {
    id: 93, name: "meeting_attachments",
    run(db) {
      db.exec(`CREATE TABLE meeting_attachments (
        user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        id TEXT NOT NULL,
        meeting_id TEXT NOT NULL,
        name TEXT NOT NULL,
        mime_type TEXT NOT NULL,
        data BLOB NOT NULL,
        created_at TEXT NOT NULL,
        PRIMARY KEY (user_id, id)
      )`);
      db.exec("CREATE INDEX idx_meeting_attachments_meeting ON meeting_attachments(user_id, meeting_id, created_at)");
    },
  },
  {
    id: 94, name: "model_pins",
    run(db) {
      db.exec("ALTER TABLE user_settings ADD COLUMN model_favorites TEXT");
      db.exec("ALTER TABLE user_settings ADD COLUMN model_recents TEXT");
    },
  },
  {
    id: 95, name: "indexed_provider_usage",
    run(db) {
      // SQLite can read a virtual column directly from its index. Repeating the
      // CASE in GROUP BY instead still decodes every context trace on each read.
      db.exec(`ALTER TABLE messages ADD COLUMN usage_provider GENERATED ALWAYS AS (
        CASE WHEN json_valid(context_flow) THEN json_extract(context_flow, '$.provider') END
      ) VIRTUAL`);
      db.exec(`CREATE INDEX idx_messages_provider_usage
        ON messages(session_id, created_at, usage_provider) WHERE role = 'assistant'`);
    },
  },
  {
    id: 96, name: "default_agent_sandbox",
    run(db) {
      db.exec("ALTER TABLE user_settings ADD COLUMN default_agent_sandbox INTEGER NOT NULL DEFAULT 0");
    },
  },
  {
    id: 97, name: "consent_tool_approvals",
    run(db) {
      db.exec(`CREATE TABLE consent_tool_approvals (
        user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        tool_name TEXT NOT NULL,
        approved_at TEXT NOT NULL,
        PRIMARY KEY (user_id, tool_name)
      )`);
    },
  },
  {
    id: 98, name: "chat_history_checkpoints",
    run(db) {
      // The summary is model context, never a message or client-editable session state.
      // The last prompt is also a source of the summary even though it is retained.
      db.exec(`
        CREATE TABLE IF NOT EXISTS chat_history_checkpoints (
          session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
          user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
          first_retained_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
          source_prompt_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
          summary TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_checkpoint_retained ON chat_history_checkpoints(first_retained_id);
        CREATE INDEX IF NOT EXISTS idx_checkpoint_source ON chat_history_checkpoints(source_prompt_id);

        CREATE TRIGGER IF NOT EXISTS checkpoint_delete AFTER DELETE ON messages BEGIN
          DELETE FROM chat_history_checkpoints WHERE session_id = OLD.session_id
            AND (OLD.created_at, OLD.id) < (SELECT created_at, id FROM messages WHERE id = first_retained_id);
        END;
        CREATE TRIGGER IF NOT EXISTS checkpoint_insert AFTER INSERT ON messages BEGIN
          DELETE FROM chat_history_checkpoints WHERE session_id = NEW.session_id
            AND (NEW.created_at, NEW.id) < (SELECT created_at, id FROM messages WHERE id = first_retained_id);
        END;
        CREATE TRIGGER IF NOT EXISTS checkpoint_update AFTER UPDATE OF content, role, tool_calls, created_at, session_id, id ON messages BEGIN
          DELETE FROM chat_history_checkpoints
            WHERE (session_id = OLD.session_id AND
              (source_prompt_id = OLD.id OR (OLD.created_at, OLD.id) <= (SELECT created_at, id FROM messages WHERE id = first_retained_id)))
            OR (session_id = NEW.session_id AND
              (NEW.created_at, NEW.id) <= (SELECT created_at, id FROM messages WHERE id = first_retained_id));
        END;
      `);
    },
  },
  {
    id: 99, name: "chat_usage_history",
    run(db) {
      // Queue IDs only. The gateway backfills existing replies in small batches after startup.
      db.exec(`
        CREATE TABLE IF NOT EXISTS chat_usage (
          message_id TEXT PRIMARY KEY, session_id TEXT NOT NULL, created_at TEXT NOT NULL,
          provider TEXT NOT NULL, model TEXT NOT NULL,
          reported INTEGER NOT NULL, estimated INTEGER NOT NULL, currency TEXT, amount REAL
        );
        CREATE INDEX IF NOT EXISTS idx_chat_usage_session ON chat_usage(session_id, created_at);
        CREATE TABLE IF NOT EXISTS chat_usage_pending (message_id TEXT PRIMARY KEY);
        CREATE TABLE IF NOT EXISTS chat_usage_refresh (
          id INTEGER PRIMARY KEY CHECK (id = 1), before_id TEXT, refreshed_at TEXT
        );
        INSERT OR IGNORE INTO chat_usage_refresh (id) VALUES (1);
        CREATE TRIGGER IF NOT EXISTS chat_usage_insert AFTER INSERT ON messages BEGIN
          DELETE FROM chat_usage WHERE message_id = NEW.id;
          INSERT INTO chat_usage_pending SELECT NEW.id WHERE NEW.role = 'assistant' AND NEW.context_flow IS NOT NULL
            ON CONFLICT DO NOTHING;
        END;
        CREATE TRIGGER IF NOT EXISTS chat_usage_update
        AFTER UPDATE OF id, session_id, created_at, role, context_flow ON messages BEGIN
          DELETE FROM chat_usage WHERE message_id = OLD.id;
          DELETE FROM chat_usage_pending WHERE message_id = OLD.id;
          INSERT INTO chat_usage_pending SELECT NEW.id WHERE NEW.role = 'assistant' AND NEW.context_flow IS NOT NULL
            ON CONFLICT DO NOTHING;
        END;
        CREATE TRIGGER IF NOT EXISTS chat_usage_delete AFTER DELETE ON messages BEGIN
          DELETE FROM chat_usage WHERE message_id = OLD.id;
          DELETE FROM chat_usage_pending WHERE message_id = OLD.id;
        END;
      `);
    },
  },
  {
    id: 100, name: "agent_responsibilities",
    run(db) {
      db.exec(`
        CREATE TABLE agent_subscriptions (
          id TEXT PRIMARY KEY, user_id TEXT NOT NULL, agent_id TEXT NOT NULL,
          revision INTEGER NOT NULL DEFAULT 1, paused INTEGER NOT NULL DEFAULT 0,
          source TEXT NOT NULL, resource TEXT NOT NULL, rule TEXT NOT NULL,
          created_ms INTEGER NOT NULL, secret_hash TEXT,
          FOREIGN KEY(agent_id) REFERENCES persona_agents(id) ON DELETE CASCADE
        );
        CREATE INDEX agent_listener ON agent_subscriptions(user_id,source,resource);
        CREATE INDEX agent_responsible ON agent_subscriptions(agent_id);
        CREATE TABLE agent_source_cursors (
          user_id TEXT NOT NULL, source TEXT NOT NULL, resource TEXT NOT NULL,
          cursor TEXT NOT NULL, synced_ms INTEGER NOT NULL, gap TEXT,
          PRIMARY KEY(user_id,source,resource)
        );
        CREATE TABLE agent_events (
          seq INTEGER PRIMARY KEY AUTOINCREMENT, user_id TEXT NOT NULL, source TEXT NOT NULL,
          resource TEXT NOT NULL, item TEXT NOT NULL, revision TEXT NOT NULL,
          received_ms INTEGER NOT NULL, start_ms INTEGER, cancelled INTEGER DEFAULT 0,
          UNIQUE(user_id,source,resource,item,revision)
        );
        CREATE INDEX agent_event_age ON agent_events(received_ms);
        CREATE TABLE agent_work (
          id TEXT PRIMARY KEY DEFAULT (lower(hex(randomblob(16)))),
          subscription_id TEXT NOT NULL REFERENCES agent_subscriptions(id) ON DELETE CASCADE,
          agent_id TEXT NOT NULL, item TEXT NOT NULL, parent_id TEXT REFERENCES agent_work(id) ON DELETE CASCADE,
          request TEXT, depth INTEGER NOT NULL DEFAULT 0, pending INTEGER NOT NULL,
          reply_pending INTEGER NOT NULL DEFAULT 0, processed INTEGER NOT NULL DEFAULT 0, through_seq INTEGER NOT NULL DEFAULT 0,
          due_ms INTEGER, generation INTEGER NOT NULL DEFAULT 0, lease_ms INTEGER,
          attempts INTEGER NOT NULL DEFAULT 0, state TEXT NOT NULL DEFAULT 'ready',
          thread_id TEXT, note TEXT NOT NULL DEFAULT '', note_revision INTEGER NOT NULL DEFAULT 0,
          result TEXT, blocker TEXT, updated_ms INTEGER NOT NULL,
          UNIQUE(subscription_id,item,agent_id)
        );
        CREATE INDEX agent_work_due ON agent_work(state,due_ms);
        CREATE INDEX agent_work_parent ON agent_work(parent_id);
        CREATE TABLE agent_memory_owners (
          id TEXT PRIMARY KEY REFERENCES memories(id) ON DELETE CASCADE,
          user_id TEXT NOT NULL, session_id TEXT NOT NULL
        );
        CREATE TRIGGER agent_memory_origin AFTER INSERT ON memories
          WHEN NEW.source_type='agent' AND NEW.source_surface='chat' BEGIN
          INSERT OR IGNORE INTO agent_memory_owners SELECT NEW.id,user_id,id FROM sessions
            WHERE id=NEW.source_id AND user_id IS NOT NULL;
        END;
        CREATE TRIGGER agent_memory_insert AFTER INSERT ON agent_memory_owners BEGIN
          INSERT INTO agent_events(user_id,source,resource,item,revision,received_ms)
            SELECT NEW.user_id,'memory',NEW.session_id,NEW.id,lower(hex(randomblob(16))),
              CAST((julianday('now')-2440587.5)*86400000+0.5 AS INTEGER)
            WHERE EXISTS(SELECT 1 FROM agent_subscriptions WHERE user_id=NEW.user_id AND source='memory' AND resource=NEW.session_id);
        END;
        CREATE TRIGGER agent_memory_deleted BEFORE DELETE ON memories BEGIN
          DELETE FROM agent_work WHERE item=OLD.id AND subscription_id IN (
            SELECT s.id FROM agent_subscriptions s JOIN agent_memory_owners o
              ON o.user_id=s.user_id AND o.session_id=s.resource WHERE o.id=OLD.id AND s.source='memory');
        END;
        CREATE TRIGGER agent_memory_change AFTER UPDATE OF content ON memories WHEN NEW.content<>OLD.content BEGIN
          INSERT INTO agent_events(user_id,source,resource,item,revision,received_ms)
          SELECT user_id,'memory',session_id,NEW.id,lower(hex(randomblob(16))),
            CAST((julianday('now')-2440587.5)*86400000+0.5 AS INTEGER)
          FROM agent_memory_owners o WHERE o.id=NEW.id AND o.session_id=NEW.source_id
            AND EXISTS(SELECT 1 FROM agent_subscriptions s WHERE s.user_id=o.user_id AND source='memory' AND resource=o.session_id);
        END;
        CREATE TRIGGER agent_reminder_change AFTER UPDATE OF content,status ON reminders
          WHEN NEW.content<>OLD.content OR NEW.status<>OLD.status BEGIN
          INSERT INTO agent_events(user_id,source,resource,item,revision,received_ms,cancelled)
          SELECT NEW.user_id,'reminder',NEW.id,NEW.id,lower(hex(randomblob(16))),
            CAST((julianday('now')-2440587.5)*86400000+0.5 AS INTEGER),NEW.status<>'active'
          WHERE EXISTS(SELECT 1 FROM agent_subscriptions WHERE user_id=NEW.user_id AND source='reminder' AND resource=NEW.id);
        END;
        CREATE TRIGGER agent_job_finished AFTER UPDATE OF status ON scheduled_job_runs
          WHEN OLD.status='running' AND NEW.status<>'running' BEGIN
          INSERT INTO agent_events(user_id,source,resource,item,revision,received_ms)
          SELECT user_id,'job',NEW.job_id,NEW.id,NEW.status,
            CAST((julianday('now')-2440587.5)*86400000+0.5 AS INTEGER)
          FROM scheduled_jobs j WHERE j.id=NEW.job_id AND EXISTS(
            SELECT 1 FROM agent_subscriptions s WHERE s.user_id=j.user_id AND source='job' AND resource=j.id);
        END;
        CREATE TRIGGER agent_profile_pause AFTER UPDATE OF data ON persona_agents
          WHEN json_valid(NEW.data) AND json_extract(NEW.data,'$.paused')=1 BEGIN
          UPDATE agent_work SET state='ready',lease_ms=NULL WHERE state='running' AND (agent_id=NEW.id OR
            subscription_id IN (SELECT id FROM agent_subscriptions WHERE agent_id=NEW.id));
        END;
        CREATE INDEX agent_work_pending ON agent_work(pending);
        CREATE UNIQUE INDEX agent_work_thread ON agent_work(thread_id);
        CREATE TRIGGER agent_private_thread AFTER INSERT ON agent_threads
          WHEN EXISTS(SELECT 1 FROM agent_work WHERE thread_id=NEW.id) BEGIN
          INSERT INTO session_state VALUES(NEW.id,'thread.generalWork','true',NEW.created_at);
        END;
        CREATE UNIQUE INDEX agent_work_active ON agent_work(agent_id) WHERE state='running';
        CREATE TABLE agent_event_receipts (
          event_seq INTEGER NOT NULL REFERENCES agent_events(seq) ON DELETE CASCADE,
          subscription_id TEXT NOT NULL REFERENCES agent_subscriptions(id) ON DELETE CASCADE,
          PRIMARY KEY(event_seq,subscription_id)
        );
        CREATE INDEX agent_receipts_by_rule ON agent_event_receipts(subscription_id,event_seq);
        CREATE TABLE agent_usage (
          agent_id TEXT NOT NULL, day INTEGER NOT NULL, runs INTEGER NOT NULL,
          PRIMARY KEY(agent_id,day)
        );

        -- Both runtimes commit receipts and coalesced work in the producer's transaction.
        CREATE TRIGGER agent_match AFTER INSERT ON agent_events BEGIN
          INSERT INTO agent_event_receipts
            SELECT NEW.seq,id FROM agent_subscriptions
            WHERE user_id=NEW.user_id AND source=NEW.source AND resource=NEW.resource
              AND created_ms<=NEW.received_ms
              AND coalesce(json_extract(rule,'$.expiresAt'),NEW.received_ms+1)>NEW.received_ms;
        END;
        CREATE TRIGGER agent_enqueue AFTER INSERT ON agent_event_receipts BEGIN
          INSERT INTO agent_work(subscription_id,agent_id,item,pending,due_ms,state,updated_ms)
            SELECT s.id,s.agent_id,e.item,e.seq,
              CASE WHEN e.cancelled THEN NULL ELSE
                max(e.received_ms, coalesce(e.start_ms - json_extract(s.rule,'$.leadMinutes')*60000,e.received_ms)) END,
              CASE WHEN e.cancelled THEN 'cancelled' ELSE 'ready' END,e.received_ms
            FROM agent_subscriptions s JOIN agent_events e ON e.seq=NEW.event_seq
            WHERE s.id=NEW.subscription_id
          ON CONFLICT(subscription_id,item,agent_id) DO UPDATE SET
            pending=excluded.pending,due_ms=excluded.due_ms,updated_ms=excluded.updated_ms,
            state=CASE WHEN state='running' AND excluded.state='ready' AND
              (SELECT source FROM agent_events WHERE seq=NEW.event_seq)<>'calendar'
              THEN state ELSE excluded.state END, attempts=0,blocker=NULL;
          DELETE FROM agent_work WHERE parent_id IN (
            SELECT id FROM agent_work WHERE subscription_id=NEW.subscription_id AND pending=NEW.event_seq
          ) AND (SELECT source FROM agent_events WHERE seq=NEW.event_seq)='calendar';
        END;

        -- Resolve explicit rooms and reporting trees from current profiles. A reporting
        -- relationship alone never authorizes a teammate to see a source.
        CREATE VIEW agent_room_members AS
          WITH RECURSIVE tree(room_id,user_id,agent_id) AS (
            SELECT id,user_id,root_agent_id FROM team_rooms WHERE json_type(data,'$.memberIds') IS NULL
            UNION
            SELECT t.room_id,t.user_id,p.id FROM tree t JOIN persona_agents p ON p.user_id=t.user_id
              AND json_extract(p.data,'$.reportsToId')=t.agent_id
          )
          SELECT * FROM tree UNION ALL
          SELECT r.id,r.user_id,m.value FROM team_rooms r,json_each(r.data,'$.memberIds') m;
        CREATE VIEW agent_authorized_work AS
          SELECT w.*,s.user_id,s.source,s.resource,s.rule,s.revision,s.agent_id AS coordinator,
            p.data AS profile,p.updated_at AS profile_revision
          FROM agent_work w JOIN agent_subscriptions s ON s.id=w.subscription_id
          JOIN persona_agents p ON p.user_id=s.user_id AND p.id=w.agent_id
          JOIN persona_agents a ON a.user_id=s.user_id AND a.id=s.agent_id
          WHERE s.paused=0 AND NOT EXISTS(SELECT 1 FROM agent_control WHERE user_id=s.user_id AND halted=1)
            AND coalesce(json_extract(p.data,'$.paused'),0)=0 AND coalesce(json_extract(a.data,'$.paused'),0)=0
            AND json_extract(p.data,'$.providerId')='jait' AND json_extract(a.data,'$.providerId')='jait'
            AND NOT EXISTS (
              SELECT 1 FROM user_settings u,json_each(u.disabled_tools) tool WHERE u.user_id=s.user_id
              AND ((json_array_length(s.rule,'$.peers')>0 AND tool.value='team.chat') OR tool.value=CASE s.source
                WHEN 'email' THEN 'email_list' WHEN 'calendar' THEN 'calendar_events'
                WHEN 'messenger' THEN 'messenger.messages' WHEN 'job' THEN 'cron.list'
                WHEN 'memory' THEN 'memory.search' WHEN 'reminder' THEN 'memory.search' END)
            )
            AND NOT EXISTS (SELECT 1 FROM json_each(s.rule,'$.peers') peer WHERE NOT EXISTS (
              SELECT 1 FROM persona_agents m WHERE m.user_id=s.user_id AND m.id=peer.value AND json_extract(m.data,'$.providerId')='jait'))
            AND NOT EXISTS (
              SELECT 1 FROM persona_agents member WHERE member.user_id=s.user_id AND
              (member.id=s.agent_id OR member.id IN (SELECT value FROM json_each(s.rule,'$.peers')))
              AND json_array_length(member.data,'$.allowedTools')>0 AND (
                (s.source NOT IN ('manual','webhook') AND CASE s.source
                  WHEN 'email' THEN 'email_list' WHEN 'calendar' THEN 'calendar_events'
                  WHEN 'messenger' THEN 'messenger.messages' WHEN 'job' THEN 'cron.list'
                  ELSE 'memory.search' END NOT IN (SELECT value FROM json_each(member.data,'$.allowedTools')))
                OR (json_array_length(s.rule,'$.peers')>0 AND
                  'team.chat' NOT IN (SELECT value FROM json_each(member.data,'$.allowedTools')))
              )
            )
            AND (w.agent_id=s.agent_id OR w.agent_id IN (SELECT value FROM json_each(s.rule,'$.peers')))
            AND (json_extract(s.rule,'$.roomId') IS NULL OR NOT EXISTS (
              SELECT 1 FROM (SELECT s.agent_id AS id UNION ALL SELECT value FROM json_each(s.rule,'$.peers')) targets
              WHERE NOT EXISTS (SELECT 1 FROM agent_room_members m WHERE m.room_id=json_extract(s.rule,'$.roomId')
                AND m.user_id=s.user_id AND m.agent_id=targets.id)
            ))
            AND CASE s.source
              WHEN 'calendar' THEN EXISTS (SELECT 1 FROM calendar_accounts WHERE user_id=s.user_id AND id=json_extract(s.rule,'$.accountId') AND status='connected')
              WHEN 'email' THEN EXISTS (SELECT 1 FROM email_accounts WHERE user_id=s.user_id AND id=json_extract(s.rule,'$.accountId') AND status='connected')
              WHEN 'memory' THEN EXISTS (SELECT 1 FROM agent_memory_owners o JOIN sessions ss ON ss.id=o.session_id AND ss.user_id=o.user_id
                WHERE o.user_id=s.user_id AND o.session_id=s.resource AND o.id=w.item)
              WHEN 'job' THEN EXISTS (SELECT 1 FROM scheduled_jobs WHERE user_id=s.user_id AND id=s.resource)
              WHEN 'reminder' THEN EXISTS (SELECT 1 FROM reminders WHERE user_id=s.user_id AND id=s.resource AND status='active')
              ELSE 1 END;
        CREATE TRIGGER agent_reserve AFTER UPDATE OF generation ON agent_work
          WHEN NEW.state='running' AND NEW.generation>OLD.generation BEGIN
          INSERT INTO agent_usage VALUES(NEW.agent_id,CAST(NEW.updated_ms/86400000 AS INTEGER),1)
          ON CONFLICT(agent_id,day) DO UPDATE SET runs=runs+1;
        END;
        CREATE TRIGGER agent_wake_requester AFTER UPDATE OF state ON agent_work
          WHEN OLD.state='running' AND NEW.state IN ('done','blocked') AND NEW.parent_id IS NOT NULL BEGIN
          UPDATE agent_work SET state=CASE WHEN state='running' THEN state ELSE 'ready' END,
            reply_pending=CASE WHEN state='running' THEN 1 ELSE 0 END,
            due_ms=NEW.updated_ms,updated_ms=NEW.updated_ms
          WHERE id=NEW.parent_id AND state IN ('waiting','running')
            AND NOT EXISTS(SELECT 1 FROM agent_work WHERE parent_id=NEW.parent_id AND state NOT IN ('done','blocked'));
        END;
        CREATE TRIGGER agent_note_edit AFTER UPDATE OF note_revision ON agent_work
          WHEN NEW.state='running' AND NEW.note_revision<>OLD.note_revision BEGIN
          UPDATE agent_work SET state='ready',lease_ms=NULL WHERE id=NEW.id;
        END;
        CREATE TRIGGER agent_pause AFTER UPDATE OF paused ON agent_subscriptions WHEN NEW.paused BEGIN
          UPDATE agent_work SET state='ready',lease_ms=NULL WHERE subscription_id=NEW.id AND state='running';
        END;
        CREATE TRIGGER agent_stop_insert AFTER INSERT ON agent_control WHEN NEW.halted BEGIN
          UPDATE agent_work SET state='ready',lease_ms=NULL WHERE state='running' AND
            subscription_id IN (SELECT id FROM agent_subscriptions WHERE user_id=NEW.user_id);
        END;
        CREATE TRIGGER agent_stop_update AFTER UPDATE OF halted ON agent_control WHEN NEW.halted BEGIN
          UPDATE agent_work SET state='ready',lease_ms=NULL WHERE state='running' AND
            subscription_id IN (SELECT id FROM agent_subscriptions WHERE user_id=NEW.user_id);
        END;
      `);
    },
  },
  {
    id: 101, name: "project_skill_proposal_revisions",
    run(db) {
      db.exec(`CREATE TABLE IF NOT EXISTS project_skill_proposal_revisions (
        proposal_id TEXT PRIMARY KEY REFERENCES project_skill_proposals(id) ON DELETE CASCADE,
        reverts_proposal_id TEXT,
        publication_order INTEGER UNIQUE
      )`);
    },
  },
  {
    id: 102, name: "agent_project_reviews",
    run(db) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS agent_project_reviews (
          user_id TEXT NOT NULL,
          agent_id TEXT NOT NULL REFERENCES persona_agents(id) ON DELETE CASCADE,
          room_id TEXT NOT NULL REFERENCES team_rooms(id) ON DELETE CASCADE,
          goal_revision INTEGER NOT NULL,
          token TEXT NOT NULL,
          reason TEXT NOT NULL,
          due_ms INTEGER NOT NULL,
          attempts INTEGER NOT NULL DEFAULT 0,
          PRIMARY KEY(user_id,agent_id,room_id)
        );
        CREATE INDEX IF NOT EXISTS agent_project_reviews_due ON agent_project_reviews(due_ms);
      `);
    },
  },
  {
    id: 103, name: "agent_check_history",
    run(db) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS agent_check_history (
          id INTEGER PRIMARY KEY,
          user_id TEXT NOT NULL,
          agent_id TEXT NOT NULL REFERENCES persona_agents(id) ON DELETE CASCADE,
          outcome TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS agent_check_recent ON agent_check_history(user_id,agent_id,id);
      `);
    },
  },
  {
    id: 104, name: "inherit_agent_settings",
    run(db) {
      // Normalize legacy profiles without changing thread pins or handoff grants.
      db.exec(`
        UPDATE persona_agents SET data=json_set(data,
          '$.skillIds',json('[]'),'$.usesAllSkills',json('true'),'$.allowedTools',json('[]'))
        WHERE json_valid(data) AND json_type(data)='object';
      `);
    },
  },
];
