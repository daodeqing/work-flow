use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, Cursor, Read, Write};
use std::path::{Path, PathBuf};

use chrono::{Local, TimeZone, Timelike, Utc};
use rusqlite::{params, Connection, OpenFlags};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use uuid::Uuid;
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::config::{system_appdata_dir, system_home_dir, AppConfig, ClientRootsConfig};
use crate::db::{build_bilingual_search_plan, execute_batch_with_retry, SearchQueryMode};
use crate::dto::common::ClientSource;
use crate::dto::sessions::{
    IndexSessionsRequest, IndexSessionsResponse, SessionDetailDto, SessionExportOutcome,
    SessionHitDto, SessionInjectedInstructionDto, SessionMessageDto, SessionSearchQuery,
    SessionSearchResponse,
};
use crate::error::{WpError, WpResult};
use crate::workspace::strip_verbatim_prefix;

const MAX_LINE_BYTES: usize = 2 * 1024 * 1024;
const MAX_DETAIL_LINE_BYTES: usize = 16 * 1024 * 1024;
const MAX_DETAIL_FILE_BYTES: usize = 64 * 1024 * 1024;
const MAX_BODY_BYTES: usize = 1024 * 1024;
const MAX_PREVIEW_CHARS: usize = 300;
const MAX_TITLE_CHARS: usize = 120;
const CURRENT_SESSION_PARSER_VERSION: i64 = 4;
const MAX_SNIPPETS_PER_SESSION: usize = 8;
const MAX_SNIPPET_CHARS: usize = 1200;
const FLUSH_BATCH_RECORDS: usize = 25;
const FLUSH_BATCH_BODY_BYTES: usize = 4 * 1024 * 1024;
const STREAM_BUF_CAPACITY: usize = 64 * 1024;

#[derive(Debug, Clone, Default)]
pub struct SessionSourceRoots {
    pub codex_home: Option<PathBuf>,
    pub cindy_homes: Vec<PathBuf>,
    pub antigravity_root: Option<PathBuf>,
    pub antigravity_extra_roots: Vec<PathBuf>,
    pub claude_root: Option<PathBuf>,
    pub t3_userdata_dirs: Vec<PathBuf>,
    pub custom_session_dirs: Vec<(String, PathBuf)>,
}

impl SessionSourceRoots {
    pub fn isolated_empty() -> Self {
        Self::default()
    }

    pub fn from_env() -> Self {
        let home = system_home_dir();
        let appdata = system_appdata_dir(home.as_deref());

        let mut cindy_homes = Vec::new();
        if let Some(ref a) = appdata {
            cindy_homes.push(a.join("Cindy").join("codex-home"));
            cindy_homes.push(a.join("CindyGlobal").join("codex-home"));
        }

        Self {
            codex_home: home.as_ref().map(|h| h.join(".codex")),
            cindy_homes,
            antigravity_root: home.as_ref().map(|h| h.join(".gemini").join("antigravity")),
            antigravity_extra_roots: home
                .as_ref()
                .map(|h| vec![h.join(".gemini").join("antigravity-cli")])
                .unwrap_or_default(),
            claude_root: home.as_ref().map(|h| h.join(".claude")),
            t3_userdata_dirs: home
                .as_ref()
                .map(|h| vec![h.join(".t3").join("userdata")])
                .unwrap_or_default(),
            custom_session_dirs: Vec::new(),
        }
    }

    pub fn from_client_roots(client_roots: &ClientRootsConfig, app_config: &AppConfig) -> Self {
        let resolved = client_roots.resolve_with(app_config);
        let mut cindy_homes = Vec::new();
        if let Some(p) = resolved.cindy_home.clone() {
            cindy_homes.push(p);
        }
        if let Some(p) = resolved.cindy_global_home.clone() {
            cindy_homes.push(p);
        }
        let t3_userdata_dirs =
            crate::client_registry::resolve_t3_userdata_dirs(Path::new(""), &resolved, &[]);
        let antigravity_extra_roots =
            crate::client_registry::resolve_antigravity_extra_roots(&resolved, &[]);
        Self {
            codex_home: resolved.codex_home,
            cindy_homes,
            antigravity_root: resolved.antigravity_root,
            antigravity_extra_roots,
            claude_root: resolved.claude_home,
            t3_userdata_dirs,
            custom_session_dirs: Vec::new(),
        }
    }

    pub fn from_client_roots_with_conn(
        conn: &Connection,
        client_roots: &ClientRootsConfig,
        app_config: &AppConfig,
        data_root: &Path,
    ) -> Self {
        let resolved = client_roots.resolve_with(app_config);
        let mut cindy_homes = Vec::new();
        if let Some(p) = resolved.cindy_home.clone() {
            cindy_homes.push(p);
        }
        if let Some(p) = resolved.cindy_global_home.clone() {
            cindy_homes.push(p);
        }

        let adapters =
            crate::client_registry::resolve_all_client_adapters(Some(conn), data_root, &resolved);
        let custom_entries = crate::workflows::list_custom_clients(conn).unwrap_or_default();

        let mut codex_home = resolved.codex_home.clone();
        let mut antigravity_root = resolved.antigravity_root.clone();
        let antigravity_extra_roots =
            crate::client_registry::resolve_antigravity_extra_roots(&resolved, &custom_entries);
        let mut claude_root = resolved.claude_home.clone();
        let t3_userdata_dirs =
            crate::client_registry::resolve_t3_userdata_dirs(data_root, &resolved, &custom_entries);
        let mut custom_session_dirs: Vec<(String, PathBuf)> = Vec::new();

        for adapter in adapters {
            if !adapter.supports_local_sessions && !adapter.is_custom {
                continue;
            }
            match adapter.id.as_str() {
                "codex" => {
                    if adapter.is_custom {
                        if let Some(ref sdir) = adapter.sessions_dir {
                            if sdir.file_name() == Some(std::ffi::OsStr::new("sessions")) {
                                if let Some(parent) = sdir.parent() {
                                    codex_home = Some(parent.to_path_buf());
                                }
                            } else if !sdir.join("sessions").is_dir() {
                                custom_session_dirs.push(("codex".to_string(), sdir.clone()));
                            } else {
                                codex_home = Some(sdir.clone());
                            }
                        }
                    }
                }
                "claude" => {
                    if adapter.is_custom {
                        if let Some(ref sdir) = adapter.sessions_dir {
                            if sdir.file_name() == Some(std::ffi::OsStr::new("projects")) {
                                if let Some(parent) = sdir.parent() {
                                    claude_root = Some(parent.to_path_buf());
                                }
                            } else if !sdir.join("projects").is_dir() {
                                custom_session_dirs.push(("claude".to_string(), sdir.clone()));
                            } else {
                                claude_root = Some(sdir.clone());
                            }
                        }
                    }
                }
                "antigravity" => {
                    if adapter.is_custom {
                        if let Some(ref sdir) = adapter.sessions_dir {
                            if sdir.join("conversation_summaries.db").is_file()
                                || sdir.join("brain").is_dir()
                            {
                                antigravity_root = Some(sdir.clone());
                            } else if sdir.exists() {
                                custom_session_dirs.push(("antigravity".to_string(), sdir.clone()));
                            }
                        }
                    }
                }
                "t3" | "cindy" => {}
                other_id => {
                    if let Some(sdir) = adapter.sessions_dir {
                        if sdir.exists() {
                            custom_session_dirs.push((other_id.to_string(), sdir));
                        }
                    }
                    for extra in adapter.extra_session_dirs {
                        if extra.exists() {
                            custom_session_dirs.push((other_id.to_string(), extra));
                        }
                    }
                }
            }
        }

        Self {
            codex_home,
            cindy_homes,
            antigravity_root,
            antigravity_extra_roots,
            claude_root,
            t3_userdata_dirs,
            custom_session_dirs,
        }
    }
}

#[derive(Debug, Clone)]
struct ExistingSessionMeta {
    external_session_id: String,
    source_mtime: i64,
    source_size: i64,
    source_sha256: String,
    title: String,
    preview: String,
    parser_version: i64,
    session_updated_at: Option<String>,
    message_count: i64,
}

#[derive(Debug, Clone)]
struct PendingSessionRecord {
    client_id: String,
    external_session_id: String,
    title: String,
    workspace_path: Option<String>,
    source_path: String,
    source_mtime: i64,
    source_size: i64,
    source_sha256: String,
    message_count: i64,
    preview: String,
    body_text: String,
    session_updated_at: Option<String>,
    primary_model: Option<String>,
    models_map: BTreeMap<String, u64>,
    skills_used: Vec<String>,
    git_branch: Option<String>,
    active_hour: Option<i64>,
    token_estimate: i64,
}

/// Streaming single-pass SHA-256 reader wrapper so parsing and hashing share one file read.
struct HashingReader<R: Read> {
    inner: R,
    hasher: Sha256,
}

impl<R: Read> HashingReader<R> {
    fn new(inner: R) -> Self {
        Self {
            inner,
            hasher: Sha256::new(),
        }
    }

    /// Drains any unread trailing bytes so the returned hex digest always matches full-file SHA-256.
    fn finish_hex(mut self) -> WpResult<String> {
        let mut buf = [0u8; 8192];
        loop {
            let n = self.inner.read(&mut buf)?;
            if n == 0 {
                break;
            }
            self.hasher.update(&buf[..n]);
        }
        Ok(hex::encode(self.hasher.finalize()))
    }
}

impl<R: Read> Read for HashingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        if n > 0 {
            self.hasher.update(&buf[..n]);
        }
        Ok(n)
    }
}

struct CandidateFile {
    path: PathBuf,
    mtime: i64,
    size: i64,
}

struct SessionFlushSink<'a> {
    conn: &'a Connection,
    buffer: Vec<PendingSessionRecord>,
    buffered_body_bytes: usize,
    indexed_files: usize,
    indexed_messages: usize,
    skipped_unchanged: usize,
    upgrade_budget_remaining: Option<usize>,
}

impl<'a> SessionFlushSink<'a> {
    fn new(conn: &'a Connection, max_upgrade_files: Option<usize>) -> Self {
        Self {
            conn,
            buffer: Vec::with_capacity(FLUSH_BATCH_RECORDS),
            buffered_body_bytes: 0,
            indexed_files: 0,
            indexed_messages: 0,
            skipped_unchanged: 0,
            upgrade_budget_remaining: max_upgrade_files,
        }
    }

    fn try_consume_upgrade_budget(&mut self) -> bool {
        match self.upgrade_budget_remaining {
            None => true,
            Some(0) => false,
            Some(rem) => {
                self.upgrade_budget_remaining = Some(rem - 1);
                true
            }
        }
    }

    fn push(&mut self, rec: PendingSessionRecord) -> WpResult<()> {
        self.buffered_body_bytes = self.buffered_body_bytes.saturating_add(rec.body_text.len());
        self.buffer.push(rec);
        if self.buffer.len() >= FLUSH_BATCH_RECORDS
            || self.buffered_body_bytes >= FLUSH_BATCH_BODY_BYTES
        {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> WpResult<()> {
        if self.buffer.is_empty() {
            return Ok(());
        }
        let now = Utc::now().to_rfc3339();
        let mut batch_files = 0usize;
        let mut batch_messages = 0usize;

        execute_batch_with_retry(self.conn, "BEGIN IMMEDIATE;")?;
        let res = (|| -> WpResult<()> {
            let mut stmt = self.conn.prepare(
                "INSERT INTO sessions (
                    id, client, external_session_id, title, workspace_path,
                    source_path, source_mtime, source_size, source_sha256,
                    message_count, preview, body_text, session_updated_at, indexed_at, parser_version,
                    primary_model, models_json, skills_used_json, git_branch, active_hour, token_estimate
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)
                ON CONFLICT(source_path) DO UPDATE SET
                    client = excluded.client,
                    external_session_id = excluded.external_session_id,
                    title = excluded.title,
                    workspace_path = excluded.workspace_path,
                    source_mtime = excluded.source_mtime,
                    source_size = excluded.source_size,
                    source_sha256 = excluded.source_sha256,
                    message_count = excluded.message_count,
                    preview = excluded.preview,
                    body_text = excluded.body_text,
                    session_updated_at = excluded.session_updated_at,
                    indexed_at = excluded.indexed_at,
                    parser_version = excluded.parser_version,
                    primary_model = excluded.primary_model,
                    models_json = excluded.models_json,
                    skills_used_json = excluded.skills_used_json,
                    git_branch = excluded.git_branch,
                    active_hour = excluded.active_hour,
                    token_estimate = excluded.token_estimate
                RETURNING id",
            )?;
            let mut del_snip = self
                .conn
                .prepare("DELETE FROM session_snippets WHERE session_id = ?1")?;
            let mut ins_snip = self.conn.prepare(
                "INSERT INTO session_snippets (
                    id, session_id, client, workspace_path, language, kind, content, session_updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?;
            for rec in &self.buffer {
                let id = Uuid::new_v4().to_string();
                let models_json =
                    serde_json::to_string(&rec.models_map).unwrap_or_else(|_| "{}".to_string());
                let skills_json =
                    serde_json::to_string(&rec.skills_used).unwrap_or_else(|_| "[]".to_string());
                let persisted_id: String = stmt.query_row(
                    params![
                        id,
                        rec.client_id,
                        rec.external_session_id,
                        rec.title,
                        rec.workspace_path,
                        rec.source_path,
                        rec.source_mtime,
                        rec.source_size,
                        rec.source_sha256,
                        rec.message_count,
                        rec.preview,
                        rec.body_text,
                        rec.session_updated_at,
                        now,
                        CURRENT_SESSION_PARSER_VERSION,
                        rec.primary_model,
                        models_json,
                        skills_json,
                        rec.git_branch,
                        rec.active_hour,
                        rec.token_estimate,
                    ],
                    |r| r.get(0),
                )?;
                let _ = del_snip.execute([&persisted_id]);
                for (lang, kind, content) in extract_session_snippets(&rec.body_text) {
                    let sid = Uuid::new_v4().to_string();
                    let _ = ins_snip.execute(params![
                        sid,
                        persisted_id,
                        rec.client_id,
                        rec.workspace_path,
                        lang,
                        kind,
                        content,
                        rec.session_updated_at,
                    ]);
                }
                batch_files += 1;
                batch_messages += rec.message_count.max(0) as usize;
            }
            Ok(())
        })();

        match res {
            Ok(()) => {
                self.conn.execute_batch("COMMIT;")?;
                self.indexed_files += batch_files;
                self.indexed_messages += batch_messages;
                self.buffer.clear();
                self.buffer.shrink_to(FLUSH_BATCH_RECORDS);
                self.buffered_body_bytes = 0;
                Ok(())
            }
            Err(err) => {
                let _ = self.conn.execute_batch("ROLLBACK;");
                Err(err)
            }
        }
    }
}

pub(crate) enum BoundedLine {
    Eof,
    Line(String),
    Oversized,
}

pub(crate) fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    max_bytes: usize,
) -> std::io::Result<BoundedLine> {
    let mut buf: Vec<u8> = Vec::new();
    let mut total_bytes = 0usize;
    let mut oversized = false;
    let mut saw_any = false;

    loop {
        let avail = reader.fill_buf()?;
        if avail.is_empty() {
            break;
        }
        saw_any = true;
        if let Some(nl_pos) = avail.iter().position(|&b| b == b'\n') {
            let take = nl_pos + 1;
            if !oversized {
                if total_bytes + take <= max_bytes {
                    buf.extend_from_slice(&avail[..take]);
                } else {
                    oversized = true;
                    buf.clear();
                }
            }
            reader.consume(take);
            break;
        } else {
            let len = avail.len();
            if !oversized {
                if total_bytes + len <= max_bytes {
                    buf.extend_from_slice(avail);
                } else {
                    oversized = true;
                    buf.clear();
                }
            }
            total_bytes += len;
            reader.consume(len);
        }
    }

    if !saw_any {
        return Ok(BoundedLine::Eof);
    }
    if oversized {
        return Ok(BoundedLine::Oversized);
    }

    while buf.last().is_some_and(|&b| b == b'\n' || b == b'\r') {
        buf.pop();
    }
    Ok(BoundedLine::Line(
        String::from_utf8_lossy(&buf).into_owned(),
    ))
}

pub fn index_sessions(
    conn: &Connection,
    roots: &SessionSourceRoots,
    req: IndexSessionsRequest,
) -> WpResult<IndexSessionsResponse> {
    let client_filter: Option<HashSet<ClientSource>> = req.clients.map(|v| v.into_iter().collect());
    let should_scan =
        |c: ClientSource| -> bool { client_filter.as_ref().is_none_or(|set| set.contains(&c)) };

    let existing_map = load_existing_sessions_map(conn)?;
    let mut sink = SessionFlushSink::new(conn, req.max_upgrade_files);

    if should_scan(ClientSource::Codex) {
        if let Some(ref codex_home) = roots.codex_home {
            collect_codex_sessions(codex_home, &existing_map, &mut sink)?;
        }
    }

    if should_scan(ClientSource::Cindy) {
        for cindy_home in &roots.cindy_homes {
            collect_cindy_sessions(cindy_home, &existing_map, &mut sink)?;
        }
    }

    if should_scan(ClientSource::Antigravity) {
        let mut seen_ag_db_ids = HashSet::new();
        if let Some(ref ag_root) = roots.antigravity_root {
            collect_antigravity_sessions(ag_root, &existing_map, &mut sink, &mut seen_ag_db_ids)?;
        }
        for extra_ag in &roots.antigravity_extra_roots {
            collect_antigravity_sessions(extra_ag, &existing_map, &mut sink, &mut seen_ag_db_ids)?;
        }
    }

    if should_scan(ClientSource::Claude) {
        if let Some(ref claude_root) = roots.claude_root {
            collect_claude_sessions(claude_root, &existing_map, &mut sink)?;
        }
    }

    if should_scan(ClientSource::T3) {
        let mut seen_t3_thread_ids = HashSet::new();
        for t3_dir in &roots.t3_userdata_dirs {
            collect_t3_sessions(t3_dir, &existing_map, &mut sink, &mut seen_t3_thread_ids)?;
        }
    }

    if !roots.custom_session_dirs.is_empty() {
        let scan_custom_all = client_filter.is_none();
        for (client_id, dir) in &roots.custom_session_dirs {
            let allowed = scan_custom_all
                || ClientSource::from_db_str(client_id)
                    .map(&should_scan)
                    .unwrap_or_else(|| should_scan(ClientSource::Manual));
            if allowed {
                collect_custom_client_sessions(client_id, dir, &existing_map, &mut sink)?;
            }
        }
    }

    sink.flush()?;

    Ok(IndexSessionsResponse {
        indexed_files: sink.indexed_files,
        indexed_messages: sink.indexed_messages,
        skipped_unchanged: sink.skipped_unchanged,
    })
}

fn sessions_need_reindex(conn: &Connection) -> WpResult<bool> {
    let stale_version: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sessions WHERE parser_version < ?1)",
        [CURRENT_SESSION_PARSER_VERSION],
        |r| r.get(0),
    )?;
    if stale_version {
        return Ok(true);
    }
    let polluted: bool = conn.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM sessions
            WHERE lower(ltrim(title)) LIKE '# agents.md instructions%'
               OR lower(ltrim(preview)) LIKE '# agents.md instructions%'
               OR lower(ltrim(preview)) LIKE '<instructions>%'
               OR lower(ltrim(preview)) LIKE '<environment_context>%'
               OR lower(ltrim(preview)) LIKE '<system-reminder>%'
               OR lower(ltrim(preview)) LIKE '<system_reminder>%'
               OR lower(ltrim(preview)) LIKE '<user_instructions>%'
        )",
        [],
        |r| r.get(0),
    )?;
    Ok(polluted)
}

pub fn list_recent_sessions(
    conn: &Connection,
    client: Option<ClientSource>,
    limit: Option<usize>,
) -> WpResult<SessionSearchResponse> {
    let limit_val = limit.unwrap_or(40).clamp(1, 200) as i64;
    let client_str = client.map(|c| c.as_str().to_string());

    let total: usize = if let Some(ref cs) = client_str {
        conn.query_row(
            "SELECT COUNT(*) FROM sessions WHERE client = ?1",
            [cs],
            |r| r.get::<_, i64>(0),
        )? as usize
    } else {
        conn.query_row(
            "SELECT COUNT(*) FROM sessions WHERE client != 'cindy'",
            [],
            |r| r.get::<_, i64>(0),
        )? as usize
    };

    if total == 0 {
        return Ok(SessionSearchResponse {
            hits: Vec::new(),
            total: 0,
            needs_reindex: false,
        });
    }

    let (sql, params_vec): (&str, Vec<rusqlite::types::Value>) = if let Some(cs) = client_str {
        (
            "SELECT s.id, s.client, s.external_session_id, s.title, s.workspace_path,
                    s.session_updated_at, s.source_path, s.preview,
                    CASE
                        WHEN s.parser_version < ?3
                          OR trim(s.preview) = ''
                          OR ltrim(s.preview) LIKE '<%'
                          OR lower(ltrim(s.preview)) LIKE '# agents.md%'
                          OR ltrim(s.title) LIKE '<%'
                          OR lower(ltrim(s.title)) LIKE '# agents.md%'
                        THEN substr(s.body_text, 1, 65536)
                        ELSE ''
                    END,
                    s.parser_version
             FROM sessions s
             WHERE s.client = ?1
             ORDER BY COALESCE(s.session_updated_at, s.indexed_at) DESC
             LIMIT ?2",
            vec![
                cs.into(),
                limit_val.into(),
                CURRENT_SESSION_PARSER_VERSION.into(),
            ],
        )
    } else {
        (
            "SELECT s.id, s.client, s.external_session_id, s.title, s.workspace_path,
                    s.session_updated_at, s.source_path, s.preview,
                    CASE
                        WHEN s.parser_version < ?2
                          OR trim(s.preview) = ''
                          OR ltrim(s.preview) LIKE '<%'
                          OR lower(ltrim(s.preview)) LIKE '# agents.md%'
                          OR ltrim(s.title) LIKE '<%'
                          OR lower(ltrim(s.title)) LIKE '# agents.md%'
                        THEN substr(s.body_text, 1, 65536)
                        ELSE ''
                    END,
                    s.parser_version
             FROM sessions s
             WHERE s.client != 'cindy'
             ORDER BY COALESCE(s.session_updated_at, s.indexed_at) DESC
             LIMIT ?1",
            vec![limit_val.into(), CURRENT_SESSION_PARSER_VERSION.into()],
        )
    };

    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(params_vec), |r| {
        let client_raw: String = r.get(1)?;
        let ext_id: String = r.get(2)?;
        let raw_title: String = r.get(3)?;
        let raw_preview: String = r.get(7)?;
        let body_text: String = r.get(8)?;
        let parser_version: i64 = r.get(9)?;
        let (title, preview, clean_body) = sanitize_stale_session_fields(
            parser_version,
            &raw_title,
            &raw_preview,
            &body_text,
            &ext_id,
        );
        let snippet = if !preview.trim().is_empty() {
            truncate_chars(&preview, 260)
        } else if !clean_body.trim().is_empty() {
            truncate_chars(&collapse_whitespace(&clean_body), 260)
        } else {
            title.clone()
        };
        Ok(SessionHitDto {
            id: r.get(0)?,
            client_source: ClientSource::from_db_str(&client_raw).unwrap_or(ClientSource::Manual),
            external_session_id: Some(ext_id.clone()),
            session_id: ext_id,
            title,
            project_path: r.get(4)?,
            timestamp: r.get(5)?,
            source_path: r.get(6)?,
            snippet,
        })
    })?;

    let mut hits = Vec::new();
    for row in rows {
        hits.push(row?);
    }
    let needs_reindex = sessions_need_reindex(conn)?;
    Ok(SessionSearchResponse {
        hits,
        total,
        needs_reindex,
    })
}

pub fn search_sessions(
    conn: &Connection,
    query: SessionSearchQuery,
) -> WpResult<SessionSearchResponse> {
    let trimmed = query.q.trim();
    if trimmed == "*" {
        return list_recent_sessions(conn, query.client, query.limit);
    }
    if trimmed.is_empty() {
        return Ok(SessionSearchResponse {
            hits: Vec::new(),
            total: 0,
            needs_reindex: sessions_need_reindex(conn).unwrap_or(false),
        });
    }

    let limit = query.limit.unwrap_or(20).clamp(1, 100);
    let client_str = query.client.map(|c| c.as_str().to_string());

    let (sql, sql_params): (String, Vec<rusqlite::types::Value>) = match build_bilingual_search_plan(
        trimmed,
    ) {
        SearchQueryMode::Empty => {
            return Ok(SessionSearchResponse {
                hits: Vec::new(),
                total: 0,
                needs_reindex: sessions_need_reindex(conn).unwrap_or(false),
            })
        }
        SearchQueryMode::Fts(expr) => {
            let mut params_vec: Vec<rusqlite::types::Value> = vec![expr.into()];
            let client_clause = if let Some(ref c) = client_str {
                params_vec.push(c.clone().into());
                "AND s.client = ?2"
            } else {
                "AND s.client != 'cindy'"
            };
            params_vec.push((limit as i64).into());
            let limit_idx = params_vec.len();
            params_vec.push(CURRENT_SESSION_PARSER_VERSION.into());
            let ver_idx = params_vec.len();
            (
                    format!(
                        "SELECT s.id, s.client, s.external_session_id, s.title, s.workspace_path,
                                s.session_updated_at, s.source_path, s.preview,
                                CASE
                                    WHEN s.parser_version < ?{ver_idx}
                                      OR trim(s.preview) = ''
                                      OR ltrim(s.preview) LIKE '<%'
                                      OR lower(ltrim(s.preview)) LIKE '# agents.md%'
                                      OR ltrim(s.title) LIKE '<%'
                                      OR lower(ltrim(s.title)) LIKE '# agents.md%'
                                    THEN substr(s.body_text, 1, 65536)
                                    ELSE ''
                                END,
                                s.parser_version
                         FROM sessions s
                         WHERE s.rowid IN (SELECT rowid FROM sessions_fts WHERE sessions_fts MATCH ?1)
                           {client_clause}
                         ORDER BY COALESCE(s.session_updated_at, s.indexed_at) DESC
                         LIMIT ?{limit_idx}"
                    ),
                    params_vec,
                )
        }
        SearchQueryMode::Like(patterns) => {
            let mut clauses = Vec::new();
            let mut params_vec: Vec<rusqlite::types::Value> =
                vec![CURRENT_SESSION_PARSER_VERSION.into()];
            for pat in patterns {
                clauses.push(
                        "(s.title LIKE ? ESCAPE '\\' OR COALESCE(s.workspace_path, '') LIKE ? ESCAPE '\\' OR s.preview LIKE ? ESCAPE '\\' OR s.body_text LIKE ? ESCAPE '\\')"
                            .to_string(),
                    );
                params_vec.push(pat.clone().into());
                params_vec.push(pat.clone().into());
                params_vec.push(pat.clone().into());
                params_vec.push(pat.into());
            }
            if let Some(ref c) = client_str {
                clauses.push("s.client = ?".to_string());
                params_vec.push(c.clone().into());
            } else {
                clauses.push("s.client != 'cindy'".to_string());
            }
            params_vec.push((limit as i64).into());
            (
                format!(
                    "SELECT s.id, s.client, s.external_session_id, s.title, s.workspace_path,
                                s.session_updated_at, s.source_path, s.preview,
                                CASE
                                    WHEN s.parser_version < ?
                                      OR trim(s.preview) = ''
                                      OR ltrim(s.preview) LIKE '<%'
                                      OR lower(ltrim(s.preview)) LIKE '# agents.md%'
                                      OR ltrim(s.title) LIKE '<%'
                                      OR lower(ltrim(s.title)) LIKE '# agents.md%'
                                    THEN substr(s.body_text, 1, 65536)
                                    ELSE ''
                                END,
                                s.parser_version
                         FROM sessions s
                         WHERE {}
                         ORDER BY COALESCE(s.session_updated_at, s.indexed_at) DESC
                         LIMIT ?",
                    clauses.join(" AND ")
                ),
                params_vec,
            )
        }
    };

    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(sql_params), |r| {
        let client_raw: String = r.get(1)?;
        let ext_id: String = r.get(2)?;
        let raw_title: String = r.get(3)?;
        let raw_preview: String = r.get(7)?;
        let body_text: String = r.get(8)?;
        let parser_version: i64 = r.get(9)?;
        let (title, preview, clean_body) = sanitize_stale_session_fields(
            parser_version,
            &raw_title,
            &raw_preview,
            &body_text,
            &ext_id,
        );
        let snippet = if !preview.trim().is_empty() {
            truncate_chars(&preview, 220)
        } else if !clean_body.trim().is_empty() {
            truncate_chars(&collapse_whitespace(&clean_body), 220)
        } else {
            title.clone()
        };
        Ok(SessionHitDto {
            id: r.get(0)?,
            client_source: ClientSource::from_db_str(&client_raw).unwrap_or(ClientSource::Manual),
            external_session_id: Some(ext_id.clone()),
            session_id: ext_id,
            title,
            project_path: r.get(4)?,
            timestamp: r.get(5)?,
            source_path: r.get(6)?,
            snippet,
        })
    })?;

    let mut hits = Vec::new();
    for row in rows {
        hits.push(row?);
    }
    let total = hits.len();
    let needs_reindex = sessions_need_reindex(conn)?;
    Ok(SessionSearchResponse {
        hits,
        total,
        needs_reindex,
    })
}

fn load_existing_sessions_map(conn: &Connection) -> WpResult<HashMap<String, ExistingSessionMeta>> {
    let mut map = HashMap::new();
    let mut stmt = conn.prepare(
        "SELECT source_path, external_session_id, source_mtime, source_size, source_sha256,
                title, preview, parser_version, session_updated_at, message_count
         FROM sessions",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            ExistingSessionMeta {
                external_session_id: r.get(1)?,
                source_mtime: r.get(2)?,
                source_size: r.get(3)?,
                source_sha256: r.get(4)?,
                title: r.get(5)?,
                preview: r.get(6)?,
                parser_version: r.get(7)?,
                session_updated_at: r.get(8)?,
                message_count: r.get(9)?,
            },
        ))
    })?;
    for row in rows {
        let (path, meta) = row?;
        map.insert(path, meta);
    }
    Ok(map)
}

fn now_epoch_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn metadata_mtime_and_size(meta: &std::fs::Metadata) -> (i64, i64) {
    let size = meta.len() as i64;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    (mtime, size)
}

fn file_mtime_and_size(path: &Path) -> WpResult<(i64, i64)> {
    let meta = std::fs::metadata(path)?;
    Ok(metadata_mtime_and_size(&meta))
}

fn entry_mtime_and_size(entry: &walkdir::DirEntry) -> WpResult<(i64, i64)> {
    if let Ok(meta) = entry.metadata() {
        return Ok(metadata_mtime_and_size(&meta));
    }
    file_mtime_and_size(entry.path())
}

fn sqlite_db_effective_mtime_size(db_path: &Path) -> WpResult<(i64, i64)> {
    let (db_mtime, db_size) = file_mtime_and_size(db_path)?;
    let wal_path = PathBuf::from(format!("{}-wal", db_path.display()));
    if let Ok((wal_mtime, wal_size)) = file_mtime_and_size(&wal_path) {
        if wal_size > 0 {
            return Ok((db_mtime.max(wal_mtime), db_size.saturating_add(wal_size)));
        }
    }
    Ok((db_mtime, db_size))
}

fn file_sha256(path: &Path) -> WpResult<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

// --- Injected system instruction splitter & stale-cache helpers ---

const INJECTED_TAG_KINDS: &[(&str, &str)] = &[
    ("instructions", "instructions"),
    ("environment_context", "environment_context"),
    ("user_instructions", "user_instructions"),
    ("system-reminder", "system_reminder"),
    ("system_reminder", "system_reminder"),
    ("local-command-caveat", "system_reminder"),
    ("permissions instructions", "permissions_instructions"),
    ("collaboration_mode", "collaboration_mode"),
    ("skills_instructions", "skills_instructions"),
    ("app-context", "app_context"),
    ("codex_apps_client_time_context", "time_context"),
    ("plugins_instructions", "plugins_instructions"),
    ("recommended_plugins", "plugins_instructions"),
    ("tools", "tools_context"),
    ("multi_agent_mode", "multi_agent_context"),
    ("multi_agent_role", "multi_agent_context"),
    ("heartbeat_instructions", "heartbeat"),
    ("heartbeat", "heartbeat"),
    ("model_switch", "model_switch"),
    ("turn_aborted", "turn_aborted"),
];

fn starts_with_ci(s: &str, prefix: &str) -> bool {
    s.as_bytes()
        .get(..prefix.len())
        .is_some_and(|b| b.eq_ignore_ascii_case(prefix.as_bytes()))
}

fn ends_with_ci(s: &str, suffix: &str) -> bool {
    let sb = s.as_bytes();
    let pb = suffix.as_bytes();
    sb.len() >= pb.len() && sb[sb.len() - pb.len()..].eq_ignore_ascii_case(pb)
}

fn is_tag_delim(b: u8) -> bool {
    b == b'>' || b.is_ascii_whitespace()
}

fn find_open_tag_ci(haystack: &str, tag: &str, start: usize) -> Option<(usize, usize)> {
    let hb = haystack.as_bytes();
    let tb = tag.as_bytes();
    let mut pos = start;
    while pos + 1 + tb.len() < hb.len() {
        let rel = hb[pos..].iter().position(|&b| b == b'<')?;
        let abs = pos + rel;
        let after = abs + 1 + tb.len();
        if after < hb.len()
            && hb[abs + 1..after].eq_ignore_ascii_case(tb)
            && is_tag_delim(hb[after])
        {
            if let Some(gt_rel) = hb[after..].iter().position(|&b| b == b'>') {
                return Some((abs, after + gt_rel + 1));
            }
            return None;
        }
        pos = abs + 1;
    }
    None
}

fn find_matching_closing_tag(haystack: &str, tag: &str, open_end: usize) -> Option<usize> {
    let hb = haystack.as_bytes();
    let tb = tag.as_bytes();
    let mut pos = open_end;
    let mut depth = 1usize;
    while pos < hb.len() {
        let rel = hb[pos..].iter().position(|&b| b == b'<')?;
        let abs = pos + rel;
        // Check closing </tag>
        if abs + 2 + tb.len() < hb.len()
            && hb[abs + 1] == b'/'
            && hb[abs + 2..abs + 2 + tb.len()].eq_ignore_ascii_case(tb)
            && hb[abs + 2 + tb.len()] == b'>'
        {
            depth -= 1;
            let end = abs + 3 + tb.len();
            if depth == 0 {
                return Some(end);
            }
            pos = end;
            continue;
        }
        // Check nested opening <tag...>
        if abs + 1 + tb.len() < hb.len()
            && hb[abs + 1..abs + 1 + tb.len()].eq_ignore_ascii_case(tb)
            && is_tag_delim(hb[abs + 1 + tb.len()])
        {
            depth += 1;
            pos = abs + 1 + tb.len();
            continue;
        }
        pos = abs + 1;
    }
    None
}

fn match_leading_tag(rest: &str) -> Option<(&'static str, &'static str, usize)> {
    if !rest.starts_with('<') {
        return None;
    }
    let rb = rest.as_bytes();
    for &(tag, kind) in INJECTED_TAG_KINDS {
        let tb = tag.as_bytes();
        if rb.len() > 1 + tb.len()
            && rb[1..1 + tb.len()].eq_ignore_ascii_case(tb)
            && is_tag_delim(rb[1 + tb.len()])
        {
            let open_end = rb[1 + tb.len()..]
                .iter()
                .position(|&b| b == b'>')
                .map(|p| 1 + tb.len() + p + 1)?;
            return Some((tag, kind, open_end));
        }
    }
    None
}

pub(crate) fn split_injected_instructions(
    raw: &str,
) -> (Vec<SessionInjectedInstructionDto>, String) {
    let mut blocks = Vec::new();
    let mut rest = raw.trim_start();

    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }

        if starts_with_ci(rest, "# AGENTS.md instructions") {
            if let Some((_, open_end)) = find_open_tag_ci(rest, "instructions", 0) {
                if let Some(close_end) = find_matching_closing_tag(rest, "instructions", open_end) {
                    let block = rest[..close_end].trim();
                    if !block.is_empty() {
                        blocks.push(SessionInjectedInstructionDto {
                            kind: "agents_instructions".to_string(),
                            content: block.to_string(),
                        });
                    }
                    rest = &rest[close_end..];
                    continue;
                }
                let block = rest.trim();
                if !block.is_empty() {
                    blocks.push(SessionInjectedInstructionDto {
                        kind: "agents_instructions".to_string(),
                        content: block.to_string(),
                    });
                }
                rest = "";
                break;
            }
            break;
        }

        if let Some((tag, kind, open_end)) = match_leading_tag(rest) {
            if let Some(close_end) = find_matching_closing_tag(rest, tag, open_end) {
                let block = rest[..close_end].trim();
                if !block.is_empty() {
                    blocks.push(SessionInjectedInstructionDto {
                        kind: kind.to_string(),
                        content: block.to_string(),
                    });
                }
                rest = &rest[close_end..];
                continue;
            }
            let block = rest.trim();
            if !block.is_empty() {
                blocks.push(SessionInjectedInstructionDto {
                    kind: kind.to_string(),
                    content: block.to_string(),
                });
            }
            rest = "";
            break;
        }

        break;
    }

    // Strip any trailing standalone injected blocks at line boundaries
    let mut rest_trimmed = rest.trim();
    let mut trailing_blocks = Vec::new();
    loop {
        if rest_trimmed.is_empty() {
            break;
        }
        let mut stripped_one = false;
        for &(tag, kind) in INJECTED_TAG_KINDS {
            let close_pat = format!("</{tag}>");
            if ends_with_ci(rest_trimmed, &close_pat) {
                let mut search_from = 0usize;
                let mut matched_start: Option<usize> = None;
                while let Some((open_pos, open_end)) =
                    find_open_tag_ci(rest_trimmed, tag, search_from)
                {
                    let at_line_start = open_pos == 0
                        || rest_trimmed[..open_pos]
                            .trim_end_matches([' ', '\t'])
                            .ends_with('\n');
                    if at_line_start
                        && find_matching_closing_tag(rest_trimmed, tag, open_end)
                            == Some(rest_trimmed.len())
                    {
                        matched_start = Some(open_pos);
                        break;
                    }
                    search_from = open_end;
                }
                if let Some(start) = matched_start {
                    let block = rest_trimmed[start..].trim();
                    if !block.is_empty() {
                        trailing_blocks.push(SessionInjectedInstructionDto {
                            kind: kind.to_string(),
                            content: block.to_string(),
                        });
                    }
                    rest_trimmed = rest_trimmed[..start].trim();
                    stripped_one = true;
                    break;
                }
            }
        }
        if !stripped_one {
            break;
        }
    }
    trailing_blocks.reverse();
    blocks.extend(trailing_blocks);

    (blocks, rest_trimmed.to_string())
}

pub(crate) fn has_injected_prefix(raw: &str) -> bool {
    let trimmed = raw.trim_start();
    if trimmed.is_empty() {
        return false;
    }
    if starts_with_ci(trimmed, "# AGENTS.md instructions") {
        return find_open_tag_ci(trimmed, "instructions", 0).is_some();
    }
    match_leading_tag(trimmed).is_some()
}

fn sanitize_stale_session_fields(
    parser_version: i64,
    raw_title: &str,
    raw_preview: &str,
    raw_body: &str,
    fallback_id: &str,
) -> (String, String, String) {
    let preview_has_injected = has_injected_prefix(raw_preview);
    let needs_clean = parser_version < CURRENT_SESSION_PARSER_VERSION
        || has_injected_prefix(raw_title)
        || preview_has_injected;
    if !needs_clean {
        return (
            raw_title.to_string(),
            raw_preview.to_string(),
            raw_body.to_string(),
        );
    }

    let (_, clean_body) = split_injected_instructions(raw_body);
    let (_, clean_prev) = split_injected_instructions(raw_preview);
    let (_, mut clean_title) = split_injected_instructions(raw_title);
    if preview_has_injected
        && starts_with_ci(raw_title.trim(), "# AGENTS.md instructions")
        && find_open_tag_ci(raw_title, "instructions", 0).is_none()
    {
        clean_title.clear();
    }

    let effective_preview = if !clean_prev.trim().is_empty() {
        clean_prev
    } else if !clean_body.trim().is_empty() {
        clean_body.clone()
    } else {
        String::new()
    };

    let effective_title = if !clean_title.trim().is_empty() {
        clean_title
    } else if !effective_preview.trim().is_empty() {
        derive_single_line_title(&effective_preview, fallback_id)
    } else {
        fallback_id.to_string()
    };

    (effective_title, effective_preview, clean_body)
}

fn is_existing_session_fresh(existing: &ExistingSessionMeta, sha256: &str) -> bool {
    existing.parser_version >= CURRENT_SESSION_PARSER_VERSION
        && existing.source_sha256 == sha256
        && !has_injected_prefix(&existing.title)
        && !has_injected_prefix(&existing.preview)
}

/// Fast-path freshness check using filesystem metadata (`mtime + size`) plus parser version.
/// Files modified within the last 2 seconds fall through to SHA-256 verification so same-second
/// equal-size writes are never missed.
fn is_existing_session_meta_fresh(
    existing: &ExistingSessionMeta,
    mtime: i64,
    size: i64,
    now_secs: i64,
) -> bool {
    existing.parser_version >= CURRENT_SESSION_PARSER_VERSION
        && existing.source_mtime == mtime
        && existing.source_size == size
        && existing.source_size > 0
        && (now_secs - mtime).abs() >= 2
        && !has_injected_prefix(&existing.title)
        && !has_injected_prefix(&existing.preview)
}

/// True when an existing row only needs a parser_version backfill (source mtime+size and title unchanged).
fn is_pure_version_upgrade(
    existing: Option<&ExistingSessionMeta>,
    mtime: i64,
    size: i64,
    title_changed: bool,
) -> bool {
    let Some(ex) = existing else {
        return false;
    };
    ex.parser_version < CURRENT_SESSION_PARSER_VERSION
        && ex.source_mtime == mtime
        && ex.source_size == size
        && !title_changed
}

/// Only run an upfront `file_sha256` read when an existing up-to-date row could still be skipped
/// (e.g. mtime within the 2s freshness guard or equal-size touch). Brand-new files, version upgrades,
/// size changes, polluted titles/previews, or title changes always parse in one pass with `HashingReader`.
fn needs_upfront_sha256_check(
    existing: Option<&ExistingSessionMeta>,
    size: i64,
    title_changed: bool,
) -> bool {
    let Some(ex) = existing else {
        return false;
    };
    ex.parser_version >= CURRENT_SESSION_PARSER_VERSION
        && ex.source_size == size
        && !title_changed
        && !has_injected_prefix(&ex.title)
        && !has_injected_prefix(&ex.preview)
}

// --- Codex & Cindy rollout parser ---

#[derive(Debug, Default)]
struct CodexIndexEntry {
    thread_name: Option<String>,
    updated_at: Option<String>,
}

fn load_codex_session_index(codex_home: &Path) -> HashMap<String, CodexIndexEntry> {
    let mut map = HashMap::new();
    let idx_path = codex_home.join("session_index.jsonl");
    let Ok(file) = File::open(&idx_path) else {
        return map;
    };
    let mut reader = BufReader::new(file);
    loop {
        match read_bounded_line(&mut reader, MAX_LINE_BYTES) {
            Ok(BoundedLine::Eof) => break,
            Ok(BoundedLine::Oversized) => continue,
            Ok(BoundedLine::Line(line)) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
                    if let Some(id) = val.get("id").and_then(Value::as_str) {
                        let thread_name = val
                            .get("thread_name")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                        let updated_at = val
                            .get("updated_at")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                        map.insert(
                            id.to_string(),
                            CodexIndexEntry {
                                thread_name,
                                updated_at,
                            },
                        );
                    }
                }
            }
            Err(_) => break,
        }
    }
    map
}

#[derive(Debug, Default)]
struct RolloutParseState {
    external_session_id: Option<String>,
    workspace_path: Option<String>,
    session_updated_at: Option<String>,
    git_branch: Option<String>,
    models: BTreeMap<String, u64>,
    skills: BTreeSet<String>,
    token_total: u64,
    primary_messages: i64,
    primary_body: String,
    first_user_text: Option<String>,
    first_any_text: Option<String>,
    fallback_messages: i64,
    fallback_body: String,
    fallback_first_user: Option<String>,
    fallback_first_any: Option<String>,
}

fn normalize_model_label(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 120 || trimmed.eq_ignore_ascii_case("unknown") {
        return None;
    }
    Some(trimmed.to_string())
}

fn pick_primary_model(models: &BTreeMap<String, u64>) -> Option<String> {
    models
        .iter()
        .max_by(|(ka, va), (kb, vb)| va.cmp(vb).then_with(|| kb.cmp(ka)))
        .map(|(k, _)| k.clone())
}

fn derive_active_hour(ts_opt: Option<&str>, mtime: i64) -> Option<i64> {
    let dt = ts_opt
        .and_then(crate::project_discovery::parse_flexible_timestamp)
        .or_else(|| {
            (mtime > 0)
                .then(|| Utc.timestamp_opt(mtime, 0).single())
                .flatten()
        })?;
    Some(i64::from(dt.with_timezone(&Local).hour()))
}

fn estimate_tokens_from_body(body: &str, measured: u64) -> i64 {
    if measured > 0 {
        return measured.min(i64::MAX as u64) as i64;
    }
    let chars = body.chars().count() as u64;
    chars.div_ceil(3).min(i64::MAX as u64) as i64
}

fn collect_skill_slugs_from_text(text: &str, out: &mut BTreeSet<String>) {
    let lower = text.replace('\\', "/");
    let mut rest = lower.as_str();
    while let Some(pos) = rest.find("skills/") {
        let after = &rest[pos + "skills/".len()..];
        let seg_end = after
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
            .unwrap_or(after.len());
        let candidate = &after[..seg_end];
        if candidate.len() >= 2
            && candidate.len() <= 64
            && !matches!(
                candidate,
                "skill" | "skills" | "system" | "default" | "index" | "readme"
            )
            && candidate.chars().any(|c| c.is_ascii_alphabetic())
        {
            out.insert(candidate.to_ascii_lowercase());
        }
        rest = &after[seg_end..];
    }

    // Also detect Codex `$skill-slug` invocations (strict kebab-case with >= 1 hyphen).
    for (idx, _) in lower.match_indices('$') {
        let prev_ok = lower[..idx]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_');
        if !prev_ok {
            continue;
        }
        let after = &lower[idx + 1..];
        let seg_end = after
            .find(|c: char| !c.is_ascii_lowercase() && !c.is_ascii_digit() && c != '-')
            .unwrap_or(after.len());
        let next_ok = after[seg_end..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_');
        let tok = &after[..seg_end];
        if next_ok
            && tok.len() >= 3
            && tok.len() <= 64
            && tok.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
            && tok.contains('-')
            && !tok.ends_with('-')
            && !tok.contains("--")
        {
            out.insert(tok.to_string());
        }
    }
}

fn extract_session_snippets(body: &str) -> Vec<(String, String, String)> {
    let mut out: Vec<(String, String, String)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut in_fence = false;
    let mut cur_lang = String::new();
    let mut cur_lines: Vec<&str> = Vec::new();

    for line in body.lines() {
        let trimmed = line.trim();
        if let Some(fence_rest) = trimmed.strip_prefix("```") {
            if !in_fence {
                in_fence = true;
                cur_lang = fence_rest
                    .split_whitespace()
                    .next()
                    .unwrap_or("text")
                    .trim()
                    .to_ascii_lowercase();
                if cur_lang.is_empty() || cur_lang.len() > 24 {
                    cur_lang = "text".to_string();
                }
                cur_lines.clear();
            } else {
                in_fence = false;
                let joined = cur_lines.join("\n").trim().to_string();
                if joined.chars().count() >= 12 {
                    let snippet = truncate_chars(&joined, MAX_SNIPPET_CHARS);
                    if seen.insert(snippet.clone()) {
                        let kind = if matches!(
                            cur_lang.as_str(),
                            "sh" | "bash"
                                | "zsh"
                                | "shell"
                                | "powershell"
                                | "pwsh"
                                | "ps1"
                                | "cmd"
                                | "console"
                        ) {
                            "command".to_string()
                        } else {
                            "code".to_string()
                        };
                        out.push((cur_lang.clone(), kind, snippet));
                        if out.len() >= MAX_SNIPPETS_PER_SESSION {
                            break;
                        }
                    }
                }
                cur_lines.clear();
            }
            continue;
        }
        if in_fence && cur_lines.len() < 40 {
            cur_lines.push(line);
        }
    }

    out
}

fn append_bounded_body(dst: &mut String, text: &str) {
    if dst.len() >= MAX_BODY_BYTES {
        return;
    }
    let clean = text.trim();
    if clean.is_empty() {
        return;
    }
    if !dst.is_empty() {
        if dst.len() + 1 >= MAX_BODY_BYTES {
            return;
        }
        dst.push('\n');
    }
    let remaining = MAX_BODY_BYTES - dst.len();
    let slice = truncate_utf8_bytes(clean, remaining);
    dst.push_str(slice);
}

pub(crate) fn extract_rollout_content_parts(content: &Value) -> Vec<String> {
    match content {
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Vec::new()
            } else {
                vec![trimmed.to_string()]
            }
        }
        Value::Array(items) => {
            let mut parts = Vec::new();
            for item in items {
                let item_type = item.get("type").and_then(Value::as_str);
                if matches!(
                    item_type,
                    Some("input_text" | "output_text" | "text") | None
                ) {
                    if let Some(t) = item.get("text").and_then(Value::as_str) {
                        let trimmed = t.trim();
                        if !trimmed.is_empty() {
                            parts.push(trimmed.to_string());
                        }
                    }
                }
            }
            parts
        }
        _ => Vec::new(),
    }
}

fn clean_rollout_content_text(content: &Value) -> String {
    let mut cleaned = Vec::new();
    for part in extract_rollout_content_parts(content) {
        let (_, clean_part) = split_injected_instructions(&part);
        if !clean_part.is_empty() {
            cleaned.push(clean_part);
        }
    }
    cleaned.join("\n")
}

fn parse_rollout_reader<R: BufRead>(reader: &mut R, state: &mut RolloutParseState) {
    loop {
        match read_bounded_line(reader, MAX_LINE_BYTES) {
            Ok(BoundedLine::Eof) => break,
            Ok(BoundedLine::Oversized) => continue,
            Ok(BoundedLine::Line(line)) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
                    continue;
                };

                if let Some(ts) = val.get("timestamp").and_then(Value::as_str) {
                    if !ts.trim().is_empty() {
                        state.session_updated_at = Some(ts.trim().to_string());
                    }
                }

                let record_type = val.get("type").and_then(Value::as_str).unwrap_or("");
                let payload = val.get("payload").unwrap_or(&Value::Null);

                match record_type {
                    "session_meta" => {
                        if state.external_session_id.is_none() {
                            state.external_session_id = payload
                                .get("id")
                                .or_else(|| payload.get("session_id"))
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string);
                        }
                        if state.workspace_path.is_none() {
                            state.workspace_path = payload
                                .get("cwd")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string);
                        }
                        if state.session_updated_at.is_none() {
                            state.session_updated_at = payload
                                .get("timestamp")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string);
                        }
                        if state.git_branch.is_none() {
                            state.git_branch = payload
                                .pointer("/git/branch")
                                .or_else(|| payload.get("branch"))
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string);
                        }
                        if let Some(m) = payload
                            .get("model")
                            .or_else(|| payload.get("model_name"))
                            .and_then(Value::as_str)
                            .and_then(normalize_model_label)
                        {
                            *state.models.entry(m).or_insert(0) += 1;
                        }
                    }
                    "turn_context" => {
                        if state.workspace_path.is_none() {
                            state.workspace_path = payload
                                .get("cwd")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string);
                        }
                        if state.git_branch.is_none() {
                            state.git_branch = payload
                                .pointer("/git/branch")
                                .or_else(|| payload.get("branch"))
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string);
                        }
                        if let Some(m) = payload
                            .get("model")
                            .or_else(|| payload.get("model_name"))
                            .or_else(|| payload.pointer("/collaboration_mode/settings/model"))
                            .and_then(Value::as_str)
                            .and_then(normalize_model_label)
                        {
                            *state.models.entry(m).or_insert(0) += 1;
                        }
                    }
                    "response_item" => {
                        if let Some(m) = payload
                            .get("model")
                            .and_then(Value::as_str)
                            .and_then(normalize_model_label)
                        {
                            *state.models.entry(m).or_insert(0) += 1;
                        }
                        let role = payload.get("role").and_then(Value::as_str).unwrap_or("");
                        if role == "developer" || role == "system" {
                            if let Some(content) = payload.get("content") {
                                for part in extract_rollout_content_parts(content) {
                                    collect_skill_slugs_from_text(&part, &mut state.skills);
                                }
                            }
                            continue;
                        }
                        let text = payload
                            .get("content")
                            .map(clean_rollout_content_text)
                            .unwrap_or_default();
                        if text.is_empty() {
                            continue;
                        }
                        collect_skill_slugs_from_text(&text, &mut state.skills);
                        state.primary_messages += 1;
                        if role == "user" && state.first_user_text.is_none() {
                            state.first_user_text = Some(text.clone());
                        }
                        if state.first_any_text.is_none() {
                            state.first_any_text = Some(text.clone());
                        }
                        append_bounded_body(&mut state.primary_body, &text);
                    }
                    "event_msg" => {
                        let evt = payload.get("type").and_then(Value::as_str).unwrap_or("");
                        if evt == "token_count" {
                            if let Some(tot) = payload
                                .pointer("/info/total_token_usage/total_tokens")
                                .or_else(|| payload.pointer("/info/last_token_usage/total_tokens"))
                                .and_then(Value::as_u64)
                            {
                                state.token_total = state.token_total.max(tot);
                            }
                        }
                        if evt == "user_message" || evt == "agent_message" {
                            if let Some(msg) = payload
                                .get("message")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                            {
                                let (_, clean_msg) = split_injected_instructions(msg);
                                if clean_msg.is_empty() {
                                    continue;
                                }
                                state.fallback_messages += 1;
                                if evt == "user_message" && state.fallback_first_user.is_none() {
                                    state.fallback_first_user = Some(clean_msg.clone());
                                }
                                if state.fallback_first_any.is_none() {
                                    state.fallback_first_any = Some(clean_msg.clone());
                                }
                                append_bounded_body(&mut state.fallback_body, &clean_msg);
                            }
                        }
                    }
                    _ => {}
                }
            }
            Err(_) => break,
        }
    }
}

fn collect_codex_sessions(
    codex_home: &Path,
    existing_map: &HashMap<String, ExistingSessionMeta>,
    sink: &mut SessionFlushSink<'_>,
) -> WpResult<()> {
    let now_secs = now_epoch_secs();
    let index_map = load_codex_session_index(codex_home);
    let dirs = [
        codex_home.join("sessions"),
        codex_home.join("archived_sessions"),
    ];

    let mut candidates: Vec<CandidateFile> = Vec::new();
    for dir in &dirs {
        if !dir.is_dir() {
            continue;
        }
        for entry in WalkDir::new(dir).follow_links(false).into_iter().flatten() {
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();
            let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let is_zst = fname.ends_with(".jsonl.zst");
            let is_jsonl = !is_zst && fname.ends_with(".jsonl");
            if !is_zst && !is_jsonl {
                continue;
            }
            if let Ok((mtime, size)) = entry_mtime_and_size(&entry) {
                candidates.push(CandidateFile {
                    path: path.to_path_buf(),
                    mtime,
                    size,
                });
            }
        }
    }
    // Newest sessions first so active/recent threads are indexed and upgraded first.
    candidates.sort_by(|a, b| b.mtime.cmp(&a.mtime).then_with(|| a.path.cmp(&b.path)));

    for cand in candidates {
        let path = cand.path.as_path();
        let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let is_zst = fname.ends_with(".jsonl.zst");
        let source_path = strip_verbatim_prefix(path);
        let (mtime, size) = (cand.mtime, cand.size);

        let stem = fname
            .strip_suffix(".jsonl.zst")
            .or_else(|| fname.strip_suffix(".jsonl"))
            .unwrap_or(fname);
        let inferred_id = extract_uuid_suffix(stem);

        let codex_title_changed = |existing: &ExistingSessionMeta| -> bool {
            let lookup_id = if !existing.external_session_id.is_empty() {
                Some(existing.external_session_id.as_str())
            } else {
                inferred_id.as_deref()
            };
            lookup_id
                .and_then(|id| index_map.get(id))
                .and_then(|e| e.thread_name.as_deref())
                .is_some_and(|tn| truncate_chars(tn, MAX_TITLE_CHARS) != existing.title)
        };

        let existing = existing_map.get(&source_path);
        let title_changed = existing.is_some_and(codex_title_changed);

        if let Some(ex) = existing {
            if is_existing_session_meta_fresh(ex, mtime, size, now_secs) && !title_changed {
                sink.skipped_unchanged += 1;
                continue;
            }
        }

        if is_pure_version_upgrade(existing, mtime, size, title_changed)
            && !sink.try_consume_upgrade_budget()
        {
            sink.skipped_unchanged += 1;
            continue;
        }

        let precomputed_sha = if needs_upfront_sha256_check(existing, size, title_changed) {
            let sha = file_sha256(path)?;
            if existing.is_some_and(|e| is_existing_session_fresh(e, &sha) && !title_changed) {
                sink.skipped_unchanged += 1;
                continue;
            }
            Some(sha)
        } else {
            None
        };

        let mut state = RolloutParseState::default();
        let sha256 = if let Some(sha) = precomputed_sha {
            if is_zst {
                let file = File::open(path)?;
                let mut outer = BufReader::with_capacity(STREAM_BUF_CAPACITY, file);
                loop {
                    match outer.fill_buf() {
                        Ok([]) => break,
                        Ok(_) => {}
                        Err(_) => break,
                    }
                    let mut decoder = match ruzstd::decoding::StreamingDecoder::new(&mut outer) {
                        Ok(d) => d,
                        Err(_) => break,
                    };
                    let mut dec_reader = BufReader::new(&mut decoder);
                    parse_rollout_reader(&mut dec_reader, &mut state);
                }
            } else {
                let file = File::open(path)?;
                let mut reader = BufReader::with_capacity(STREAM_BUF_CAPACITY, file);
                parse_rollout_reader(&mut reader, &mut state);
            }
            sha
        } else if is_zst {
            let file = File::open(path)?;
            let hashing = HashingReader::new(file);
            let mut outer = BufReader::with_capacity(STREAM_BUF_CAPACITY, hashing);
            loop {
                match outer.fill_buf() {
                    Ok([]) => break,
                    Ok(_) => {}
                    Err(_) => break,
                }
                let mut decoder = match ruzstd::decoding::StreamingDecoder::new(&mut outer) {
                    Ok(d) => d,
                    Err(_) => break,
                };
                let mut dec_reader = BufReader::new(&mut decoder);
                parse_rollout_reader(&mut dec_reader, &mut state);
            }
            outer.into_inner().finish_hex()?
        } else {
            let file = File::open(path)?;
            let hashing = HashingReader::new(file);
            let mut reader = BufReader::with_capacity(STREAM_BUF_CAPACITY, hashing);
            parse_rollout_reader(&mut reader, &mut state);
            reader.into_inner().finish_hex()?
        };

        let ext_id = state
            .external_session_id
            .or(inferred_id)
            .unwrap_or_else(|| stem.to_string());

        let idx_entry = index_map.get(&ext_id);
        let (msg_count, body_text, first_user, first_any) = if state.primary_messages > 0 {
            (
                state.primary_messages,
                state.primary_body,
                state.first_user_text,
                state.first_any_text,
            )
        } else {
            (
                state.fallback_messages,
                state.fallback_body,
                state.fallback_first_user,
                state.fallback_first_any,
            )
        };

        let title = idx_entry
            .and_then(|e| e.thread_name.as_deref())
            .map(|s| truncate_chars(s, MAX_TITLE_CHARS))
            .or_else(|| {
                first_user
                    .as_deref()
                    .or(first_any.as_deref())
                    .map(|s| derive_single_line_title(s, stem))
            })
            .unwrap_or_else(|| stem.to_string());

        let preview_src = first_user
            .as_deref()
            .or(first_any.as_deref())
            .unwrap_or(&body_text);
        let preview = truncate_chars(&collapse_whitespace(preview_src), MAX_PREVIEW_CHARS);

        let updated_at = state
            .session_updated_at
            .as_deref()
            .and_then(crate::project_discovery::parse_flexible_timestamp)
            .map(|dt| dt.to_rfc3339())
            .or_else(|| {
                idx_entry
                    .and_then(|e| e.updated_at.as_deref())
                    .and_then(crate::project_discovery::parse_flexible_timestamp)
                    .map(|dt| dt.to_rfc3339())
            })
            .or_else(|| {
                crate::project_discovery::parse_rollout_filename_timestamp(fname)
                    .map(|dt| dt.to_rfc3339())
            })
            .or_else(|| {
                (mtime > 0)
                    .then(|| Utc.timestamp_opt(mtime, 0).single())
                    .flatten()
                    .map(|dt| dt.to_rfc3339())
            });

        let primary_model = pick_primary_model(&state.models);
        let active_hour = derive_active_hour(updated_at.as_deref(), mtime);
        let token_estimate = estimate_tokens_from_body(&body_text, state.token_total);
        sink.push(PendingSessionRecord {
            client_id: "codex".to_string(),
            external_session_id: ext_id,
            title,
            workspace_path: state.workspace_path,
            source_path,
            source_mtime: mtime,
            source_size: size,
            source_sha256: sha256,
            message_count: msg_count.max(1),
            preview,
            body_text,
            session_updated_at: updated_at,
            primary_model,
            models_map: state.models,
            skills_used: state.skills.into_iter().collect(),
            git_branch: state.git_branch,
            active_hour,
            token_estimate,
        })?;
    }
    Ok(())
}

fn collect_cindy_sessions(
    cindy_home: &Path,
    existing_map: &HashMap<String, ExistingSessionMeta>,
    sink: &mut SessionFlushSink<'_>,
) -> WpResult<()> {
    let now_secs = now_epoch_secs();
    let dirs = [
        cindy_home.join("sessions"),
        cindy_home.join("archived_sessions"),
    ];

    let mut candidates: Vec<CandidateFile> = Vec::new();
    for dir in &dirs {
        if !dir.is_dir() {
            continue;
        }
        for entry in WalkDir::new(dir).follow_links(false).into_iter().flatten() {
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();
            let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !fname.ends_with(".jsonl") {
                continue;
            }
            if let Ok((mtime, size)) = entry_mtime_and_size(&entry) {
                candidates.push(CandidateFile {
                    path: path.to_path_buf(),
                    mtime,
                    size,
                });
            }
        }
    }
    candidates.sort_by(|a, b| b.mtime.cmp(&a.mtime).then_with(|| a.path.cmp(&b.path)));

    for cand in candidates {
        let path = cand.path.as_path();
        let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };

        let source_path = strip_verbatim_prefix(path);
        let (mtime, size) = (cand.mtime, cand.size);
        let existing = existing_map.get(&source_path);
        if existing.is_some_and(|e| is_existing_session_meta_fresh(e, mtime, size, now_secs)) {
            sink.skipped_unchanged += 1;
            continue;
        }

        if is_pure_version_upgrade(existing, mtime, size, false)
            && !sink.try_consume_upgrade_budget()
        {
            sink.skipped_unchanged += 1;
            continue;
        }

        let precomputed_sha = if needs_upfront_sha256_check(existing, size, false) {
            let sha = file_sha256(path)?;
            if existing.is_some_and(|e| is_existing_session_fresh(e, &sha)) {
                sink.skipped_unchanged += 1;
                continue;
            }
            Some(sha)
        } else {
            None
        };

        let mut state = RolloutParseState::default();
        let sha256 = if let Some(sha) = precomputed_sha {
            let file = File::open(path)?;
            let mut reader = BufReader::with_capacity(STREAM_BUF_CAPACITY, file);
            parse_rollout_reader(&mut reader, &mut state);
            sha
        } else {
            let file = File::open(path)?;
            let hashing = HashingReader::new(file);
            let mut reader = BufReader::with_capacity(STREAM_BUF_CAPACITY, hashing);
            parse_rollout_reader(&mut reader, &mut state);
            reader.into_inner().finish_hex()?
        };

        let stem = fname.strip_suffix(".jsonl").unwrap_or(fname);
        let ext_id = state
            .external_session_id
            .or_else(|| extract_uuid_suffix(stem))
            .unwrap_or_else(|| stem.to_string());

        let (msg_count, body_text, first_user, first_any) = if state.primary_messages > 0 {
            (
                state.primary_messages,
                state.primary_body,
                state.first_user_text,
                state.first_any_text,
            )
        } else {
            (
                state.fallback_messages,
                state.fallback_body,
                state.fallback_first_user,
                state.fallback_first_any,
            )
        };

        let title = first_user
            .as_deref()
            .or(first_any.as_deref())
            .map(|s| derive_single_line_title(s, stem))
            .unwrap_or_else(|| stem.to_string());

        let preview_src = first_user
            .as_deref()
            .or(first_any.as_deref())
            .unwrap_or(&body_text);
        let preview = truncate_chars(&collapse_whitespace(preview_src), MAX_PREVIEW_CHARS);

        let primary_model = pick_primary_model(&state.models);
        let active_hour = derive_active_hour(state.session_updated_at.as_deref(), mtime);
        let token_estimate = estimate_tokens_from_body(&body_text, state.token_total);
        sink.push(PendingSessionRecord {
            client_id: "cindy".to_string(),
            external_session_id: ext_id,
            title,
            workspace_path: state.workspace_path,
            source_path,
            source_mtime: mtime,
            source_size: size,
            source_sha256: sha256,
            message_count: msg_count.max(1),
            preview,
            body_text,
            session_updated_at: state.session_updated_at,
            primary_model,
            models_map: state.models,
            skills_used: state.skills.into_iter().collect(),
            git_branch: state.git_branch,
            active_hour,
            token_estimate,
        })?;
    }
    Ok(())
}

// --- Antigravity parser (conversation_summaries.db ?mode=ro + brain/<uuid>/*.md) ---

pub(crate) fn open_sqlite_readonly(db_path: &Path) -> WpResult<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    if let Ok(conn) = Connection::open_with_flags(db_path, flags) {
        let _ = conn.busy_timeout(std::time::Duration::from_millis(250));
        let _ = conn.execute_batch(
            "PRAGMA query_only = ON; PRAGMA mmap_size = 0; PRAGMA cache_size = -4096; PRAGMA temp_store = FILE;",
        );
        // Probe readability; if WAL/locking prevents reading, fall through to immutable URI.
        if conn
            .query_row("SELECT 1 FROM sqlite_master LIMIT 1", [], |_| Ok(()))
            .is_ok()
            || conn
                .query_row("SELECT COUNT(*) FROM sqlite_master", [], |r| {
                    r.get::<_, i64>(0)
                })
                .is_ok()
        {
            return Ok(conn);
        }
    }
    let clean = strip_verbatim_prefix(db_path).replace('\\', "/");
    let escaped = percent_encode_uri_path(&clean);
    let uri = if clean.starts_with('/') {
        format!("file:{escaped}?mode=ro&immutable=1")
    } else {
        format!("file:///{escaped}?mode=ro&immutable=1")
    };
    let conn = Connection::open_with_flags(
        uri,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|err| {
        WpError::Database(format!(
            "failed read-only open '{}': {err}",
            db_path.display()
        ))
    })?;
    let _ = conn.execute_batch(
        "PRAGMA query_only = ON; PRAGMA mmap_size = 0; PRAGMA cache_size = -4096; PRAGMA temp_store = FILE;",
    );
    Ok(conn)
}

fn percent_encode_uri_path(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' | b':' => {
                out.push(*b as char)
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

fn percent_decode_utf8(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub(crate) fn decode_workspace_uris(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(trimmed) {
        for item in arr {
            if let Some(u) = item.as_str() {
                let decoded = decode_file_uri(u);
                if !decoded.is_empty() {
                    return Some(decoded);
                }
            }
        }
        return None;
    }
    let decoded = decode_file_uri(trimmed);
    if decoded.is_empty() {
        None
    } else {
        Some(decoded)
    }
}

pub(crate) fn decode_file_uri(uri: &str) -> String {
    let decoded = percent_decode_utf8(uri.trim());
    if let Some(rest) = decoded.strip_prefix("file:///") {
        let bytes = rest.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            rest.to_string()
        } else {
            format!("/{rest}")
        }
    } else if let Some(rest) = decoded.strip_prefix("file://") {
        rest.to_string()
    } else {
        decoded
    }
}

fn collect_antigravity_sessions(
    ag_root: &Path,
    existing_map: &HashMap<String, ExistingSessionMeta>,
    sink: &mut SessionFlushSink<'_>,
    seen_db_ext_ids: &mut HashSet<String>,
) -> WpResult<()> {
    let db_path = ag_root.join("conversation_summaries.db");
    if db_path.is_file() {
        collect_antigravity_db(&db_path, existing_map, sink, seen_db_ext_ids)?;
    }

    let brain_dir = ag_root.join("brain");
    if brain_dir.is_dir() {
        collect_antigravity_brain(&brain_dir, existing_map, sink)?;
    }

    Ok(())
}

fn collect_antigravity_db(
    db_path: &Path,
    existing_map: &HashMap<String, ExistingSessionMeta>,
    sink: &mut SessionFlushSink<'_>,
    seen_db_ext_ids: &mut HashSet<String>,
) -> WpResult<()> {
    let now_secs = now_epoch_secs();
    let (eff_mtime, eff_size) = sqlite_db_effective_mtime_size(db_path)?;
    let clean_db_path = strip_verbatim_prefix(db_path);
    let source_prefix = format!("{clean_db_path}#");

    // Fast-path short-circuit BEFORE opening SQLite or querying conversations_fts:
    // if every existing DB row is already at CURRENT_SESSION_PARSER_VERSION with matching
    // effective DB(+WAL) mtime+size and outside the 2s write window, skip with zero DB I/O.
    let mut existing_db_rows = 0usize;
    let mut existing_db_ids: Vec<String> = Vec::new();
    let mut all_existing_fresh = true;
    for (src, meta) in existing_map {
        if src.starts_with(&source_prefix) {
            existing_db_rows += 1;
            existing_db_ids.push(meta.external_session_id.clone());
            if !is_existing_session_meta_fresh(meta, eff_mtime, eff_size, now_secs) {
                all_existing_fresh = false;
            }
        }
    }
    if existing_db_rows > 0 && all_existing_fresh {
        for id in existing_db_ids {
            seen_db_ext_ids.insert(id);
        }
        sink.skipped_unchanged += existing_db_rows;
        return Ok(());
    }

    let ag_conn = open_sqlite_readonly(db_path)?;

    let has_summaries: i64 = ag_conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type IN ('table','view') AND name = 'conversation_summaries'",
        [],
        |r| r.get(0),
    )?;
    if has_summaries == 0 {
        return Ok(());
    }

    let mut cols: HashSet<String> = HashSet::new();
    {
        let mut stmt = ag_conn.prepare("PRAGMA table_info(conversation_summaries)")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
        for r in rows {
            cols.insert(r?);
        }
    }

    let sel_title = if cols.contains("title") {
        "COALESCE(title, '')"
    } else {
        "''"
    };
    let sel_preview = if cols.contains("preview") {
        "COALESCE(preview, '')"
    } else {
        "''"
    };
    let sel_steps = if cols.contains("step_count") {
        "COALESCE(step_count, 0)"
    } else {
        "0"
    };
    let sel_mtime = if cols.contains("last_modified_time") {
        "CAST(COALESCE(last_modified_time, '') AS TEXT)"
    } else {
        "''"
    };
    let sel_uris = if cols.contains("workspace_uris") {
        "COALESCE(workspace_uris, '')"
    } else {
        "''"
    };

    struct AgSummaryCandidate {
        conv_id: String,
        source_path: String,
        raw_title: String,
        raw_preview: String,
        step_count: i64,
        updated_at: Option<String>,
        sort_epoch: i64,
        raw_uris: String,
    }

    // Read lightweight conversation_summaries metadata first before touching conversations_fts.
    let sql = format!(
        "SELECT conversation_id, {sel_title}, {sel_preview}, {sel_steps}, {sel_mtime}, {sel_uris}
         FROM conversation_summaries"
    );
    let mut summary_rows: Vec<AgSummaryCandidate> = Vec::new();
    {
        let mut stmt = ag_conn.prepare(&sql)?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
            ))
        })?;
        for row in rows {
            let (conv_id, raw_title, raw_preview, step_count, raw_mtime, raw_uris) = row?;
            let source_path = format!("{clean_db_path}#{conv_id}");
            let (updated_at, sort_epoch) = {
                let t = raw_mtime.trim();
                if t.is_empty() {
                    (None, 0)
                } else if let Some(dt) = crate::project_discovery::parse_flexible_timestamp(t) {
                    (Some(dt.to_rfc3339()), dt.timestamp())
                } else {
                    (Some(t.to_string()), 0)
                }
            };
            summary_rows.push(AgSummaryCandidate {
                conv_id,
                source_path,
                raw_title,
                raw_preview,
                step_count,
                updated_at,
                sort_epoch,
                raw_uris,
            });
        }
    }

    // Newest conversations first so active/recent threads are indexed and upgraded first.
    summary_rows.sort_by(|a, b| {
        b.sort_epoch
            .cmp(&a.sort_epoch)
            .then_with(|| a.conv_id.cmp(&b.conv_id))
    });

    // Filter out already-fresh rows and honor max_upgrade_files budget BEFORE querying FTS.
    let mut candidates: Vec<AgSummaryCandidate> = Vec::new();
    for item in summary_rows {
        if seen_db_ext_ids.contains(&item.conv_id) {
            continue;
        }
        if let Some(ex) = existing_map.get(&item.source_path) {
            if is_existing_session_meta_fresh(ex, eff_mtime, eff_size, now_secs) {
                seen_db_ext_ids.insert(item.conv_id);
                sink.skipped_unchanged += 1;
                continue;
            }
            let row_meta_unchanged = item.updated_at.is_some()
                && ex.session_updated_at == item.updated_at
                && ex.message_count == item.step_count.max(1);
            if ex.parser_version < CURRENT_SESSION_PARSER_VERSION {
                if ((ex.source_mtime == eff_mtime && ex.source_size == eff_size)
                    || row_meta_unchanged)
                    && !sink.try_consume_upgrade_budget()
                {
                    seen_db_ext_ids.insert(item.conv_id);
                    sink.skipped_unchanged += 1;
                    continue;
                }
            } else if row_meta_unchanged
                && (now_secs - eff_mtime).abs() >= 2
                && !has_injected_prefix(&ex.title)
                && !has_injected_prefix(&ex.preview)
            {
                let trimmed_t = item.raw_title.trim();
                let title_matches = trimmed_t.is_empty()
                    || Uuid::parse_str(trimmed_t).is_ok()
                    || truncate_chars(trimmed_t, MAX_TITLE_CHARS) == ex.title;
                if title_matches {
                    seen_db_ext_ids.insert(item.conv_id);
                    sink.skipped_unchanged += 1;
                    continue;
                }
            }
        }
        candidates.push(item);
    }

    if candidates.is_empty() {
        return Ok(());
    }

    // Optional FTS enrichment ONLY for the candidate conversation_ids that actually need indexing.
    let has_fts: i64 = ag_conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type IN ('table','view') AND name = 'conversations_fts'",
        [],
        |r| r.get(0),
    )?;
    struct FtsAccum {
        workspace: Option<String>,
        body: String,
        first_user: Option<String>,
        first_any: Option<String>,
    }
    let mut fts_map: HashMap<String, FtsAccum> = HashMap::new();
    if has_fts > 0 {
        let mut fts_cols: HashSet<String> = HashSet::new();
        if let Ok(mut info_stmt) = ag_conn.prepare("PRAGMA table_info(conversations_fts)") {
            if let Ok(rows) = info_stmt.query_map([], |r| r.get::<_, String>(1)) {
                for r in rows.flatten() {
                    fts_cols.insert(r);
                }
            }
        }
        let order_clause = if fts_cols.contains("chunk_index") {
            "ORDER BY chunk_index ASC, rowid ASC"
        } else {
            "ORDER BY rowid ASC"
        };
        let wanted_ids: Vec<&str> = candidates.iter().map(|c| c.conv_id.as_str()).collect();
        for id_chunk in wanted_ids.chunks(200) {
            let placeholders = (1..=id_chunk.len())
                .map(|i| format!("?{i}"))
                .collect::<Vec<_>>()
                .join(", ");
            let fts_sql = format!(
                "SELECT conversation_id, COALESCE(workspace, ''), COALESCE(user_body, ''), COALESCE(agent_body, '')
                 FROM conversations_fts
                 WHERE conversation_id IN ({placeholders})
                 {order_clause}"
            );
            if let Ok(mut fts_stmt) = ag_conn.prepare(&fts_sql) {
                let params_vec: Vec<rusqlite::types::Value> = id_chunk
                    .iter()
                    .map(|s| rusqlite::types::Value::from((*s).to_string()))
                    .collect();
                if let Ok(rows) = fts_stmt.query_map(rusqlite::params_from_iter(params_vec), |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                }) {
                    for row in rows.flatten() {
                        let (cid, ws, u_body, a_body) = row;
                        let entry = fts_map.entry(cid).or_insert(FtsAccum {
                            workspace: None,
                            body: String::new(),
                            first_user: None,
                            first_any: None,
                        });
                        if entry.workspace.is_none() && !ws.trim().is_empty() {
                            entry.workspace = Some(ws.trim().to_string());
                        }
                        let (_, clean_u) = split_injected_instructions(&u_body);
                        if !clean_u.is_empty() {
                            if entry.first_user.is_none() {
                                entry.first_user = Some(clean_u.clone());
                            }
                            if entry.first_any.is_none() {
                                entry.first_any = Some(clean_u.clone());
                            }
                            append_bounded_body(&mut entry.body, &clean_u);
                        }
                        let (_, clean_a) = split_injected_instructions(&a_body);
                        if !clean_a.is_empty() {
                            if entry.first_any.is_none() {
                                entry.first_any = Some(clean_a.clone());
                            }
                            append_bounded_body(&mut entry.body, &clean_a);
                        }
                    }
                }
            }
        }
    }

    for item in candidates {
        let AgSummaryCandidate {
            conv_id,
            source_path,
            raw_title,
            raw_preview,
            step_count,
            updated_at,
            sort_epoch: _,
            raw_uris,
        } = item;

        if !seen_db_ext_ids.insert(conv_id.clone()) {
            continue;
        }

        let fts_extra = fts_map.remove(&conv_id);
        let workspace_path = decode_workspace_uris(&raw_uris).or_else(|| {
            fts_extra
                .as_ref()
                .and_then(|f| f.workspace.as_deref())
                .map(decode_file_uri)
                .filter(|s| !s.is_empty())
        });

        let (_, clean_raw_preview) = split_injected_instructions(&raw_preview);
        let mut body_text = String::new();
        append_bounded_body(&mut body_text, &clean_raw_preview);
        if let Some(ref fts) = fts_extra {
            append_bounded_body(&mut body_text, &fts.body);
        }

        let trimmed_title = raw_title.trim();
        let (_, clean_raw_title) = split_injected_instructions(trimmed_title);
        let title_is_empty_or_uuid =
            clean_raw_title.trim().is_empty() || Uuid::parse_str(clean_raw_title.trim()).is_ok();
        let title = if !title_is_empty_or_uuid {
            truncate_chars(clean_raw_title.trim(), MAX_TITLE_CHARS)
        } else {
            let fallback_src = if !clean_raw_preview.trim().is_empty() {
                Some(clean_raw_preview.as_str())
            } else {
                fts_extra
                    .as_ref()
                    .and_then(|f| f.first_user.as_deref().or(f.first_any.as_deref()))
            };
            fallback_src
                .or_else(|| (!body_text.trim().is_empty()).then_some(body_text.as_str()))
                .map(|s| derive_single_line_title(s, &conv_id))
                .unwrap_or_else(|| conv_id.clone())
        };

        let preview = if !clean_raw_preview.trim().is_empty() {
            truncate_chars(&collapse_whitespace(&clean_raw_preview), MAX_PREVIEW_CHARS)
        } else if let Some(first_u) = fts_extra.as_ref().and_then(|f| f.first_user.as_ref()) {
            truncate_chars(&collapse_whitespace(first_u), MAX_PREVIEW_CHARS)
        } else {
            truncate_chars(&collapse_whitespace(&body_text), MAX_PREVIEW_CHARS)
        };

        let mut hasher = Sha256::new();
        hasher.update(conv_id.as_bytes());
        hasher.update(b"\0");
        hasher.update(title.as_bytes());
        hasher.update(b"\0");
        hasher.update(preview.as_bytes());
        hasher.update(b"\0");
        hasher.update(workspace_path.as_deref().unwrap_or("").as_bytes());
        hasher.update(b"\0");
        hasher.update(step_count.to_string().as_bytes());
        hasher.update(b"\0");
        hasher.update(updated_at.as_deref().unwrap_or("").as_bytes());
        hasher.update(b"\0");
        hasher.update(body_text.as_bytes());
        let row_sha = hex::encode(hasher.finalize());

        if existing_map
            .get(&source_path)
            .is_some_and(|e| is_existing_session_fresh(e, &row_sha))
        {
            sink.skipped_unchanged += 1;
            continue;
        }

        let mut skills_set = BTreeSet::new();
        collect_skill_slugs_from_text(&body_text, &mut skills_set);
        let active_hour = derive_active_hour(updated_at.as_deref(), eff_mtime);
        let token_estimate = estimate_tokens_from_body(&body_text, 0);
        sink.push(PendingSessionRecord {
            client_id: "antigravity".to_string(),
            external_session_id: conv_id,
            title,
            workspace_path,
            source_path,
            source_mtime: eff_mtime,
            source_size: eff_size,
            source_sha256: row_sha,
            message_count: step_count.max(1),
            preview,
            body_text,
            session_updated_at: updated_at,
            primary_model: None,
            models_map: BTreeMap::new(),
            skills_used: skills_set.into_iter().collect(),
            git_branch: None,
            active_hour,
            token_estimate,
        })?;
    }

    Ok(())
}

fn collect_antigravity_brain(
    brain_dir: &Path,
    existing_map: &HashMap<String, ExistingSessionMeta>,
    sink: &mut SessionFlushSink<'_>,
) -> WpResult<()> {
    let now_secs = now_epoch_secs();
    let walker = WalkDir::new(brain_dir)
        .min_depth(2)
        .max_depth(2)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            !matches!(
                name.as_ref(),
                "scratch"
                    | ".user_uploaded"
                    | ".system_generated"
                    | "node_modules"
                    | ".git"
                    | "tmp"
            )
        });

    let mut candidates: Vec<CandidateFile> = Vec::new();
    for entry in walker.flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("md") {
            continue;
        }
        if let Ok((mtime, size)) = entry_mtime_and_size(&entry) {
            candidates.push(CandidateFile {
                path: path.to_path_buf(),
                mtime,
                size,
            });
        }
    }
    candidates.sort_by(|a, b| b.mtime.cmp(&a.mtime).then_with(|| a.path.cmp(&b.path)));

    for cand in candidates {
        let path = cand.path.as_path();
        let source_path = strip_verbatim_prefix(path);
        let (mtime, size) = (cand.mtime, cand.size);
        let existing = existing_map.get(&source_path);
        if existing.is_some_and(|e| is_existing_session_meta_fresh(e, mtime, size, now_secs)) {
            sink.skipped_unchanged += 1;
            continue;
        }

        if is_pure_version_upgrade(existing, mtime, size, false)
            && !sink.try_consume_upgrade_budget()
        {
            sink.skipped_unchanged += 1;
            continue;
        }

        let precomputed_sha = if needs_upfront_sha256_check(existing, size, false) {
            let sha = file_sha256(path)?;
            if existing.is_some_and(|e| is_existing_session_fresh(e, &sha)) {
                sink.skipped_unchanged += 1;
                continue;
            }
            Some(sha)
        } else {
            None
        };

        let (content, sha256) = if let Some(sha) = precomputed_sha {
            let file = File::open(path)?;
            let mut limited = file.take((MAX_BODY_BYTES + 4096) as u64);
            let mut bytes = Vec::new();
            limited.read_to_end(&mut bytes)?;
            (String::from_utf8_lossy(&bytes).into_owned(), sha)
        } else {
            let file = File::open(path)?;
            let mut hashing = HashingReader::new(file);
            let mut bytes = Vec::new();
            {
                let mut limited = (&mut hashing).take((MAX_BODY_BYTES + 4096) as u64);
                limited.read_to_end(&mut bytes)?;
            }
            let sha = hashing.finish_hex()?;
            (String::from_utf8_lossy(&bytes).into_owned(), sha)
        };
        let (_, clean_content) = split_injected_instructions(&content);
        let body_text = truncate_utf8_bytes(&clean_content, MAX_BODY_BYTES).to_string();

        let conv_id = path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("brain")
            .to_string();

        // Optional <file>.md.metadata.json
        let meta_path = PathBuf::from(format!("{}.metadata.json", path.display()));
        let (meta_summary, meta_updated) = if meta_path.is_file() {
            read_brain_metadata(&meta_path)
        } else {
            (None, None)
        };

        let heading_title = clean_content
            .lines()
            .map(str::trim)
            .find(|l| l.starts_with('#'))
            .map(|l| l.trim_start_matches('#').trim())
            .filter(|s| !s.is_empty())
            .map(|s| truncate_chars(s, MAX_TITLE_CHARS));

        let fname = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("note.md");
        let title = heading_title
            .or_else(|| {
                meta_summary
                    .as_deref()
                    .map(|s| derive_single_line_title(s, fname))
            })
            .unwrap_or_else(|| fname.to_string());

        let preview_src = meta_summary.as_deref().unwrap_or(&body_text);
        let preview = truncate_chars(&collapse_whitespace(preview_src), MAX_PREVIEW_CHARS);

        let updated_at = meta_updated.or_else(|| {
            (mtime > 0)
                .then(|| Utc.timestamp_opt(mtime, 0).single())
                .flatten()
                .map(|dt| dt.to_rfc3339())
        });

        let mut skills_set = BTreeSet::new();
        collect_skill_slugs_from_text(&body_text, &mut skills_set);
        let active_hour = derive_active_hour(updated_at.as_deref(), mtime);
        let token_estimate = estimate_tokens_from_body(&body_text, 0);
        sink.push(PendingSessionRecord {
            client_id: "antigravity".to_string(),
            external_session_id: conv_id,
            title,
            workspace_path: None,
            source_path,
            source_mtime: mtime,
            source_size: size,
            source_sha256: sha256,
            message_count: 1,
            preview,
            body_text,
            session_updated_at: updated_at,
            primary_model: None,
            models_map: BTreeMap::new(),
            skills_used: skills_set.into_iter().collect(),
            git_branch: None,
            active_hour,
            token_estimate,
        })?;
    }

    Ok(())
}

fn read_brain_metadata(meta_path: &Path) -> (Option<String>, Option<String>) {
    let Ok(file) = File::open(meta_path) else {
        return (None, None);
    };
    let Ok(val) = serde_json::from_reader::<_, Value>(BufReader::new(file)) else {
        return (None, None);
    };
    let summary = val
        .get("summary")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let updated = val
        .get("updatedAt")
        .or_else(|| val.get("updated_at"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    (summary, updated)
}

// --- Claude parser (projects/<encoded-cwd>/*.jsonl + sessions/*.jsonl) ---

fn collect_claude_sessions(
    claude_root: &Path,
    existing_map: &HashMap<String, ExistingSessionMeta>,
    sink: &mut SessionFlushSink<'_>,
) -> WpResult<()> {
    let now_secs = now_epoch_secs();
    let scan_dirs = [
        (claude_root.join("projects"), 3usize),
        (claude_root.join("sessions"), 2usize),
    ];

    let mut candidates: Vec<CandidateFile> = Vec::new();
    for (dir, max_depth) in scan_dirs {
        if !dir.is_dir() {
            continue;
        }
        for entry in WalkDir::new(&dir)
            .max_depth(max_depth)
            .follow_links(false)
            .into_iter()
            .flatten()
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();
            let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !fname.ends_with(".jsonl") {
                continue;
            }
            if let Ok((mtime, size)) = entry_mtime_and_size(&entry) {
                candidates.push(CandidateFile {
                    path: path.to_path_buf(),
                    mtime,
                    size,
                });
            }
        }
    }
    candidates.sort_by(|a, b| b.mtime.cmp(&a.mtime).then_with(|| a.path.cmp(&b.path)));

    for cand in candidates {
        let path = cand.path.as_path();
        let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };

        let source_path = strip_verbatim_prefix(path);
        let (mtime, size) = (cand.mtime, cand.size);
        let existing = existing_map.get(&source_path);
        if existing.is_some_and(|e| is_existing_session_meta_fresh(e, mtime, size, now_secs)) {
            sink.skipped_unchanged += 1;
            continue;
        }

        if is_pure_version_upgrade(existing, mtime, size, false)
            && !sink.try_consume_upgrade_budget()
        {
            sink.skipped_unchanged += 1;
            continue;
        }

        let precomputed_sha = if needs_upfront_sha256_check(existing, size, false) {
            let sha = file_sha256(path)?;
            if existing.is_some_and(|e| is_existing_session_fresh(e, &sha)) {
                sink.skipped_unchanged += 1;
                continue;
            }
            Some(sha)
        } else {
            None
        };

        let mut parsed = ClaudeParseState::default();
        let sha256 = if let Some(sha) = precomputed_sha {
            let file = File::open(path)?;
            let mut reader = BufReader::with_capacity(STREAM_BUF_CAPACITY, file);
            parse_claude_reader(&mut reader, &mut parsed);
            sha
        } else {
            let file = File::open(path)?;
            let hashing = HashingReader::new(file);
            let mut reader = BufReader::with_capacity(STREAM_BUF_CAPACITY, hashing);
            parse_claude_reader(&mut reader, &mut parsed);
            reader.into_inner().finish_hex()?
        };

        let stem = fname.strip_suffix(".jsonl").unwrap_or(fname);
        let ext_id = parsed
            .external_session_id
            .unwrap_or_else(|| stem.to_string());

        let title = parsed
            .custom_title
            .as_deref()
            .map(|s| truncate_chars(s, MAX_TITLE_CHARS))
            .or_else(|| {
                parsed
                    .first_user
                    .as_deref()
                    .or(parsed.last_prompt.as_deref())
                    .or(parsed.first_any.as_deref())
                    .map(|s| derive_single_line_title(s, stem))
            })
            .unwrap_or_else(|| stem.to_string());

        let preview_src = parsed
            .first_user
            .as_deref()
            .or(parsed.last_prompt.as_deref())
            .or(parsed.first_any.as_deref())
            .unwrap_or(&parsed.body_text);
        let preview = truncate_chars(&collapse_whitespace(preview_src), MAX_PREVIEW_CHARS);

        let normalized_updated_at = parsed
            .updated_at
            .as_deref()
            .and_then(crate::project_discovery::parse_flexible_timestamp)
            .map(|dt| dt.to_rfc3339())
            .or_else(|| {
                (mtime > 0)
                    .then(|| Utc.timestamp_opt(mtime, 0).single())
                    .flatten()
                    .map(|dt| dt.to_rfc3339())
            });

        collect_skill_slugs_from_text(&parsed.body_text, &mut parsed.skills_set);
        let primary_model = pick_primary_model(&parsed.models_map);
        let active_hour = derive_active_hour(normalized_updated_at.as_deref(), mtime);
        let token_estimate = estimate_tokens_from_body(&parsed.body_text, parsed.claude_tokens);
        sink.push(PendingSessionRecord {
            client_id: "claude".to_string(),
            external_session_id: ext_id,
            title,
            workspace_path: parsed.workspace_path,
            source_path,
            source_mtime: mtime,
            source_size: size,
            source_sha256: sha256,
            message_count: parsed.message_count.max(1),
            preview,
            body_text: parsed.body_text,
            session_updated_at: normalized_updated_at,
            primary_model,
            models_map: parsed.models_map,
            skills_used: parsed.skills_set.into_iter().collect(),
            git_branch: parsed.git_branch,
            active_hour,
            token_estimate,
        })?;
    }

    Ok(())
}

#[derive(Default)]
struct ClaudeParseState {
    external_session_id: Option<String>,
    workspace_path: Option<String>,
    git_branch: Option<String>,
    models_map: BTreeMap<String, u64>,
    skills_set: BTreeSet<String>,
    claude_tokens: u64,
    custom_title: Option<String>,
    last_prompt: Option<String>,
    updated_at: Option<String>,
    first_user: Option<String>,
    first_any: Option<String>,
    message_count: i64,
    body_text: String,
}

fn parse_claude_reader<R: BufRead>(reader: &mut R, st: &mut ClaudeParseState) {
    loop {
        match read_bounded_line(reader, MAX_LINE_BYTES) {
            Ok(BoundedLine::Eof) => break,
            Ok(BoundedLine::Oversized) => continue,
            Ok(BoundedLine::Line(line)) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
                    continue;
                };

                if let Some(ts) = val.get("timestamp").and_then(Value::as_str) {
                    if !ts.trim().is_empty() {
                        st.updated_at = Some(ts.trim().to_string());
                    }
                }
                if st.external_session_id.is_none() {
                    st.external_session_id = val
                        .get("sessionId")
                        .or_else(|| val.get("session_id"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                }
                if st.workspace_path.is_none() {
                    st.workspace_path = val
                        .get("cwd")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                }
                if st.git_branch.is_none() {
                    st.git_branch = val
                        .get("gitBranch")
                        .or_else(|| val.get("git_branch"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                }
                if let Some(msg) = val.get("message") {
                    if let Some(m) = msg
                        .get("model")
                        .and_then(Value::as_str)
                        .and_then(normalize_model_label)
                    {
                        *st.models_map.entry(m).or_insert(0) += 1;
                    }
                    if let Some(u) = msg.get("usage") {
                        let inp = u.get("input_tokens").and_then(Value::as_u64).unwrap_or(0);
                        let out = u.get("output_tokens").and_then(Value::as_u64).unwrap_or(0);
                        let cr = u
                            .get("cache_read_input_tokens")
                            .and_then(Value::as_u64)
                            .unwrap_or(0);
                        let cc = u
                            .get("cache_creation_input_tokens")
                            .and_then(Value::as_u64)
                            .unwrap_or(0);
                        st.claude_tokens = st
                            .claude_tokens
                            .saturating_add(inp)
                            .saturating_add(out)
                            .saturating_add(cr)
                            .saturating_add(cc);
                    }
                    if let Some(arr) = msg.get("content").and_then(Value::as_array) {
                        for block in arr {
                            if block.get("type").and_then(Value::as_str) == Some("tool_use")
                                && block.get("name").and_then(Value::as_str) == Some("Skill")
                            {
                                if let Some(sk) = block
                                    .pointer("/input/skill")
                                    .and_then(Value::as_str)
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                {
                                    st.skills_set.insert(sk.to_ascii_lowercase());
                                }
                            }
                        }
                    }
                }

                let is_meta = val.get("isMeta").and_then(Value::as_bool).unwrap_or(false);
                let rec_type = val.get("type").and_then(Value::as_str).unwrap_or("");
                match rec_type {
                    "custom-title" => {
                        if let Some(ct) = val
                            .get("customTitle")
                            .or_else(|| val.get("custom_title"))
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            st.custom_title = Some(ct.to_string());
                        }
                    }
                    "last-prompt" => {
                        if let Some(lp) = val
                            .get("lastPrompt")
                            .or_else(|| val.get("last_prompt"))
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            let (_, clean_lp) = split_injected_instructions(lp);
                            if !clean_lp.is_empty() {
                                st.last_prompt = Some(clean_lp);
                            }
                        }
                    }
                    "user" | "assistant" => {
                        if rec_type == "user" && is_meta {
                            continue;
                        }
                        let (text_parts, tool_parts) = val
                            .get("message")
                            .and_then(|m| m.get("content"))
                            .map(extract_claude_message_parts)
                            .unwrap_or_default();

                        let mut clean_texts = Vec::new();
                        for tp in text_parts {
                            let (_, clean) = split_injected_instructions(&tp);
                            if !clean.is_empty() {
                                clean_texts.push(clean);
                            }
                        }
                        let clean_text = clean_texts.join("\n");
                        let tool_text = tool_parts.join("\n");
                        if clean_text.is_empty() && tool_text.is_empty() {
                            continue;
                        }

                        st.message_count += 1;
                        if rec_type == "user" && st.first_user.is_none() && !clean_text.is_empty() {
                            st.first_user = Some(clean_text.clone());
                        }
                        let combined = if !clean_text.is_empty() && !tool_text.is_empty() {
                            format!("{clean_text}\n{tool_text}")
                        } else if !clean_text.is_empty() {
                            clean_text
                        } else {
                            tool_text
                        };
                        if st.first_any.is_none() {
                            st.first_any = Some(combined.clone());
                        }
                        append_bounded_body(&mut st.body_text, &combined);
                    }
                    _ => {}
                }
            }
            Err(_) => break,
        }
    }
}

fn extract_claude_tool_result_text(val: &Value) -> Option<String> {
    match val {
        Value::String(s) => {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        Value::Array(items) => {
            let mut parts = Vec::new();
            for item in items {
                if let Some(t) = item.get("text").and_then(Value::as_str) {
                    let trimmed = t.trim();
                    if !trimmed.is_empty() {
                        parts.push(trimmed.to_string());
                    }
                }
            }
            (!parts.is_empty()).then(|| parts.join("\n"))
        }
        _ => None,
    }
}

fn extract_claude_message_parts(content: &Value) -> (Vec<String>, Vec<String>) {
    match content {
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                (Vec::new(), Vec::new())
            } else {
                (vec![trimmed.to_string()], Vec::new())
            }
        }
        Value::Array(blocks) => {
            let mut text_parts = Vec::new();
            let mut tool_parts = Vec::new();
            for block in blocks {
                let btype = block.get("type").and_then(Value::as_str);
                match btype {
                    Some("text") | None => {
                        if let Some(t) = block.get("text").and_then(Value::as_str) {
                            let trimmed = t.trim();
                            if !trimmed.is_empty() {
                                text_parts.push(trimmed.to_string());
                            }
                        }
                    }
                    Some("tool_result") => {
                        if let Some(t) = block
                            .get("content")
                            .and_then(extract_claude_tool_result_text)
                        {
                            tool_parts.push(t);
                        }
                    }
                    _ => {}
                }
            }
            (text_parts, tool_parts)
        }
        _ => (Vec::new(), Vec::new()),
    }
}

fn extract_uuid_suffix(stem: &str) -> Option<String> {
    if stem.len() >= 36 {
        let start = stem.len() - 36;
        if stem.is_char_boundary(start) {
            let candidate = &stem[start..];
            if Uuid::parse_str(candidate).is_ok() {
                return Some(candidate.to_string());
            }
        }
    }
    None
}

pub(crate) fn collapse_whitespace(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn derive_single_line_title(s: &str, fallback: &str) -> String {
    let collapsed = collapse_whitespace(s);
    if collapsed.is_empty() {
        fallback.to_string()
    } else {
        truncate_chars(&collapsed, MAX_TITLE_CHARS)
    }
}

pub(crate) fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    if max_chars <= 3 {
        return s.chars().take(max_chars).collect();
    }
    let mut out: String = s.chars().take(max_chars - 3).collect();
    out.push_str("...");
    out
}

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut idx = max_bytes;
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    &s[..idx]
}

// --- Full Conversation Detail & ZIP Export (M2 / R2) ---

pub(crate) fn parse_antigravity_db_source_path(source_path: &str) -> Option<(&str, &str)> {
    let lower = source_path.to_ascii_lowercase();
    if let Some(idx) = lower.find(".db#") {
        let db_part = &source_path[..idx + 3];
        let conv_id = &source_path[idx + 4..];
        if !db_part.is_empty() && !conv_id.trim().is_empty() {
            return Some((db_part, conv_id));
        }
    }
    None
}

fn push_fallback_body_detail(
    body_text: &str,
    timestamp: Option<&str>,
    injected: &mut Vec<SessionInjectedInstructionDto>,
    messages: &mut Vec<SessionMessageDto>,
) {
    let (blocks, clean) = split_injected_instructions(body_text);
    injected.extend(blocks);
    if !clean.is_empty() {
        messages.push(SessionMessageDto {
            index: 0,
            role: "user".to_string(),
            content: clean,
            timestamp: timestamp.map(str::to_string),
        });
    }
}

fn normalize_detail_role(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "user" | "human" => "user".to_string(),
        "assistant" | "model" | "ai" | "agent" => "assistant".to_string(),
        "tool" | "tool_result" => "tool".to_string(),
        other if !other.is_empty() => other.to_string(),
        _ => "assistant".to_string(),
    }
}

fn parse_rollout_detail_reader<R: BufRead>(
    reader: &mut R,
    primary_injected: &mut Vec<SessionInjectedInstructionDto>,
    primary_messages: &mut Vec<SessionMessageDto>,
    fallback_injected: &mut Vec<SessionInjectedInstructionDto>,
    fallback_messages: &mut Vec<SessionMessageDto>,
) {
    loop {
        match read_bounded_line(reader, MAX_DETAIL_LINE_BYTES) {
            Ok(BoundedLine::Eof) => break,
            Ok(BoundedLine::Oversized) => continue,
            Ok(BoundedLine::Line(line)) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
                    continue;
                };
                let ts = val
                    .get("timestamp")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let record_type = val.get("type").and_then(Value::as_str).unwrap_or("");
                let payload = val.get("payload").unwrap_or(&Value::Null);

                match record_type {
                    "response_item" => {
                        let role_raw = payload.get("role").and_then(Value::as_str).unwrap_or("");
                        let parts = payload
                            .get("content")
                            .map(extract_rollout_content_parts)
                            .unwrap_or_default();
                        if parts.is_empty() {
                            continue;
                        }
                        if role_raw.eq_ignore_ascii_case("developer")
                            || role_raw.eq_ignore_ascii_case("system")
                        {
                            let default_kind = if role_raw.eq_ignore_ascii_case("developer") {
                                "developer"
                            } else {
                                "system"
                            };
                            for part in parts {
                                let (blocks, clean) = split_injected_instructions(&part);
                                primary_injected.extend(blocks);
                                if !clean.is_empty() {
                                    primary_injected.push(SessionInjectedInstructionDto {
                                        kind: default_kind.to_string(),
                                        content: clean,
                                    });
                                }
                            }
                            continue;
                        }

                        let mut clean_parts = Vec::new();
                        for part in parts {
                            let (blocks, clean) = split_injected_instructions(&part);
                            primary_injected.extend(blocks);
                            if !clean.is_empty() {
                                clean_parts.push(clean);
                            }
                        }
                        let joined = clean_parts.join("\n");
                        if !joined.is_empty() {
                            primary_messages.push(SessionMessageDto {
                                index: 0,
                                role: normalize_detail_role(role_raw),
                                content: joined,
                                timestamp: ts,
                            });
                        }
                    }
                    "event_msg" => {
                        let evt = payload.get("type").and_then(Value::as_str).unwrap_or("");
                        if evt == "user_message" || evt == "agent_message" {
                            if let Some(msg) = payload
                                .get("message")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                            {
                                let (blocks, clean) = split_injected_instructions(msg);
                                fallback_injected.extend(blocks);
                                if !clean.is_empty() {
                                    let role = if evt == "user_message" {
                                        "user"
                                    } else {
                                        "assistant"
                                    };
                                    fallback_messages.push(SessionMessageDto {
                                        index: 0,
                                        role: role.to_string(),
                                        content: clean,
                                        timestamp: ts,
                                    });
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            Err(_) => break,
        }
    }
}

fn load_rollout_detail(
    path: &Path,
    injected: &mut Vec<SessionInjectedInstructionDto>,
    messages: &mut Vec<SessionMessageDto>,
) -> WpResult<()> {
    let is_zst = path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.ends_with(".jsonl.zst"));
    let mut primary_inj = Vec::new();
    let mut primary_msgs = Vec::new();
    let mut fallback_inj = Vec::new();
    let mut fallback_msgs = Vec::new();

    if is_zst {
        let file = File::open(path)?;
        let mut outer = BufReader::new(file);
        loop {
            match outer.fill_buf() {
                Ok([]) => break,
                Ok(_) => {}
                Err(_) => break,
            }
            let mut decoder = match ruzstd::decoding::StreamingDecoder::new(&mut outer) {
                Ok(d) => d,
                Err(_) => break,
            };
            let mut dec_reader = BufReader::new(&mut decoder);
            parse_rollout_detail_reader(
                &mut dec_reader,
                &mut primary_inj,
                &mut primary_msgs,
                &mut fallback_inj,
                &mut fallback_msgs,
            );
        }
    } else {
        let file = File::open(path)?;
        let mut reader = BufReader::new(file);
        parse_rollout_detail_reader(
            &mut reader,
            &mut primary_inj,
            &mut primary_msgs,
            &mut fallback_inj,
            &mut fallback_msgs,
        );
    }

    if !primary_msgs.is_empty() {
        injected.extend(primary_inj);
        messages.extend(primary_msgs);
    } else {
        injected.extend(primary_inj);
        injected.extend(fallback_inj);
        messages.extend(fallback_msgs);
    }
    Ok(())
}

fn load_claude_detail(
    path: &Path,
    injected: &mut Vec<SessionInjectedInstructionDto>,
    messages: &mut Vec<SessionMessageDto>,
) -> WpResult<()> {
    let file = File::open(path)?;
    let mut reader = BufReader::new(file);

    loop {
        match read_bounded_line(&mut reader, MAX_DETAIL_LINE_BYTES) {
            Ok(BoundedLine::Eof) => break,
            Ok(BoundedLine::Oversized) => continue,
            Ok(BoundedLine::Line(line)) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
                    continue;
                };
                let ts = val
                    .get("timestamp")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let is_meta = val.get("isMeta").and_then(Value::as_bool).unwrap_or(false);
                let rec_type = val.get("type").and_then(Value::as_str).unwrap_or("");
                if rec_type != "user" && rec_type != "assistant" {
                    continue;
                }

                let (text_parts, tool_parts) = val
                    .get("message")
                    .and_then(|m| m.get("content"))
                    .map(extract_claude_message_parts)
                    .unwrap_or_default();

                if rec_type == "user" && is_meta {
                    for tp in text_parts {
                        let (blocks, clean) = split_injected_instructions(&tp);
                        injected.extend(blocks);
                        if !clean.is_empty() {
                            injected.push(SessionInjectedInstructionDto {
                                kind: "meta_instruction".to_string(),
                                content: clean,
                            });
                        }
                    }
                    continue;
                }

                let mut clean_texts = Vec::new();
                for tp in text_parts {
                    let (blocks, clean) = split_injected_instructions(&tp);
                    injected.extend(blocks);
                    if !clean.is_empty() {
                        clean_texts.push(clean);
                    }
                }
                let clean_joined = clean_texts.join("\n");
                if !clean_joined.is_empty() {
                    messages.push(SessionMessageDto {
                        index: 0,
                        role: rec_type.to_string(),
                        content: clean_joined,
                        timestamp: ts.clone(),
                    });
                }
                let tool_joined = tool_parts.join("\n");
                if !tool_joined.is_empty() {
                    messages.push(SessionMessageDto {
                        index: 0,
                        role: "tool".to_string(),
                        content: tool_joined,
                        timestamp: ts,
                    });
                }
            }
            Err(_) => break,
        }
    }
    Ok(())
}

fn load_antigravity_db_detail(
    db_path: &Path,
    conv_id: &str,
    fallback_ts: Option<&str>,
    injected: &mut Vec<SessionInjectedInstructionDto>,
    messages: &mut Vec<SessionMessageDto>,
) -> WpResult<()> {
    let ag_conn = open_sqlite_readonly(db_path)?;

    let has_fts: i64 = ag_conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type IN ('table','view') AND name = 'conversations_fts'",
        [],
        |r| r.get(0),
    )?;
    if has_fts > 0 {
        let mut fts_cols: HashSet<String> = HashSet::new();
        if let Ok(mut info_stmt) = ag_conn.prepare("PRAGMA table_info(conversations_fts)") {
            if let Ok(rows) = info_stmt.query_map([], |r| r.get::<_, String>(1)) {
                for r in rows.flatten() {
                    fts_cols.insert(r);
                }
            }
        }
        let sel_ts = if fts_cols.contains("last_step_created_at")
            && fts_cols.contains("last_modified_time")
        {
            "CAST(COALESCE(last_step_created_at, last_modified_time, '') AS TEXT)"
        } else if fts_cols.contains("last_step_created_at") {
            "CAST(COALESCE(last_step_created_at, '') AS TEXT)"
        } else if fts_cols.contains("last_modified_time") {
            "CAST(COALESCE(last_modified_time, '') AS TEXT)"
        } else {
            "''"
        };
        let order_clause = if fts_cols.contains("chunk_index") {
            "ORDER BY chunk_index ASC, rowid ASC"
        } else {
            "ORDER BY rowid ASC"
        };
        let sql = format!(
            "SELECT COALESCE(user_body, ''), COALESCE(agent_body, ''), {sel_ts}
             FROM conversations_fts
             WHERE conversation_id = ?1
             {order_clause}"
        );
        if let Ok(mut stmt) = ag_conn.prepare(&sql) {
            if let Ok(rows) = stmt.query_map([conv_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            }) {
                for row in rows.flatten() {
                    let (u_body, a_body, raw_ts) = row;
                    let ts = {
                        let t = raw_ts.trim();
                        if t.is_empty() {
                            fallback_ts.map(str::to_string)
                        } else {
                            crate::project_discovery::parse_flexible_timestamp(t)
                                .map(|dt| dt.to_rfc3339())
                                .or_else(|| Some(t.to_string()))
                        }
                    };
                    let (u_inj, clean_u) = split_injected_instructions(&u_body);
                    injected.extend(u_inj);
                    if !clean_u.is_empty() {
                        messages.push(SessionMessageDto {
                            index: 0,
                            role: "user".to_string(),
                            content: clean_u,
                            timestamp: ts.clone(),
                        });
                    }
                    let (a_inj, clean_a) = split_injected_instructions(&a_body);
                    injected.extend(a_inj);
                    if !clean_a.is_empty() {
                        messages.push(SessionMessageDto {
                            index: 0,
                            role: "assistant".to_string(),
                            content: clean_a,
                            timestamp: ts,
                        });
                    }
                }
            }
        }
    }

    if messages.is_empty() {
        let has_summaries: i64 = ag_conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type IN ('table','view') AND name = 'conversation_summaries'",
            [],
            |r| r.get(0),
        )?;
        if has_summaries > 0 {
            if let Ok(raw_prev) = ag_conn.query_row(
                "SELECT COALESCE(preview, '') FROM conversation_summaries WHERE conversation_id = ?1",
                [conv_id],
                |r| r.get::<_, String>(0),
            ) {
                let (inj, clean) = split_injected_instructions(&raw_prev);
                injected.extend(inj);
                if !clean.is_empty() {
                    messages.push(SessionMessageDto {
                        index: 0,
                        role: "user".to_string(),
                        content: clean,
                        timestamp: fallback_ts.map(str::to_string),
                    });
                }
            }
        }
    }

    Ok(())
}

fn parse_t3_sqlite_source_path(source_path: &str) -> Option<(&str, &str)> {
    let lower = source_path.to_ascii_lowercase();
    for ext in [".sqlite#", ".sqlite3#", ".db#"] {
        if let Some(idx) = lower.find(ext) {
            let cut = idx + ext.len() - 1;
            let db_part = &source_path[..cut];
            let thread_id = &source_path[cut + 1..];
            if !db_part.is_empty() && !thread_id.trim().is_empty() {
                return Some((db_part, thread_id));
            }
        }
    }
    None
}

fn collect_t3_sessions(
    t3_dir: &Path,
    existing_map: &HashMap<String, ExistingSessionMeta>,
    sink: &mut SessionFlushSink<'_>,
    seen_thread_ids: &mut HashSet<String>,
) -> WpResult<()> {
    let mut db_candidates = Vec::new();
    if t3_dir.is_file() {
        db_candidates.push(t3_dir.to_path_buf());
    } else if t3_dir.is_dir() {
        for name in ["statev2.sqlite", "state.sqlite"] {
            let p = t3_dir.join(name);
            if p.is_file() {
                db_candidates.push(p);
            }
        }
    }

    for db_path in db_candidates {
        let now_secs = now_epoch_secs();
        let (eff_mtime, eff_size) = match sqlite_db_effective_mtime_size(&db_path) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let clean_db_path = strip_verbatim_prefix(&db_path);
        let source_prefix = format!("{clean_db_path}#");

        let mut existing_db_rows = 0usize;
        let mut existing_db_ids: Vec<String> = Vec::new();
        let mut all_existing_fresh = true;
        for (src, meta) in existing_map {
            if src.starts_with(&source_prefix) {
                existing_db_rows += 1;
                existing_db_ids.push(meta.external_session_id.clone());
                if !is_existing_session_meta_fresh(meta, eff_mtime, eff_size, now_secs) {
                    all_existing_fresh = false;
                }
            }
        }
        if existing_db_rows > 0 && all_existing_fresh {
            for id in existing_db_ids {
                seen_thread_ids.insert(id);
            }
            sink.skipped_unchanged += existing_db_rows;
            continue;
        }

        let threads = match crate::client_registry::read_t3_threads_from_sqlite(&db_path, true) {
            Ok(t) => t,
            Err(_) => continue,
        };
        for th in threads {
            if !seen_thread_ids.insert(th.thread_id.clone()) {
                continue;
            }
            let source_path = format!("{clean_db_path}#{}", th.thread_id);
            let mut body_text = String::new();
            let mut first_user: Option<String> = None;
            let mut first_any: Option<String> = None;
            for msg in &th.messages {
                let (_, clean) = split_injected_instructions(&msg.text);
                if clean.trim().is_empty() {
                    continue;
                }
                if first_any.is_none() {
                    first_any = Some(clean.clone());
                }
                if first_user.is_none() && msg.role.eq_ignore_ascii_case("user") {
                    first_user = Some(clean.clone());
                }
                append_bounded_body(&mut body_text, &clean);
            }
            if body_text.is_empty() {
                append_bounded_body(&mut body_text, &th.title);
            }

            let preview_src = first_user
                .as_deref()
                .or(first_any.as_deref())
                .unwrap_or(&th.title);
            let preview = truncate_chars(&collapse_whitespace(preview_src), MAX_PREVIEW_CHARS);
            let title = truncate_chars(&th.title, MAX_TITLE_CHARS);
            let updated_at = crate::project_discovery::parse_flexible_timestamp(&th.updated_at)
                .map(|dt| dt.to_rfc3339())
                .or_else(|| {
                    crate::project_discovery::parse_flexible_timestamp(&th.created_at)
                        .map(|dt| dt.to_rfc3339())
                });

            let mut hasher = Sha256::new();
            hasher.update(th.thread_id.as_bytes());
            hasher.update(b"\0");
            hasher.update(title.as_bytes());
            hasher.update(b"\0");
            hasher.update(th.workspace_path.as_deref().unwrap_or("").as_bytes());
            hasher.update(b"\0");
            hasher.update(th.message_count.to_string().as_bytes());
            hasher.update(b"\0");
            hasher.update(updated_at.as_deref().unwrap_or("").as_bytes());
            hasher.update(b"\0");
            hasher.update(body_text.as_bytes());
            let row_sha = hex::encode(hasher.finalize());

            if existing_map
                .get(&source_path)
                .is_some_and(|e| is_existing_session_fresh(e, &row_sha))
            {
                sink.skipped_unchanged += 1;
                continue;
            }

            let mut skills_set = BTreeSet::new();
            collect_skill_slugs_from_text(&body_text, &mut skills_set);
            let mut models_map = BTreeMap::new();
            if let Some(ref m) = th.model {
                models_map.insert(m.clone(), th.message_count.max(1) as u64);
            }
            let active_hour = derive_active_hour(updated_at.as_deref(), eff_mtime);
            let token_estimate = estimate_tokens_from_body(&body_text, 0);

            sink.push(PendingSessionRecord {
                client_id: "t3".to_string(),
                external_session_id: th.thread_id,
                title,
                workspace_path: th.workspace_path,
                source_path,
                source_mtime: eff_mtime,
                source_size: eff_size,
                source_sha256: row_sha,
                message_count: th.message_count.max(1),
                preview,
                body_text,
                session_updated_at: updated_at,
                primary_model: th.model,
                models_map,
                skills_used: skills_set.into_iter().collect(),
                git_branch: th.branch,
                active_hour,
                token_estimate,
            })?;
        }
    }

    if t3_dir.is_dir() {
        let mut jsonl_roots = Vec::new();
        let sess_sub = t3_dir.join("sessions");
        if sess_sub.is_dir() {
            jsonl_roots.push(sess_sub);
        } else {
            jsonl_roots.push(t3_dir.to_path_buf());
        }
        for jr in jsonl_roots {
            collect_custom_jsonl_dir("t3", &jr, existing_map, sink, Some(seen_thread_ids))?;
        }
    }
    Ok(())
}

fn collect_custom_client_sessions(
    client_id: &str,
    root_path: &Path,
    existing_map: &HashMap<String, ExistingSessionMeta>,
    sink: &mut SessionFlushSink<'_>,
) -> WpResult<()> {
    if !root_path.exists() {
        return Ok(());
    }
    if root_path.is_file() {
        let ext = root_path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if matches!(ext.as_str(), "sqlite" | "sqlite3" | "db") {
            let mut seen = HashSet::new();
            if let Ok(threads) =
                crate::client_registry::read_t3_threads_from_sqlite(root_path, true)
            {
                let clean_db_path = strip_verbatim_prefix(root_path);
                let (eff_mtime, eff_size) =
                    sqlite_db_effective_mtime_size(root_path).unwrap_or((0, 0));
                for th in threads {
                    if !seen.insert(th.thread_id.clone()) {
                        continue;
                    }
                    let source_path = format!("{clean_db_path}#{}", th.thread_id);
                    let mut body_text = String::new();
                    for msg in &th.messages {
                        append_bounded_body(&mut body_text, &msg.text);
                    }
                    if body_text.is_empty() {
                        append_bounded_body(&mut body_text, &th.title);
                    }
                    let preview =
                        truncate_chars(&collapse_whitespace(&body_text), MAX_PREVIEW_CHARS);
                    let updated_at =
                        crate::project_discovery::parse_flexible_timestamp(&th.updated_at)
                            .map(|dt| dt.to_rfc3339());
                    let mut hasher = Sha256::new();
                    hasher.update(th.thread_id.as_bytes());
                    hasher.update(body_text.as_bytes());
                    let row_sha = hex::encode(hasher.finalize());
                    if existing_map
                        .get(&source_path)
                        .is_some_and(|e| is_existing_session_fresh(e, &row_sha))
                    {
                        sink.skipped_unchanged += 1;
                        continue;
                    }
                    let active_hour = derive_active_hour(updated_at.as_deref(), eff_mtime);
                    let token_estimate = estimate_tokens_from_body(&body_text, 0);
                    sink.push(PendingSessionRecord {
                        client_id: client_id.to_string(),
                        external_session_id: th.thread_id,
                        title: truncate_chars(&th.title, MAX_TITLE_CHARS),
                        workspace_path: th.workspace_path,
                        source_path,
                        source_mtime: eff_mtime,
                        source_size: eff_size,
                        source_sha256: row_sha,
                        message_count: th.message_count.max(1),
                        preview,
                        body_text,
                        session_updated_at: updated_at,
                        primary_model: th.model,
                        models_map: BTreeMap::new(),
                        skills_used: Vec::new(),
                        git_branch: th.branch,
                        active_hour,
                        token_estimate,
                    })?;
                }
            }
            return Ok(());
        }
        return collect_custom_single_file(client_id, root_path, existing_map, sink);
    }

    collect_custom_jsonl_dir(client_id, root_path, existing_map, sink, None)
}

fn collect_custom_jsonl_dir(
    client_id: &str,
    dir: &Path,
    existing_map: &HashMap<String, ExistingSessionMeta>,
    sink: &mut SessionFlushSink<'_>,
    seen_ext_ids: Option<&mut HashSet<String>>,
) -> WpResult<()> {
    let mut candidates: Vec<CandidateFile> = Vec::new();
    let walker = WalkDir::new(dir)
        .max_depth(4)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            !matches!(
                name.as_ref(),
                "node_modules"
                    | ".git"
                    | "Cache"
                    | "cache"
                    | "GPUCache"
                    | "blob_storage"
                    | "Code Cache"
                    | "logs"
            )
        });
    for entry in walker.flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        let ext = entry
            .path()
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if !matches!(ext.as_str(), "jsonl" | "json" | "md" | "markdown") {
            continue;
        }
        if client_id == "t3" && ext != "jsonl" {
            continue;
        }
        if let Ok((mtime, size)) = entry_mtime_and_size(&entry) {
            if size > 0 && size <= MAX_DETAIL_FILE_BYTES as i64 {
                candidates.push(CandidateFile {
                    path: entry.path().to_path_buf(),
                    mtime,
                    size,
                });
            }
        }
    }
    candidates.sort_by(|a, b| b.mtime.cmp(&a.mtime).then_with(|| a.path.cmp(&b.path)));
    candidates.truncate(500);

    let mut local_seen = HashSet::new();
    let seen_ref = seen_ext_ids.unwrap_or(&mut local_seen);

    for cand in candidates {
        let Some(ext_id) = cand
            .path
            .file_stem()
            .and_then(|s| s.to_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
        else {
            continue;
        };
        if !seen_ref.insert(ext_id) {
            continue;
        }
        collect_custom_single_file(client_id, &cand.path, existing_map, sink)?;
    }
    Ok(())
}

fn collect_custom_single_file(
    client_id: &str,
    path: &Path,
    existing_map: &HashMap<String, ExistingSessionMeta>,
    sink: &mut SessionFlushSink<'_>,
) -> WpResult<()> {
    let now_secs = now_epoch_secs();
    let (mtime, size) = file_mtime_and_size(path)?;
    if size <= 0 || size > MAX_DETAIL_FILE_BYTES as i64 {
        return Ok(());
    }
    let source_path = strip_verbatim_prefix(path);
    let existing = existing_map.get(&source_path);
    if existing.is_some_and(|e| is_existing_session_meta_fresh(e, mtime, size, now_secs)) {
        sink.skipped_unchanged += 1;
        return Ok(());
    }
    if is_pure_version_upgrade(existing, mtime, size, false) && !sink.try_consume_upgrade_budget() {
        sink.skipped_unchanged += 1;
        return Ok(());
    }
    let sha256 = file_sha256(path)?;
    if existing.is_some_and(|e| is_existing_session_fresh(e, &sha256)) {
        sink.skipped_unchanged += 1;
        return Ok(());
    }

    let file = File::open(path)?;
    let mut limited = file.take((MAX_BODY_BYTES + 8192) as u64);
    let mut bytes = Vec::new();
    limited.read_to_end(&mut bytes)?;
    let raw = String::from_utf8_lossy(&bytes);

    let fallback_id = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("session")
        .to_string();
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();

    let mut title: Option<String> = None;
    let mut workspace_path: Option<String> = None;
    let mut updated_at: Option<String> = None;
    let mut model: Option<String> = None;
    let mut first_user: Option<String> = None;
    let mut msg_count: i64 = 0;
    let mut body_text = String::new();

    if ext == "jsonl" {
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
                if workspace_path.is_none() {
                    workspace_path = val
                        .get("cwd")
                        .or_else(|| val.get("workspace"))
                        .or_else(|| val.get("workspacePath"))
                        .or_else(|| val.get("projectPath"))
                        .and_then(Value::as_str)
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty());
                }
                if title.is_none() {
                    title = val
                        .get("title")
                        .and_then(Value::as_str)
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty());
                }
                if updated_at.is_none() {
                    if let Some(ts) = val
                        .get("timestamp")
                        .or_else(|| val.get("updatedAt"))
                        .and_then(Value::as_str)
                    {
                        updated_at = crate::project_discovery::parse_flexible_timestamp(ts)
                            .map(|dt| dt.to_rfc3339());
                    }
                }
                if model.is_none() {
                    model = val
                        .get("model")
                        .and_then(Value::as_str)
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty());
                }
                let role = val.get("role").and_then(Value::as_str).unwrap_or("");
                if let Some(txt) = extract_generic_json_text(&val) {
                    msg_count += 1;
                    if first_user.is_none()
                        && (role.eq_ignore_ascii_case("user") || role.is_empty())
                    {
                        first_user = Some(txt.clone());
                    }
                    append_bounded_body(&mut body_text, &txt);
                }
            }
        }
    } else if ext == "json" {
        if let Ok(val) = serde_json::from_str::<Value>(&raw) {
            title = val
                .get("title")
                .or_else(|| val.get("name"))
                .and_then(Value::as_str)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            workspace_path = val
                .get("cwd")
                .or_else(|| val.get("projectPath"))
                .or_else(|| val.get("projectHash"))
                .and_then(Value::as_str)
                .map(|s| s.trim().to_string())
                .filter(|s| s.starts_with('/') || s.contains(":\\"));
            if let Some(ts) = val
                .get("lastUpdated")
                .or_else(|| val.get("updatedAt"))
                .or_else(|| val.get("update_time"))
                .and_then(Value::as_str)
            {
                updated_at = crate::project_discovery::parse_flexible_timestamp(ts)
                    .map(|dt| dt.to_rfc3339());
            }
            if let Some(arr) = val
                .get("messages")
                .or_else(|| val.get("history"))
                .and_then(Value::as_array)
            {
                for item in arr {
                    let role = item
                        .get("role")
                        .or_else(|| item.get("type"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if let Some(txt) = extract_generic_json_text(item) {
                        msg_count += 1;
                        if first_user.is_none() && role.eq_ignore_ascii_case("user") {
                            first_user = Some(txt.clone());
                        }
                        append_bounded_body(&mut body_text, &txt);
                    }
                }
            } else if let Some(txt) = extract_generic_json_text(&val) {
                msg_count = 1;
                append_bounded_body(&mut body_text, &txt);
            }
        }
    } else {
        let (_, clean) = split_injected_instructions(&raw);
        title = clean
            .lines()
            .map(str::trim)
            .find(|l| l.starts_with('#'))
            .map(|l| l.trim_start_matches('#').trim().to_string())
            .filter(|s| !s.is_empty());
        append_bounded_body(&mut body_text, &clean);
        msg_count = 1;
    }

    if body_text.trim().is_empty() && title.is_none() {
        return Ok(());
    }
    let resolved_updated = updated_at.or_else(|| {
        (mtime > 0)
            .then(|| Utc.timestamp_opt(mtime, 0).single())
            .flatten()
            .map(|dt| dt.to_rfc3339())
    });
    let resolved_title = title.unwrap_or_else(|| {
        first_user
            .as_deref()
            .map(|s| derive_single_line_title(s, &fallback_id))
            .unwrap_or_else(|| derive_single_line_title(&body_text, &fallback_id))
    });
    let preview = truncate_chars(
        &collapse_whitespace(first_user.as_deref().unwrap_or(&body_text)),
        MAX_PREVIEW_CHARS,
    );
    let mut skills_set = BTreeSet::new();
    collect_skill_slugs_from_text(&body_text, &mut skills_set);
    let mut models_map = BTreeMap::new();
    if let Some(ref m) = model {
        models_map.insert(m.clone(), msg_count.max(1) as u64);
    }
    let active_hour = derive_active_hour(resolved_updated.as_deref(), mtime);
    let token_estimate = estimate_tokens_from_body(&body_text, 0);

    sink.push(PendingSessionRecord {
        client_id: client_id.to_string(),
        external_session_id: fallback_id,
        title: truncate_chars(&resolved_title, MAX_TITLE_CHARS),
        workspace_path,
        source_path,
        source_mtime: mtime,
        source_size: size,
        source_sha256: sha256,
        message_count: msg_count.max(1),
        preview,
        body_text,
        session_updated_at: resolved_updated,
        primary_model: model,
        models_map,
        skills_used: skills_set.into_iter().collect(),
        git_branch: None,
        active_hour,
        token_estimate,
    })?;
    Ok(())
}

fn extract_generic_json_text(val: &Value) -> Option<String> {
    for key in ["text", "content", "message", "summary", "body"] {
        if let Some(v) = val.get(key) {
            if let Some(s) = v.as_str() {
                if !s.trim().is_empty() {
                    return Some(s.trim().to_string());
                }
            } else if let Some(arr) = v.as_array() {
                let mut joined = Vec::new();
                for item in arr {
                    if let Some(s) = item.as_str() {
                        if !s.trim().is_empty() {
                            joined.push(s.trim().to_string());
                        }
                    } else if let Some(s) = item.get("text").and_then(Value::as_str) {
                        if !s.trim().is_empty() {
                            joined.push(s.trim().to_string());
                        }
                    }
                }
                if !joined.is_empty() {
                    return Some(joined.join("\n"));
                }
            }
        }
    }
    None
}

fn load_t3_db_detail(
    db_path: &Path,
    thread_id: &str,
    messages: &mut Vec<SessionMessageDto>,
) -> WpResult<bool> {
    if !db_path.is_file() {
        return Ok(false);
    }
    let threads = crate::client_registry::read_t3_threads_from_sqlite(db_path, true)?;
    let Some(found) = threads.into_iter().find(|t| t.thread_id == thread_id) else {
        return Ok(false);
    };
    for (idx, msg) in found.messages.into_iter().enumerate() {
        let (_, clean) = split_injected_instructions(&msg.text);
        if clean.trim().is_empty() {
            continue;
        }
        messages.push(SessionMessageDto {
            index: idx,
            role: if msg.role.trim().is_empty() {
                "assistant".to_string()
            } else {
                msg.role
            },
            content: clean,
            timestamp: crate::project_discovery::parse_flexible_timestamp(&msg.created_at)
                .map(|dt| dt.to_rfc3339())
                .or(Some(msg.created_at)),
        });
    }
    Ok(true)
}

fn fetch_session_body_text(conn: &Connection, id: &str) -> WpResult<String> {
    conn.query_row("SELECT body_text FROM sessions WHERE id = ?1", [id], |r| {
        r.get::<_, String>(0)
    })
    .map_err(Into::into)
}

pub fn get_session_detail(conn: &Connection, id: &str) -> WpResult<SessionDetailDto> {
    let clean_id = id.trim();
    if clean_id.is_empty() {
        return Err(WpError::Validation(
            "session id must not be empty".to_string(),
        ));
    }

    let row = conn.query_row(
        "SELECT id, client, external_session_id, title, workspace_path, source_path,
                session_updated_at, message_count,
                CASE
                    WHEN parser_version < ?2
                      OR trim(preview) = ''
                      OR ltrim(preview) LIKE '<%'
                      OR lower(ltrim(preview)) LIKE '# agents.md%'
                      OR ltrim(title) LIKE '<%'
                      OR lower(ltrim(title)) LIKE '# agents.md%'
                    THEN substr(body_text, 1, 65536)
                    ELSE ''
                END,
                parser_version, preview
         FROM sessions
         WHERE id = ?1",
        params![clean_id, CURRENT_SESSION_PARSER_VERSION],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, Option<String>>(6)?,
                r.get::<_, i64>(7)?,
                r.get::<_, String>(8)?,
                r.get::<_, i64>(9)?,
                r.get::<_, String>(10)?,
            ))
        },
    );

    let (
        row_id,
        client_raw,
        external_session_id,
        raw_title,
        workspace_path,
        source_path,
        session_updated_at,
        stored_message_count,
        body_prefix,
        parser_version,
        raw_preview,
    ) = match row {
        Ok(v) => v,
        Err(rusqlite::Error::QueryReturnedNoRows) => {
            return Err(WpError::NotFound(format!("session '{clean_id}' not found")));
        }
        Err(err) => return Err(err.into()),
    };

    let client = ClientSource::from_db_str(&client_raw).unwrap_or(ClientSource::Manual);
    let mut injected_instructions = Vec::new();
    let mut messages = Vec::new();
    let mut source_available = true;

    if let Some((db_path_str, thread_id)) = (client == ClientSource::T3
        || client == ClientSource::Manual)
        .then(|| parse_t3_sqlite_source_path(&source_path))
        .flatten()
    {
        if load_t3_db_detail(Path::new(db_path_str), thread_id, &mut messages).unwrap_or(false) {
            source_available = true;
        } else {
            source_available = Path::new(db_path_str).is_file();
            let full_body = fetch_session_body_text(conn, &row_id)?;
            push_fallback_body_detail(
                &full_body,
                session_updated_at.as_deref(),
                &mut injected_instructions,
                &mut messages,
            );
        }
    } else if let Some((db_path_str, conv_id)) = parse_antigravity_db_source_path(&source_path) {
        let db_path = Path::new(db_path_str);
        if db_path.is_file() {
            load_antigravity_db_detail(
                db_path,
                conv_id,
                session_updated_at.as_deref(),
                &mut injected_instructions,
                &mut messages,
            )?;
        } else {
            source_available = false;
            let full_body = fetch_session_body_text(conn, &row_id)?;
            push_fallback_body_detail(
                &full_body,
                session_updated_at.as_deref(),
                &mut injected_instructions,
                &mut messages,
            );
        }
    } else if client == ClientSource::Antigravity {
        let p = Path::new(&source_path);
        if p.is_file() {
            let file = File::open(p)?;
            let mut limited = file.take(MAX_DETAIL_FILE_BYTES as u64);
            let mut bytes = Vec::new();
            limited.read_to_end(&mut bytes)?;
            let content = String::from_utf8_lossy(&bytes).into_owned();
            let (blocks, clean) = split_injected_instructions(&content);
            injected_instructions.extend(blocks);
            if !clean.is_empty() {
                messages.push(SessionMessageDto {
                    index: 0,
                    role: "assistant".to_string(),
                    content: clean,
                    timestamp: session_updated_at.clone(),
                });
            }
        } else {
            source_available = false;
            let full_body = fetch_session_body_text(conn, &row_id)?;
            push_fallback_body_detail(
                &full_body,
                session_updated_at.as_deref(),
                &mut injected_instructions,
                &mut messages,
            );
        }
    } else if client == ClientSource::Claude {
        let p = Path::new(&source_path);
        if p.is_file() {
            load_claude_detail(p, &mut injected_instructions, &mut messages)?;
        } else {
            source_available = false;
            let full_body = fetch_session_body_text(conn, &row_id)?;
            push_fallback_body_detail(
                &full_body,
                session_updated_at.as_deref(),
                &mut injected_instructions,
                &mut messages,
            );
        }
    } else {
        let p = Path::new(&source_path);
        if p.is_file() {
            load_rollout_detail(p, &mut injected_instructions, &mut messages)?;
        } else {
            source_available = false;
            let full_body = fetch_session_body_text(conn, &row_id)?;
            push_fallback_body_detail(
                &full_body,
                session_updated_at.as_deref(),
                &mut injected_instructions,
                &mut messages,
            );
        }
    }

    for (idx, msg) in messages.iter_mut().enumerate() {
        msg.index = idx;
    }

    let (sanitized_title, _, _) = sanitize_stale_session_fields(
        parser_version,
        &raw_title,
        &raw_preview,
        &body_prefix,
        &external_session_id,
    );
    let title = if !has_injected_prefix(&sanitized_title) && !sanitized_title.trim().is_empty() {
        sanitized_title
    } else if let Some(first_msg) = messages.first() {
        derive_single_line_title(&first_msg.content, &external_session_id)
    } else {
        external_session_id.clone()
    };

    let message_count = if !source_available && stored_message_count > 0 {
        stored_message_count as usize
    } else if !messages.is_empty() {
        messages.len()
    } else if !source_available {
        stored_message_count.max(0) as usize
    } else {
        0
    };

    Ok(SessionDetailDto {
        id: row_id,
        client,
        external_session_id,
        title,
        workspace_path,
        source_path,
        session_updated_at,
        message_count,
        injected_instructions,
        messages,
        source_available,
    })
}

fn sanitize_zip_segment(raw: &str, max_len: usize) -> String {
    let mut out = String::with_capacity(raw.len().min(max_len));
    let mut prev_dash = false;
    for ch in raw.chars() {
        let mapped = if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            Some(ch)
        } else {
            Some('-')
        };
        if let Some(c) = mapped {
            if c == '-' {
                if !prev_dash && !out.is_empty() {
                    out.push('-');
                    prev_dash = true;
                }
            } else {
                out.push(c);
                prev_dash = false;
            }
        }
        if out.len() >= max_len {
            break;
        }
    }
    let trimmed = out.trim_matches(|c| c == '-' || c == '.');
    if trimmed.is_empty() {
        "session".to_string()
    } else {
        trimmed.to_string()
    }
}

fn sanitize_zip_filename(raw: &str, max_len: usize) -> String {
    let mut out = String::with_capacity(raw.len().min(max_len));
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.' {
            out.push(ch);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= max_len {
            break;
        }
    }
    let mut clean = out;
    while clean.contains("..") {
        clean = clean.replace("..", ".");
    }
    while clean.starts_with('.') || clean.starts_with('-') {
        clean.remove(0);
    }
    while clean.ends_with('.') || clean.ends_with('-') {
        clean.pop();
    }
    if clean.is_empty() {
        "source.log".to_string()
    } else {
        clean
    }
}

fn render_session_markdown(detail: &SessionDetailDto) -> String {
    let mut md = String::new();
    md.push_str(&format!("# {}\n\n", detail.title));
    md.push_str(&format!("- Client: {}\n", detail.client.as_str()));
    md.push_str(&format!(
        "- External Session ID: {}\n",
        detail.external_session_id
    ));
    if let Some(ref ws) = detail.workspace_path {
        md.push_str(&format!("- Workspace: {ws}\n"));
    }
    if let Some(ref ts) = detail.session_updated_at {
        md.push_str(&format!("- Updated: {ts}\n"));
    }
    md.push_str(&format!("- Messages: {}\n\n", detail.message_count));

    if !detail.injected_instructions.is_empty() {
        md.push_str("<details>\n");
        md.push_str(&format!(
            "<summary>System Instructions ({})</summary>\n\n",
            detail.injected_instructions.len()
        ));
        for (idx, ins) in detail.injected_instructions.iter().enumerate() {
            md.push_str(&format!(
                "### {}. {}\n\n```text\n{}\n```\n\n",
                idx + 1,
                ins.kind,
                ins.content
            ));
        }
        md.push_str("</details>\n\n");
    }

    md.push_str("## Conversation\n\n");
    if detail.messages.is_empty() {
        md.push_str("_(No user or assistant dialogue turns)_\n");
    } else {
        for msg in &detail.messages {
            let ts_part = msg
                .timestamp
                .as_deref()
                .map(|t| format!(" ({t})"))
                .unwrap_or_default();
            md.push_str(&format!(
                "### [{}] {}{}\n\n{}\n\n",
                msg.index + 1,
                msg.role,
                ts_part,
                msg.content
            ));
        }
    }
    md
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ZipManifestSessionEntry {
    id: String,
    client: ClientSource,
    external_session_id: String,
    title: String,
    workspace_path: Option<String>,
    updated_at: Option<String>,
    message_count: usize,
    file_entry: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    raw_entry: Option<String>,
    size_bytes: usize,
    sha256: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ZipManifestRoot {
    kind: &'static str,
    package_version: u32,
    exported_at: String,
    sessions: Vec<ZipManifestSessionEntry>,
}

pub fn export_session_zip(conn: &Connection, id: &str) -> WpResult<SessionExportOutcome> {
    let clean_id = id.trim().to_string();
    if clean_id.is_empty() {
        return Err(WpError::Validation(
            "session id must not be empty".to_string(),
        ));
    }
    export_sessions_zip(conn, &[clean_id])
}

pub fn export_sessions_zip(conn: &Connection, ids: &[String]) -> WpResult<SessionExportOutcome> {
    let mut seen = HashSet::new();
    let mut deduped = Vec::with_capacity(ids.len());
    for raw in ids {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
            deduped.push(trimmed.to_string());
        }
    }
    if deduped.is_empty() {
        return Err(WpError::Validation(
            "ids must contain at least one session id".to_string(),
        ));
    }

    let mut details = Vec::with_capacity(deduped.len());
    for id in &deduped {
        details.push(get_session_detail(conn, id)?);
    }

    let cursor = Cursor::new(Vec::new());
    let mut zip = ZipWriter::new(cursor);
    let base_opts = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .unix_permissions(0o644);

    let mut manifest_sessions = Vec::with_capacity(details.len());

    for (idx, detail) in details.iter().enumerate() {
        let safe_ext = sanitize_zip_segment(&detail.external_session_id, 48);
        let folder = format!("files/{:04}-{safe_ext}", idx + 1);
        let file_entry = format!("{folder}/conversation.json");
        let md_entry = format!("{folder}/conversation.md");

        let conv_json_bytes = serde_json::to_vec_pretty(detail)?;
        let size_bytes = conv_json_bytes.len();
        let sha256 = hex::encode(Sha256::digest(&conv_json_bytes));

        zip.start_file(&file_entry, base_opts)
            .map_err(|e| WpError::Io(e.to_string()))?;
        zip.write_all(&conv_json_bytes)?;

        let md_text = render_session_markdown(detail);
        zip.start_file(&md_entry, base_opts)
            .map_err(|e| WpError::Io(e.to_string()))?;
        zip.write_all(md_text.as_bytes())?;

        let raw_entry = if parse_antigravity_db_source_path(&detail.source_path).is_none() {
            let src_path = Path::new(&detail.source_path);
            if src_path.is_file() {
                if let Ok(meta) = std::fs::metadata(src_path) {
                    let fname = src_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("source.log");
                    let safe_fname = sanitize_zip_filename(fname, 64);
                    let entry_path = format!("{folder}/raw-{safe_fname}");
                    let opts = base_opts.large_file(meta.len() >= u32::MAX as u64);
                    if let Ok(mut file) = File::open(src_path) {
                        zip.start_file(&entry_path, opts)
                            .map_err(|e| WpError::Io(e.to_string()))?;
                        std::io::copy(&mut file, &mut zip)?;
                        Some(entry_path)
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        manifest_sessions.push(ZipManifestSessionEntry {
            id: detail.id.clone(),
            client: detail.client,
            external_session_id: detail.external_session_id.clone(),
            title: detail.title.clone(),
            workspace_path: detail.workspace_path.clone(),
            updated_at: detail.session_updated_at.clone(),
            message_count: detail.message_count,
            file_entry,
            raw_entry,
            size_bytes,
            sha256,
        });
    }

    let manifest = ZipManifestRoot {
        kind: "wp-session-export",
        package_version: 1,
        exported_at: Utc::now().to_rfc3339(),
        sessions: manifest_sessions,
    };
    let manifest_bytes = serde_json::to_vec_pretty(&manifest)?;
    zip.start_file("manifest.json", base_opts)
        .map_err(|e| WpError::Io(e.to_string()))?;
    zip.write_all(&manifest_bytes)?;

    let out_cursor = zip.finish().map_err(|e| WpError::Io(e.to_string()))?;

    let filename = if details.len() == 1 {
        let safe_id = sanitize_zip_segment(&details[0].external_session_id, 48);
        format!("session-{safe_id}.zip")
    } else {
        format!("sessions-export-{}.zip", details.len())
    };

    Ok(SessionExportOutcome {
        filename,
        bytes: out_cursor.into_inner(),
    })
}

#[cfg(test)]
mod tests {
    use super::{
        extract_uuid_suffix, file_sha256, index_sessions, parse_antigravity_db_source_path,
        truncate_chars, HashingReader, SessionSourceRoots, CURRENT_SESSION_PARSER_VERSION,
    };
    use crate::db::open_connection;
    use crate::dto::common::ClientSource;
    use crate::dto::sessions::IndexSessionsRequest;
    use rusqlite::Connection;
    use std::fs::{File, OpenOptions};
    use std::io::{BufReader, Read};
    use std::time::{Duration, SystemTime};
    use tempfile::TempDir;

    #[test]
    fn extract_uuid_suffix_and_truncate_chars_are_utf8_safe() {
        // 1 + 14*3 = 43 bytes -> 43 - 36 = 7 falls inside a 3-byte Chinese char; must NOT panic!
        assert_eq!(
            extract_uuid_suffix("a中文名称测试测试测试测试测试测试"),
            None
        );
        assert_eq!(
            extract_uuid_suffix("中文前缀-11111111-1111-7111-8111-111111111111"),
            Some("11111111-1111-7111-8111-111111111111".to_string())
        );

        let zh = "这是一个非常长的中文标题用于验证安全截断";
        assert_eq!(truncate_chars(zh, 0), "");
        assert_eq!(truncate_chars(zh, 2), "这是");
        assert_eq!(truncate_chars(zh, 3), "这是一");
        let t8 = truncate_chars(zh, 8);
        assert_eq!(t8.chars().count(), 8);
        assert!(t8.ends_with("..."));
    }

    #[test]
    fn parse_antigravity_db_source_path_handles_hash_in_conv_id() {
        assert_eq!(
            parse_antigravity_db_source_path(r"D:\data\conversation_summaries.db#ag#hash-01"),
            Some((r"D:\data\conversation_summaries.db", "ag#hash-01"))
        );
        assert_eq!(
            parse_antigravity_db_source_path(r"D:\data\CONVERSATION_SUMMARIES.DB#ag#hash#02"),
            Some((r"D:\data\CONVERSATION_SUMMARIES.DB", "ag#hash#02"))
        );
        assert_eq!(
            parse_antigravity_db_source_path(r"D:\data\conversation_summaries.db#uuid-1234"),
            Some((r"D:\data\conversation_summaries.db", "uuid-1234"))
        );
        assert_eq!(
            parse_antigravity_db_source_path(r"D:\data\中文路径\conversation_summaries.db#测试#id"),
            Some((r"D:\data\中文路径\conversation_summaries.db", "测试#id"))
        );
        assert_eq!(
            parse_antigravity_db_source_path(r"D:\data\conversation_summaries.db#   "),
            None
        );
        assert_eq!(
            parse_antigravity_db_source_path(r"D:\data\notes.md#ag#hash-01"),
            None
        );
        assert_eq!(
            parse_antigravity_db_source_path(r"D:\data\conversation_summaries.db"),
            None
        );
    }

    #[test]
    fn hashing_reader_matches_file_sha256_for_full_and_partial_reads() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("stream-sample.jsonl");
        let payload = "line-content-alpha-beta-gamma-0123456789\n".repeat(4000);
        std::fs::write(&path, &payload).unwrap();
        let expected = file_sha256(&path).unwrap();

        // Full read through BufReader
        let mut full_reader = BufReader::new(HashingReader::new(File::open(&path).unwrap()));
        let mut sink = Vec::new();
        full_reader.read_to_end(&mut sink).unwrap();
        assert_eq!(sink.len(), payload.len());
        assert_eq!(full_reader.into_inner().finish_hex().unwrap(), expected);

        // Early stop after reading 128 bytes -> finish_hex drains remainder cleanly
        let mut partial_reader =
            BufReader::with_capacity(4096, HashingReader::new(File::open(&path).unwrap()));
        let mut head = [0u8; 128];
        partial_reader.read_exact(&mut head).unwrap();
        assert_eq!(partial_reader.into_inner().finish_hex().unwrap(), expected);
    }

    fn set_mtime_secs_ago(path: &std::path::Path, secs_ago: u64) {
        let ts = SystemTime::now() - Duration::from_secs(secs_ago);
        let f = OpenOptions::new().write(true).open(path).unwrap();
        f.set_modified(ts).unwrap();
    }

    #[test]
    fn chunked_commits_priority_budget_and_antigravity_db_short_circuit() {
        let tmp = TempDir::new().unwrap();
        let conn = open_connection(&tmp.path().join("hub.db")).unwrap();
        let codex_home = tmp.path().join(".codex");
        let codex_sessions = codex_home.join("sessions");
        std::fs::create_dir_all(&codex_sessions).unwrap();

        // 1. Seed 30 Codex rollout files (> FLUSH_BATCH_RECORDS = 25) with staggered mtimes
        for i in 0..30usize {
            let fpath = codex_sessions.join(format!("rollout-{i:02}.jsonl"));
            let line = format!(
                "{{\"timestamp\":\"2026-11-26T10:{:02}:00Z\",\"type\":\"session_meta\",\"payload\":{{\"id\":\"cx-{i:02}\",\"cwd\":\"d:/repo/p\"}}}}\n\
                 {{\"timestamp\":\"2026-11-26T10:{:02}:05Z\",\"type\":\"response_item\",\"payload\":{{\"role\":\"user\",\"content\":[{{\"type\":\"input_text\",\"text\":\"Chunked commit turn {i:02}\"}}]}}}}\n",
                i, i
            );
            std::fs::write(&fpath, line).unwrap();
            set_mtime_secs_ago(&fpath, (600 - i * 10) as u64);
        }

        let roots = SessionSourceRoots {
            codex_home: Some(codex_home.clone()),
            cindy_homes: vec![],
            antigravity_root: None,
            claude_root: None,
            ..SessionSourceRoots::isolated_empty()
        };

        // Initial unlimited run commits across multiple 25-record chunks with exact SHA-256
        let r1 = index_sessions(&conn, &roots, IndexSessionsRequest::default()).unwrap();
        assert_eq!(r1.indexed_files, 30);
        assert_eq!(r1.skipped_unchanged, 0);
        let stored_sha: String = conn
            .query_row(
                "SELECT source_sha256 FROM sessions WHERE external_session_id = 'cx-00'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            stored_sha,
            file_sha256(&codex_sessions.join("rollout-00.jsonl")).unwrap()
        );

        // 2. Downgrade 5 files (cx-01 oldest .. cx-05 newest among the 5) to parser_version = 3
        //    and add 1 brand-new file (cx-new)
        for id in ["cx-01", "cx-02", "cx-03", "cx-04", "cx-05"] {
            conn.execute(
                "UPDATE sessions SET parser_version = 3 WHERE external_session_id = ?1",
                [id],
            )
            .unwrap();
        }
        let brand_new = codex_sessions.join("rollout-new.jsonl");
        std::fs::write(
            &brand_new,
            "{\"timestamp\":\"2026-11-26T12:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"cx-new\"}}\n\
             {\"timestamp\":\"2026-11-26T12:00:05Z\",\"type\":\"response_item\",\"payload\":{\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"Brand new session\"}]}}\n",
        )
        .unwrap();
        set_mtime_secs_ago(&brand_new, 20);

        // Budget of 2 upgrades: brand-new file ALWAYS indexes + ONLY 2 newest v3 (cx-05, cx-04) upgrade!
        let r2 = index_sessions(
            &conn,
            &roots,
            IndexSessionsRequest {
                clients: Some(vec![ClientSource::Codex]),
                max_upgrade_files: Some(2),
            },
        )
        .unwrap();
        assert_eq!(r2.indexed_files, 3);
        assert_eq!(r2.skipped_unchanged, 28);

        let ver_of = |ext_id: &str| -> i64 {
            conn.query_row(
                "SELECT parser_version FROM sessions WHERE external_session_id = ?1",
                [ext_id],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(ver_of("cx-new"), CURRENT_SESSION_PARSER_VERSION);
        assert_eq!(ver_of("cx-05"), CURRENT_SESSION_PARSER_VERSION);
        assert_eq!(ver_of("cx-04"), CURRENT_SESSION_PARSER_VERSION);
        assert_eq!(ver_of("cx-03"), 3);
        assert_eq!(ver_of("cx-02"), 3);
        assert_eq!(ver_of("cx-01"), 3);

        // Next budgeted run upgrades cx-03 and cx-02, leaving cx-01
        let r3 = index_sessions(
            &conn,
            &roots,
            IndexSessionsRequest {
                clients: Some(vec![ClientSource::Codex]),
                max_upgrade_files: Some(2),
            },
        )
        .unwrap();
        assert_eq!(r3.indexed_files, 2);
        assert_eq!(ver_of("cx-03"), CURRENT_SESSION_PARSER_VERSION);
        assert_eq!(ver_of("cx-02"), CURRENT_SESSION_PARSER_VERSION);
        assert_eq!(ver_of("cx-01"), 3);

        // Unlimited manual run upgrades remaining cx-01
        let r4 = index_sessions(&conn, &roots, IndexSessionsRequest::default()).unwrap();
        assert_eq!(r4.indexed_files, 1);
        assert_eq!(ver_of("cx-01"), CURRENT_SESSION_PARSER_VERSION);

        // 3. Antigravity DB short-circuit + budgeted v3->v4 backfill
        let ag_root = tmp.path().join("antigravity");
        std::fs::create_dir_all(&ag_root).unwrap();
        let ag_db = ag_root.join("conversation_summaries.db");
        {
            let ag = Connection::open(&ag_db).unwrap();
            ag.execute_batch(
                "CREATE TABLE conversation_summaries (
                    conversation_id TEXT PRIMARY KEY,
                    title TEXT,
                    preview TEXT,
                    step_count INTEGER,
                    last_modified_time TEXT,
                    workspace_uris TEXT
                );
                CREATE TABLE conversations_fts (
                    conversation_id TEXT,
                    chunk_index INTEGER,
                    workspace TEXT,
                    user_body TEXT,
                    agent_body TEXT
                );",
            )
            .unwrap();
            for i in 1..=4 {
                ag.execute(
                    "INSERT INTO conversation_summaries VALUES (?1, ?2, ?3, 2, ?4, '[]')",
                    rusqlite::params![
                        format!("ag-{i}"),
                        format!("AG Title {i}"),
                        format!("AG Preview {i}"),
                        format!("2026-11-26T10:0{i}:00Z")
                    ],
                )
                .unwrap();
                ag.execute(
                    "INSERT INTO conversations_fts VALUES (?1, 0, '', ?2, 'reply')",
                    rusqlite::params![format!("ag-{i}"), format!("AG Body {i}")],
                )
                .unwrap();
            }
        }
        set_mtime_secs_ago(&ag_db, 30);

        let ag_roots = SessionSourceRoots {
            codex_home: None,
            cindy_homes: vec![],
            antigravity_root: Some(ag_root),
            claude_root: None,
            ..SessionSourceRoots::isolated_empty()
        };
        let ag1 = index_sessions(&conn, &ag_roots, IndexSessionsRequest::default()).unwrap();
        assert_eq!(ag1.indexed_files, 4);

        // Fast-path short-circuit when DB unchanged & all rows v4
        let ag2 = index_sessions(&conn, &ag_roots, IndexSessionsRequest::default()).unwrap();
        assert_eq!(ag2.indexed_files, 0);
        assert_eq!(ag2.skipped_unchanged, 4);

        // Downgrade all 4 AG DB rows to v3 and verify budgeted backfill upgrades newest 2 first
        conn.execute(
            "UPDATE sessions SET parser_version = 3 WHERE client = 'antigravity'",
            [],
        )
        .unwrap();
        let ag3 = index_sessions(
            &conn,
            &ag_roots,
            IndexSessionsRequest {
                clients: Some(vec![ClientSource::Antigravity]),
                max_upgrade_files: Some(2),
            },
        )
        .unwrap();
        assert_eq!(ag3.indexed_files, 2);
        assert_eq!(ag3.skipped_unchanged, 2);
        assert_eq!(ver_of("ag-4"), CURRENT_SESSION_PARSER_VERSION);
        assert_eq!(ver_of("ag-3"), CURRENT_SESSION_PARSER_VERSION);
        assert_eq!(ver_of("ag-2"), 3);
        assert_eq!(ver_of("ag-1"), 3);
    }

    #[test]
    fn indexes_t3_sqlite_and_deduplicates_antigravity_extra_roots() {
        use crate::sessions::get_session_detail;
        use rusqlite::params;
        let tmp = TempDir::new().unwrap();
        let data_root = tmp.path().join("data");
        let conn = open_connection(&data_root.join("hub.db")).unwrap();

        let ag_primary = tmp.path().join("ag_primary");
        let ag_cli = tmp.path().join("antigravity-cli");
        for (dir, ids) in [
            (&ag_primary, vec!["dup-1", "pri-2"]),
            (&ag_cli, vec!["dup-1", "cli-3"]),
        ] {
            std::fs::create_dir_all(dir).unwrap();
            let db = Connection::open(dir.join("conversation_summaries.db")).unwrap();
            db.execute_batch(
                "CREATE TABLE conversation_summaries (
                    conversation_id TEXT PRIMARY KEY,
                    title TEXT,
                    preview TEXT,
                    step_count INTEGER,
                    last_modified_time TEXT,
                    workspace_uris TEXT
                );
                CREATE TABLE conversations_fts (
                    conversation_id TEXT,
                    chunk_index INTEGER,
                    workspace TEXT,
                    user_body TEXT,
                    agent_body TEXT
                );",
            )
            .unwrap();
            for id in ids {
                db.execute(
                    "INSERT INTO conversation_summaries VALUES (?1, ?2, ?3, 1, '2026-12-01T11:00:00Z', '[]')",
                    params![id, format!("Title {id}"), format!("Preview {id}")],
                )
                .unwrap();
                db.execute(
                    "INSERT INTO conversations_fts VALUES (?1, 0, '', ?2, 'answer')",
                    params![id, format!("User {id}")],
                )
                .unwrap();
            }
        }

        let t3_dir = tmp.path().join("t3_userdata");
        std::fs::create_dir_all(&t3_dir).unwrap();
        {
            let tc = Connection::open(t3_dir.join("statev2.sqlite")).unwrap();
            tc.execute_batch(
                "CREATE TABLE projection_projects (project_id TEXT PRIMARY KEY, title TEXT, workspace_root TEXT);
                 CREATE TABLE orchestration_v2_projection_threads (
                    thread_id TEXT PRIMARY KEY, project_id TEXT, title TEXT, default_provider TEXT,
                    payload_json TEXT, created_at TEXT, updated_at TEXT, deleted_at TEXT
                 );
                 CREATE TABLE orchestration_v2_projection_messages (
                    message_id TEXT PRIMARY KEY, thread_id TEXT, role TEXT, search_text TEXT,
                    payload_json TEXT, created_at TEXT
                 );",
            )
            .unwrap();
            tc.execute(
                "INSERT INTO projection_projects VALUES ('p1', 'demo', '/work/demo')",
                [],
            )
            .unwrap();
            tc.execute(
                "INSERT INTO orchestration_v2_projection_threads VALUES
                 ('t3-main', 'p1', 'Fix Sync', 'openai', '{\"branch\":\"main\"}', '2026-12-02T09:00:00Z', '2026-12-02T09:10:00Z', NULL)",
                [],
            )
            .unwrap();
            tc.execute(
                "INSERT INTO orchestration_v2_projection_messages VALUES
                 ('m1', 't3-main', 'user', 'Check multi-client sync', '{\"text\":\"Check multi-client sync\"}', '2026-12-02T09:01:00Z'),
                 ('m2', 't3-main', 'assistant', 'Verified all targets', '{\"text\":\"Verified all targets\"}', '2026-12-02T09:02:00Z')",
                [],
            )
            .unwrap();
        }

        let roots = SessionSourceRoots {
            antigravity_root: Some(ag_primary),
            antigravity_extra_roots: vec![ag_cli],
            t3_userdata_dirs: vec![t3_dir],
            ..SessionSourceRoots::isolated_empty()
        };
        let res = index_sessions(&conn, &roots, IndexSessionsRequest::default()).unwrap();
        assert_eq!(res.indexed_files, 4);

        let ag_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sessions WHERE client = 'antigravity'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            ag_count, 3,
            "duplicate external_session_id across AG roots must deduplicate"
        );

        let t3_id: String = conn
            .query_row(
                "SELECT id FROM sessions WHERE client = 't3' AND external_session_id = 't3-main'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let detail = get_session_detail(&conn, &t3_id).unwrap();
        assert_eq!(detail.messages.len(), 2);
        assert!(detail.messages[0]
            .content
            .contains("Check multi-client sync"));
    }
}
