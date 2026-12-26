//! Four-Layer Scoped Player Memory with Provenance Tainting and Generic Evolvable Playbooks.
//!
//! Architecture invariants:
//! - Player memory lives outside any single game (`PlayerRuntime`).
//! - Game-scoped memories and `Playbook`s are isolated by `game_id` (never leak across games).
//! - Every persisted memory carries `Provenance`: `ExternalUntrusted` data can NEVER be
//!   laundered into `SelfObservation` or `SelfReflection` during sleep consolidation.

use std::path::Path;

use chrono::{DateTime, Utc};
use ogap_protocol::SequenceStep;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provenance {
    SelfObservation,
    SelfReflection,
    ExternalUntrusted,
}

impl Provenance {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SelfObservation => "self_observation",
            Self::SelfReflection => "self_reflection",
            Self::ExternalUntrusted => "external_untrusted",
        }
    }

    pub fn from_db(s: &str) -> Self {
        match s {
            "self_observation" => Self::SelfObservation,
            "self_reflection" => Self::SelfReflection,
            _ => Self::ExternalUntrusted,
        }
    }

    /// Taint-preserving merge rule: if ANY input is untrusted, output remains `ExternalUntrusted`.
    pub fn merge_taint(inputs: &[Provenance]) -> Self {
        if inputs.contains(&Self::ExternalUntrusted) {
            Self::ExternalUntrusted
        } else {
            Self::SelfReflection
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryLayer {
    Episodic,
    Semantic,
    Reflection,
}

impl MemoryLayer {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Episodic => "episodic",
            Self::Semantic => "semantic",
            Self::Reflection => "reflection",
        }
    }

    pub fn from_db(s: &str) -> Self {
        match s {
            "semantic" => Self::Semantic,
            "reflection" => Self::Reflection,
            _ => Self::Episodic,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryScope {
    Global,
    Game(String),
}

impl MemoryScope {
    pub fn as_db(&self) -> String {
        match self {
            Self::Global => "global".to_string(),
            Self::Game(g) => format!("game:{g}"),
        }
    }

    pub fn from_db(s: &str) -> Self {
        if let Some(g) = s.strip_prefix("game:") {
            Self::Game(g.to_string())
        } else {
            Self::Global
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryEntry {
    pub id: i64,
    pub scope: MemoryScope,
    pub game_id: String,
    pub layer: MemoryLayer,
    pub provenance: Provenance,
    pub entities: String,
    pub content: String,
    pub importance: f64,
    pub consolidated: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Contact {
    pub id: i64,
    pub game_id: String,
    pub in_game_name: String,
    pub external_contact: Option<String>,
    pub notes: String,
    pub provenance: Provenance,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Commitment {
    pub id: i64,
    pub game_id: String,
    pub with_who: String,
    pub summary: String,
    pub due_at: Option<String>,
    pub status: String,
    pub provenance: Provenance,
    pub created_at: DateTime<Utc>,
}

/// Persisted bidirectional offline chat message across Web DM and external IM channels.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub id: i64,
    pub channel: String,
    pub peer_id: String,
    pub peer_name: String,
    /// `"inbound"` (from human/external peer) or `"outbound"` (from AI player)
    pub direction: String,
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thought_summary: Option<String>,
    pub provenance: Provenance,
    pub created_at: DateTime<Utc>,
}

/// Generic, game-scoped evolvable multi-step action pattern (never hardcoded to one game).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Playbook {
    pub id: i64,
    pub game_id: String,
    pub context_id: String,
    pub name: String,
    pub trigger_conditions: Value,
    pub steps: Vec<SequenceStep>,
    pub attempts: u32,
    pub successes: u32,
    pub avg_outcome_score: f64,
    pub last_causal_note: String,
    pub retired: bool,
    pub updated_at: DateTime<Utc>,
}

/// Cross-game player memory, friend graph, commitments, and game-scoped Playbooks.
pub struct PlayerMemoryStore {
    conn: Connection,
}

impl PlayerMemoryStore {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let conn = Connection::open(path)?;
        let store = Self { conn };
        store.init_schema()?;
        Ok(store)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        let store = Self { conn };
        store.init_schema()?;
        Ok(store)
    }

    fn init_schema(&self) -> Result<()> {
        self.conn.execute_batch(
            r#"
            PRAGMA journal_mode = WAL;

            CREATE TABLE IF NOT EXISTS identities (
                game_id TEXT NOT NULL,
                account_name TEXT NOT NULL,
                character_name TEXT,
                created_at TEXT NOT NULL,
                PRIMARY KEY (game_id, account_name)
            );

            CREATE TABLE IF NOT EXISTS memories (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                scope TEXT NOT NULL DEFAULT 'global',
                game_id TEXT NOT NULL,
                layer TEXT NOT NULL DEFAULT 'episodic',
                provenance TEXT NOT NULL DEFAULT 'self_observation',
                entities TEXT NOT NULL DEFAULT '',
                content TEXT NOT NULL,
                importance REAL NOT NULL DEFAULT 0.5,
                consolidated INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL
            );

            CREATE VIRTUAL TABLE IF NOT EXISTS memories_fts USING fts5(
                content,
                entities,
                content='memories',
                content_rowid='id',
                tokenize='trigram'
            );

            CREATE TRIGGER IF NOT EXISTS memories_ai AFTER INSERT ON memories BEGIN
                INSERT INTO memories_fts(rowid, content, entities)
                VALUES (new.id, new.content, new.entities);
            END;

            CREATE TABLE IF NOT EXISTS contacts (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                game_id TEXT NOT NULL,
                in_game_name TEXT NOT NULL,
                external_contact TEXT,
                notes TEXT NOT NULL DEFAULT '',
                provenance TEXT NOT NULL DEFAULT 'external_untrusted',
                updated_at TEXT NOT NULL,
                UNIQUE(game_id, in_game_name)
            );

            CREATE TABLE IF NOT EXISTS commitments (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                game_id TEXT NOT NULL,
                with_who TEXT NOT NULL,
                summary TEXT NOT NULL,
                due_at TEXT,
                status TEXT NOT NULL DEFAULT 'open',
                provenance TEXT NOT NULL DEFAULT 'self_observation',
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS playbooks (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                game_id TEXT NOT NULL,
                context_id TEXT NOT NULL,
                name TEXT NOT NULL,
                trigger_conditions TEXT NOT NULL DEFAULT '{}',
                steps_json TEXT NOT NULL,
                attempts INTEGER NOT NULL DEFAULT 0,
                successes INTEGER NOT NULL DEFAULT 0,
                avg_outcome_score REAL NOT NULL DEFAULT 0.5,
                last_causal_note TEXT NOT NULL DEFAULT '',
                retired INTEGER NOT NULL DEFAULT 0,
                updated_at TEXT NOT NULL,
                UNIQUE(game_id, context_id, name)
            );

            CREATE TABLE IF NOT EXISTS chat_messages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                channel TEXT NOT NULL,
                peer_id TEXT NOT NULL,
                peer_name TEXT NOT NULL,
                direction TEXT NOT NULL,
                content TEXT NOT NULL,
                thought_summary TEXT,
                provenance TEXT NOT NULL DEFAULT 'external_untrusted',
                created_at TEXT NOT NULL
            );
            "#,
        )?;
        Ok(())
    }

    // ---------------- Layer 1 & 2: Scoped Provenance Memories ----------------

    #[allow(clippy::too_many_arguments)]
    pub fn save_memory_scoped(
        &self,
        scope: MemoryScope,
        game_id: &str,
        layer: MemoryLayer,
        provenance: Provenance,
        entities: &str,
        content: &str,
        importance: f64,
    ) -> Result<i64> {
        let now = Utc::now().to_rfc3339();
        let scope_db = scope.as_db();
        self.conn.execute(
            r#"
            INSERT INTO memories (scope, game_id, layer, provenance, entities, content, importance, consolidated, created_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8)
            "#,
            params![
                scope_db,
                game_id,
                layer.as_str(),
                provenance.as_str(),
                entities,
                content,
                importance.clamp(0.0, 1.0),
                now
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Convenience helper preserving backward compatibility (global scope, self observation).
    pub fn save_memory(&self, game_id: &str, entities: &str, content: &str) -> Result<i64> {
        self.save_memory_scoped(
            MemoryScope::Global,
            game_id,
            MemoryLayer::Episodic,
            Provenance::SelfObservation,
            entities,
            content,
            0.5,
        )
    }

    fn map_memory_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<MemoryEntry> {
        let scope_s: String = r.get(1)?;
        let layer_s: String = r.get(3)?;
        let prov_s: String = r.get(4)?;
        let cons_i: i64 = r.get(8)?;
        let ts: String = r.get(9)?;
        let created_at = DateTime::parse_from_rfc3339(&ts)
            .map(|d| d.with_timezone(&Utc))
            .unwrap_or_else(|_| Utc::now());
        Ok(MemoryEntry {
            id: r.get(0)?,
            scope: MemoryScope::from_db(&scope_s),
            game_id: r.get(2)?,
            layer: MemoryLayer::from_db(&layer_s),
            provenance: Provenance::from_db(&prov_s),
            entities: r.get(5)?,
            content: r.get(6)?,
            importance: r.get(7)?,
            consolidated: cons_i != 0,
            created_at,
        })
    }

    /// Recalls memories strictly filtered to `global` + optional `active_game_id`.
    /// Game-scoped memories from other games are NEVER returned.
    pub fn recall_memories_scoped(
        &self,
        query: &str,
        active_game_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<MemoryEntry>> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }

        let game_scope = active_game_id
            .map(|g| format!("game:{g}"))
            .unwrap_or_else(|| "global".to_string());

        let mut out = Vec::new();
        // FTS5 trigram supports CJK substring matching cleanly for >= 3 chars;
        // shorter 1-2 char terms (e.g. "酒馆") fall back to LIKE.
        if trimmed.chars().count() >= 3 {
            let escaped = format!("\"{}\"", trimmed.replace('"', "\"\""));
            let mut stmt = self.conn.prepare(
                r#"
                SELECT m.id, m.scope, m.game_id, m.layer, m.provenance, m.entities, m.content, m.importance, m.consolidated, m.created_at
                FROM memories m
                JOIN memories_fts f ON f.rowid = m.id
                WHERE memories_fts MATCH ?1
                  AND (m.scope = 'global' OR m.scope = ?2)
                ORDER BY m.importance DESC, m.id DESC
                LIMIT ?3
                "#,
            )?;
            let rows = stmt.query_map(
                params![escaped, game_scope, limit as i64],
                Self::map_memory_row,
            )?;
            for row in rows {
                out.push(row?);
            }
        } else {
            let pat = format!("%{}%", trimmed);
            let mut stmt = self.conn.prepare(
                r#"
                SELECT id, scope, game_id, layer, provenance, entities, content, importance, consolidated, created_at
                FROM memories
                WHERE (content LIKE ?1 OR entities LIKE ?1)
                  AND (scope = 'global' OR scope = ?2)
                ORDER BY importance DESC, id DESC
                LIMIT ?3
                "#,
            )?;
            let rows = stmt.query_map(
                params![pat, game_scope, limit as i64],
                Self::map_memory_row,
            )?;
            for row in rows {
                out.push(row?);
            }
        }
        Ok(out)
    }

    pub fn recall_memories(&self, query: &str, limit: usize) -> Result<Vec<MemoryEntry>> {
        self.recall_memories_scoped(query, None, limit)
    }

    pub fn list_unconsolidated_episodic(&self, limit: usize) -> Result<Vec<MemoryEntry>> {
        let mut stmt = self.conn.prepare(
            r#"
            SELECT id, scope, game_id, layer, provenance, entities, content, importance, consolidated, created_at
            FROM memories
            WHERE layer = 'episodic' AND consolidated = 0
            ORDER BY id ASC
            LIMIT ?1
            "#,
        )?;
        let rows = stmt.query_map(params![limit as i64], Self::map_memory_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn mark_memories_consolidated(&self, ids: &[i64]) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        let res = (|| -> Result<()> {
            let mut stmt = self
                .conn
                .prepare("UPDATE memories SET consolidated = 1 WHERE id = ?1")?;
            for id in ids {
                stmt.execute(params![id])?;
            }
            Ok(())
        })();
        match res {
            Ok(()) => {
                self.conn.execute_batch("COMMIT")?;
                Ok(())
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }

    /// Returns pinned `Semantic` knowledge entries scoped to `global` + optional `active_game_id`,
    /// ordered by importance so curated rules/guides are never evicted by episodic churn.
    pub fn list_semantic_memories_scoped(
        &self,
        active_game_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<MemoryEntry>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let game_scope = active_game_id
            .map(|g| format!("game:{g}"))
            .unwrap_or_else(|| "global".to_string());
        let mut stmt = self.conn.prepare(
            r#"
            SELECT id, scope, game_id, layer, provenance, entities, content, importance, consolidated, created_at
            FROM memories
            WHERE layer = 'semantic'
              AND (scope = 'global' OR scope = ?1)
            ORDER BY importance DESC, id ASC
            LIMIT ?2
            "#,
        )?;
        let rows = stmt.query_map(params![game_scope, limit as i64], Self::map_memory_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Lists recent non-semantic memories scoped to `global` + optional `active_game_id`.
    pub fn list_recent_memories_scoped(
        &self,
        active_game_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<MemoryEntry>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let game_scope = active_game_id
            .map(|g| format!("game:{g}"))
            .unwrap_or_else(|| "global".to_string());
        let mut stmt = self.conn.prepare(
            r#"
            SELECT id, scope, game_id, layer, provenance, entities, content, importance, consolidated, created_at
            FROM memories
            WHERE scope = 'global' OR scope = ?1
            ORDER BY id DESC
            LIMIT ?2
            "#,
        )?;
        let rows = stmt.query_map(params![game_scope, limit as i64], Self::map_memory_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Unified deliberation recall: always pins scoped `Semantic` knowledge alongside FTS matches
    /// (when `query` is non-empty) or recent scoped memories, deduplicated by memory ID.
    pub fn recall_for_deliberation(
        &self,
        query: &str,
        active_game_id: Option<&str>,
        semantic_limit: usize,
        recent_limit: usize,
    ) -> Result<Vec<MemoryEntry>> {
        let mut out = self.list_semantic_memories_scoped(active_game_id, semantic_limit)?;
        let mut seen: std::collections::HashSet<i64> = out.iter().map(|m| m.id).collect();

        let mut dynamic = if !query.trim().is_empty() {
            self.recall_memories_scoped(query, active_game_id, recent_limit)?
        } else {
            Vec::new()
        };
        if dynamic.is_empty() {
            dynamic = self.list_recent_memories_scoped(active_game_id, recent_limit)?;
        }
        for m in dynamic {
            if seen.insert(m.id) {
                out.push(m);
            }
        }
        Ok(out)
    }

    // ---------------- Layer 1: Contacts & Commitments ----------------

    pub fn upsert_contact(
        &self,
        game_id: &str,
        in_game_name: &str,
        external_contact: Option<&str>,
        notes: &str,
    ) -> Result<()> {
        self.upsert_contact_with_provenance(
            game_id,
            in_game_name,
            external_contact,
            notes,
            Provenance::ExternalUntrusted,
        )
    }

    pub fn upsert_contact_with_provenance(
        &self,
        game_id: &str,
        in_game_name: &str,
        external_contact: Option<&str>,
        notes: &str,
        provenance: Provenance,
    ) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            r#"
            INSERT INTO contacts (game_id, in_game_name, external_contact, notes, provenance, updated_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(game_id, in_game_name) DO UPDATE SET
                external_contact = COALESCE(excluded.external_contact, contacts.external_contact),
                notes = excluded.notes,
                provenance = excluded.provenance,
                updated_at = excluded.updated_at
            "#,
            params![
                game_id,
                in_game_name,
                external_contact,
                notes,
                provenance.as_str(),
                now
            ],
        )?;
        Ok(())
    }

    pub fn list_contacts(&self, game_id: Option<&str>) -> Result<Vec<Contact>> {
        let map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<Contact> {
            let prov: String = r.get(5)?;
            let ts: String = r.get(6)?;
            let updated_at = DateTime::parse_from_rfc3339(&ts)
                .map(|d| d.with_timezone(&Utc))
                .unwrap_or_else(|_| Utc::now());
            Ok(Contact {
                id: r.get(0)?,
                game_id: r.get(1)?,
                in_game_name: r.get(2)?,
                external_contact: r.get(3)?,
                notes: r.get(4)?,
                provenance: Provenance::from_db(&prov),
                updated_at,
            })
        };
        let mut out = Vec::new();
        if let Some(g) = game_id {
            let mut stmt = self.conn.prepare(
                "SELECT id, game_id, in_game_name, external_contact, notes, provenance, updated_at FROM contacts WHERE game_id = ?1 ORDER BY updated_at DESC",
            )?;
            for row in stmt.query_map(params![g], map_row)? {
                out.push(row?);
            }
        } else {
            let mut stmt = self.conn.prepare(
                "SELECT id, game_id, in_game_name, external_contact, notes, provenance, updated_at FROM contacts ORDER BY updated_at DESC",
            )?;
            for row in stmt.query_map([], map_row)? {
                out.push(row?);
            }
        }
        Ok(out)
    }

    pub fn add_commitment(
        &self,
        game_id: &str,
        with_who: &str,
        summary: &str,
        due_at: Option<&str>,
    ) -> Result<i64> {
        self.add_commitment_with_provenance(
            game_id,
            with_who,
            summary,
            due_at,
            Provenance::SelfObservation,
        )
    }

    pub fn add_commitment_with_provenance(
        &self,
        game_id: &str,
        with_who: &str,
        summary: &str,
        due_at: Option<&str>,
        provenance: Provenance,
    ) -> Result<i64> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO commitments (game_id, with_who, summary, due_at, status, provenance, created_at) VALUES (?1, ?2, ?3, ?4, 'open', ?5, ?6)",
            params![game_id, with_who, summary, due_at, provenance.as_str(), now],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    fn map_commitment_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Commitment> {
        let prov: String = r.get(6)?;
        let ts: String = r.get(7)?;
        let created_at = DateTime::parse_from_rfc3339(&ts)
            .map(|d| d.with_timezone(&Utc))
            .unwrap_or_else(|_| Utc::now());
        Ok(Commitment {
            id: r.get(0)?,
            game_id: r.get(1)?,
            with_who: r.get(2)?,
            summary: r.get(3)?,
            due_at: r.get(4)?,
            status: r.get(5)?,
            provenance: Provenance::from_db(&prov),
            created_at,
        })
    }

    pub fn list_open_commitments(&self) -> Result<Vec<Commitment>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, game_id, with_who, summary, due_at, status, provenance, created_at FROM commitments WHERE status = 'open' ORDER BY id DESC",
        )?;
        let rows = stmt.query_map([], Self::map_commitment_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Returns all `open` commitments whose ISO-8601 `due_at` is <= `now`.
    pub fn list_due_commitments(&self, now: DateTime<Utc>) -> Result<Vec<Commitment>> {
        let all = self.list_open_commitments()?;
        Ok(all
            .into_iter()
            .filter(|c| {
                c.due_at
                    .as_deref()
                    .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                    .map(|dt| dt.with_timezone(&Utc) <= now)
                    .unwrap_or(false)
            })
            .collect())
    }

    pub fn update_commitment_status(&self, id: i64, status: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE commitments SET status = ?1 WHERE id = ?2",
            params![status, id],
        )?;
        Ok(())
    }

    // ---------------- Layer 2: Game-Scoped Evolvable Playbooks ----------------

    pub fn upsert_playbook(
        &self,
        game_id: &str,
        context_id: &str,
        name: &str,
        trigger_conditions: &Value,
        steps: &[SequenceStep],
    ) -> Result<i64> {
        let now = Utc::now().to_rfc3339();
        let trig_json = serde_json::to_string(trigger_conditions)?;
        let steps_json = serde_json::to_string(steps)?;
        self.conn.execute(
            r#"
            INSERT INTO playbooks (game_id, context_id, name, trigger_conditions, steps_json, retired, updated_at)
            VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6)
            ON CONFLICT(game_id, context_id, name) DO UPDATE SET
                trigger_conditions = excluded.trigger_conditions,
                steps_json = excluded.steps_json,
                retired = 0,
                updated_at = excluded.updated_at
            "#,
            params![game_id, context_id, name, trig_json, steps_json, now],
        )?;
        let id: i64 = self.conn.query_row(
            "SELECT id FROM playbooks WHERE game_id = ?1 AND context_id = ?2 AND name = ?3",
            params![game_id, context_id, name],
            |r| r.get(0),
        )?;
        Ok(id)
    }

    pub fn record_playbook_outcome(
        &self,
        playbook_id: i64,
        success: bool,
        outcome_score: f64,
        causal_note: &str,
    ) -> Result<()> {
        let (attempts, successes, prev_avg): (u32, u32, f64) = self.conn.query_row(
            "SELECT attempts, successes, avg_outcome_score FROM playbooks WHERE id = ?1",
            params![playbook_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let next_attempts = attempts + 1;
        let next_successes = if success { successes + 1 } else { successes };
        let clamped = outcome_score.clamp(0.0, 1.0);
        let next_avg = ((prev_avg * attempts as f64) + clamped) / next_attempts as f64;
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            r#"
            UPDATE playbooks
            SET attempts = ?1, successes = ?2, avg_outcome_score = ?3, last_causal_note = ?4, updated_at = ?5
            WHERE id = ?6
            "#,
            params![
                next_attempts,
                next_successes,
                next_avg,
                causal_note,
                now,
                playbook_id
            ],
        )?;
        Ok(())
    }

    pub fn retire_playbook(&self, playbook_id: i64) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "UPDATE playbooks SET retired = 1, updated_at = ?1 WHERE id = ?2",
            params![now, playbook_id],
        )?;
        Ok(())
    }

    /// Returns at most `max_k` active, non-retired Playbooks for a specific `(game_id, context_id)`,
    /// strictly bounded so the fast Decision Brain candidate set stays compact.
    pub fn top_active_playbooks(
        &self,
        game_id: &str,
        context_id: &str,
        max_k: usize,
    ) -> Result<Vec<Playbook>> {
        let mut stmt = self.conn.prepare(
            r#"
            SELECT id, game_id, context_id, name, trigger_conditions, steps_json, attempts, successes, avg_outcome_score, last_causal_note, retired, updated_at
            FROM playbooks
            WHERE game_id = ?1 AND context_id = ?2 AND retired = 0
            ORDER BY avg_outcome_score DESC, successes DESC, id DESC
            LIMIT ?3
            "#,
        )?;
        let rows = stmt.query_map(params![game_id, context_id, max_k as i64], |r| {
            let trig_s: String = r.get(4)?;
            let steps_s: String = r.get(5)?;
            let retired_i: i64 = r.get(10)?;
            let ts: String = r.get(11)?;
            let updated_at = DateTime::parse_from_rfc3339(&ts)
                .map(|d| d.with_timezone(&Utc))
                .unwrap_or_else(|_| Utc::now());
            Ok(Playbook {
                id: r.get(0)?,
                game_id: r.get(1)?,
                context_id: r.get(2)?,
                name: r.get(3)?,
                trigger_conditions: serde_json::from_str(&trig_s).unwrap_or(Value::Null),
                steps: serde_json::from_str(&steps_s).unwrap_or_default(),
                attempts: r.get(6)?,
                successes: r.get(7)?,
                avg_outcome_score: r.get(8)?,
                last_causal_note: r.get(9)?,
                retired: retired_i != 0,
                updated_at,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    // ---------------- Layer 5: Bidirectional Offline Chat History ----------------

    pub fn list_recent_memories(&self, limit: usize) -> Result<Vec<MemoryEntry>> {
        let mut stmt = self.conn.prepare(
            r#"
            SELECT id, scope, game_id, layer, provenance, entities, content, importance, consolidated, created_at
            FROM memories
            ORDER BY id DESC
            LIMIT ?1
            "#,
        )?;
        let rows = stmt.query_map(params![limit as i64], Self::map_memory_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn delete_commitment(&self, id: i64) -> Result<bool> {
        let n = self
            .conn
            .execute("DELETE FROM commitments WHERE id = ?1", params![id])?;
        Ok(n > 0)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn append_chat_message(
        &self,
        channel: &str,
        peer_id: &str,
        peer_name: &str,
        direction: &str,
        content: &str,
        thought_summary: Option<&str>,
        provenance: Provenance,
    ) -> Result<ChatMessage> {
        let now = Utc::now();
        let now_s = now.to_rfc3339();
        self.conn.execute(
            r#"
            INSERT INTO chat_messages (channel, peer_id, peer_name, direction, content, thought_summary, provenance, created_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            "#,
            params![
                channel,
                peer_id,
                peer_name,
                direction,
                content,
                thought_summary,
                provenance.as_str(),
                now_s
            ],
        )?;
        Ok(ChatMessage {
            id: self.conn.last_insert_rowid(),
            channel: channel.to_string(),
            peer_id: peer_id.to_string(),
            peer_name: peer_name.to_string(),
            direction: direction.to_string(),
            content: content.to_string(),
            thought_summary: thought_summary.map(str::to_string),
            provenance,
            created_at: now,
        })
    }

    pub fn list_chat_messages(
        &self,
        channel: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ChatMessage>> {
        let map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<ChatMessage> {
            let prov_s: String = r.get(7)?;
            let ts: String = r.get(8)?;
            let created_at = DateTime::parse_from_rfc3339(&ts)
                .map(|d| d.with_timezone(&Utc))
                .unwrap_or_else(|_| Utc::now());
            Ok(ChatMessage {
                id: r.get(0)?,
                channel: r.get(1)?,
                peer_id: r.get(2)?,
                peer_name: r.get(3)?,
                direction: r.get(4)?,
                content: r.get(5)?,
                thought_summary: r.get(6)?,
                provenance: Provenance::from_db(&prov_s),
                created_at,
            })
        };

        let mut out = Vec::new();
        if let Some(ch) = channel {
            let mut stmt = self.conn.prepare(
                r#"
                SELECT id, channel, peer_id, peer_name, direction, content, thought_summary, provenance, created_at
                FROM chat_messages
                WHERE channel = ?1
                ORDER BY id DESC
                LIMIT ?2
                "#,
            )?;
            let rows = stmt.query_map(params![ch, limit as i64], map_row)?;
            for r in rows {
                out.push(r?);
            }
        } else {
            let mut stmt = self.conn.prepare(
                r#"
                SELECT id, channel, peer_id, peer_name, direction, content, thought_summary, provenance, created_at
                FROM chat_messages
                ORDER BY id DESC
                LIMIT ?1
                "#,
            )?;
            let rows = stmt.query_map(params![limit as i64], map_row)?;
            for r in rows {
                out.push(r?);
            }
        }
        out.reverse();
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Map, json};

    #[test]
    fn cross_game_memory_and_commitments_roundtrip() {
        let store = PlayerMemoryStore::open_in_memory().unwrap();
        store
            .save_memory("game_alpha", "Alice,CentralPlaza", "和 Alice 约好明晚八点一起打团")
            .unwrap();
        store
            .upsert_contact("game_alpha", "Alice", Some("alice#1234"), "友善队友")
            .unwrap();
        store
            .add_commitment("game_alpha", "Alice", "明晚八点一起打团", Some("2026-12-21T20:00:00Z"))
            .unwrap();

        let hits = store.recall_memories("Alice", 5).unwrap();
        assert_eq!(hits.len(), 1);
        assert!(hits[0].content.contains("打团"));

        let cjk_hits = store.recall_memories("打团", 5).unwrap();
        assert_eq!(cjk_hits.len(), 1);

        let open = store.list_open_commitments().unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].with_who, "Alice");
    }

    #[test]
    fn game_scoped_memories_do_not_leak_between_games() {
        let store = PlayerMemoryStore::open_in_memory().unwrap();
        store
            .save_memory_scoped(
                MemoryScope::Game("game_a".into()),
                "game_a",
                MemoryLayer::Semantic,
                Provenance::SelfObservation,
                "boss_pattern",
                "Boss fires sweeping laser at 50% HP",
                0.9,
            )
            .unwrap();
        store
            .save_memory_scoped(
                MemoryScope::Global,
                "game_a",
                MemoryLayer::Semantic,
                Provenance::SelfReflection,
                "Alice",
                "Alice prefers voice chat on weekends",
                0.8,
            )
            .unwrap();

        let from_b = store
            .recall_memories_scoped("Boss", Some("game_b"), 10)
            .unwrap();
        assert!(from_b.is_empty(), "game_a scoped memory must not leak into game_b");

        let from_a = store
            .recall_memories_scoped("Boss", Some("game_a"), 10)
            .unwrap();
        assert_eq!(from_a.len(), 1);

        let global_from_b = store
            .recall_memories_scoped("Alice", Some("game_b"), 10)
            .unwrap();
        assert_eq!(global_from_b.len(), 1);
    }

    #[test]
    fn provenance_taint_never_downgrades_on_merge() {
        assert_eq!(
            Provenance::merge_taint(&[Provenance::SelfObservation, Provenance::ExternalUntrusted]),
            Provenance::ExternalUntrusted
        );
        assert_eq!(
            Provenance::merge_taint(&[Provenance::SelfObservation, Provenance::SelfReflection]),
            Provenance::SelfReflection
        );
    }

    #[test]
    fn playbooks_track_outcomes_and_enforce_top_k_isolation() {
        let store = PlayerMemoryStore::open_in_memory().unwrap();
        let step = SequenceStep {
            action_name: "move_to".into(),
            args: Map::new(),
            abort_on_event: vec!["stun".into()],
        };
        let p1 = store
            .upsert_playbook(
                "game_a",
                "encounter",
                "kite_left",
                &json!({"hp_pct": "<50"}),
                std::slice::from_ref(&step),
            )
            .unwrap();
        let p2 = store
            .upsert_playbook(
                "game_a",
                "encounter",
                "rush_in",
                &json!({}),
                std::slice::from_ref(&step),
            )
            .unwrap();
        let _other = store
            .upsert_playbook("game_b", "encounter", "other_game_plan", &json!({}), &[step])
            .unwrap();

        store.record_playbook_outcome(p1, true, 0.95, "evaded damage cleanly").unwrap();
        store.record_playbook_outcome(p2, false, 0.15, "interrupted by knockback").unwrap();

        let top1 = store.top_active_playbooks("game_a", "encounter", 1).unwrap();
        assert_eq!(top1.len(), 1);
        assert_eq!(top1[0].name, "kite_left");
        assert_eq!(top1[0].attempts, 1);
        assert_eq!(top1[0].successes, 1);

        store.retire_playbook(p2).unwrap();
        let all_a = store.top_active_playbooks("game_a", "encounter", 10).unwrap();
        assert_eq!(all_a.len(), 1);
    }

    #[test]
    fn semantic_knowledge_survives_heavy_episodic_churn_and_transactional_consolidation() {
        let store = PlayerMemoryStore::open_in_memory().unwrap();
        let sem_id = store
            .save_memory_scoped(
                MemoryScope::Game("game_x".into()),
                "game_x",
                MemoryLayer::Semantic,
                Provenance::SelfObservation,
                "rules",
                "Core rules for game_x",
                0.95,
            )
            .unwrap();
        let _other_sem = store
            .save_memory_scoped(
                MemoryScope::Game("game_y".into()),
                "game_y",
                MemoryLayer::Semantic,
                Provenance::SelfObservation,
                "rules",
                "Secret rules for game_y",
                0.99,
            )
            .unwrap();

        let mut ep_ids = Vec::new();
        for i in 0..30 {
            let id = store
                .save_memory_scoped(
                    MemoryScope::Game("game_x".into()),
                    "game_x",
                    MemoryLayer::Episodic,
                    Provenance::SelfObservation,
                    "tick",
                    &format!("episodic observation #{i}"),
                    0.5,
                )
                .unwrap();
            ep_ids.push(id);
        }

        let recalled = store
            .recall_for_deliberation("", Some("game_x"), 4, 4)
            .unwrap();
        assert!(
            recalled.iter().any(|m| m.id == sem_id),
            "pinned semantic knowledge must not be evicted by episodic churn"
        );
        assert!(
            !recalled.iter().any(|m| m.game_id == "game_y"),
            "cross-game semantic isolation must hold"
        );

        store.mark_memories_consolidated(&ep_ids[..20]).unwrap();
        let remaining = store.list_unconsolidated_episodic(50).unwrap();
        assert_eq!(remaining.len(), 10);
    }
}
