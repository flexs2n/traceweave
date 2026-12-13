-- 0001_init_up.sql — PostgreSQL canonical schema mirroring SQLite 0001..0004 (Step 8 T2, SDD §22).
-- Uses native PostgreSQL tsvector + GIN index for lexical search parity with SQLite FTS5.

CREATE TABLE IF NOT EXISTS search_fts (
    entry_id    BIGSERIAL PRIMARY KEY,
    term        TEXT NOT NULL,
    path        TEXT NOT NULL,
    kind        TEXT NOT NULL,
    entity_id   TEXT NOT NULL,
    title       TEXT NOT NULL,
    snapshot_id TEXT NOT NULL,
    term_tsv    TSVECTOR GENERATED ALWAYS AS (to_tsvector('simple', term)) STORED
);

CREATE INDEX IF NOT EXISTS search_fts_tsv_gin ON search_fts USING GIN (term_tsv);
CREATE INDEX IF NOT EXISTS search_fts_snapshot ON search_fts (snapshot_id);

CREATE TABLE IF NOT EXISTS repositories (
    repository_id      TEXT PRIMARY KEY,
    root_path          TEXT NOT NULL UNIQUE,
    canonical_uri      TEXT,
    default_branch     TEXT,
    configuration_hash TEXT NOT NULL,
    limitations_json   TEXT NOT NULL DEFAULT '[]',
    created_at         TEXT NOT NULL,
    updated_at         TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS snapshots (
    snapshot_id        TEXT PRIMARY KEY,
    repository_id      TEXT NOT NULL REFERENCES repositories(repository_id),
    commit_hash        TEXT,
    branch             TEXT,
    snapshot_kind      TEXT NOT NULL,
    is_dirty           BOOLEAN NOT NULL DEFAULT FALSE,
    manifest_hash      TEXT NOT NULL,
    indexer_version    TEXT NOT NULL,
    configuration_hash TEXT NOT NULL,
    status             TEXT NOT NULL,
    created_at         TEXT NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS snapshots_identity
    ON snapshots(repository_id, snapshot_kind, is_dirty, manifest_hash, configuration_hash, indexer_version);

CREATE TABLE IF NOT EXISTS files (
    file_id          TEXT PRIMARY KEY,
    snapshot_id      TEXT NOT NULL REFERENCES snapshots(snapshot_id) ON DELETE CASCADE,
    repository_id    TEXT NOT NULL REFERENCES repositories(repository_id),
    path             TEXT NOT NULL,
    content_hash     TEXT NOT NULL,
    size_bytes       BIGINT NOT NULL,
    language         TEXT,
    binary           BOOLEAN NOT NULL DEFAULT FALSE,
    inclusion        TEXT NOT NULL,
    exclusion_reason TEXT,
    UNIQUE (snapshot_id, path)
);

CREATE TABLE IF NOT EXISTS symbols (
    symbol_id         TEXT PRIMARY KEY,
    repository_id     TEXT NOT NULL REFERENCES repositories(repository_id),
    snapshot_id       TEXT NOT NULL REFERENCES snapshots(snapshot_id) ON DELETE CASCADE,
    file_id           TEXT NOT NULL REFERENCES files(file_id),
    symbol_key        TEXT NOT NULL,
    qualified_name    TEXT NOT NULL,
    kind              TEXT NOT NULL,
    language          TEXT NOT NULL,
    start_line        INTEGER NOT NULL,
    start_column      INTEGER NOT NULL,
    end_line          INTEGER NOT NULL,
    end_column        INTEGER NOT NULL,
    signature_hash    TEXT NOT NULL,
    resolver          TEXT NOT NULL,
    resolution_status TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS symbols_by_snapshot ON symbols(snapshot_id);
CREATE INDEX IF NOT EXISTS symbols_by_qname ON symbols(snapshot_id, qualified_name);
CREATE INDEX IF NOT EXISTS symbols_by_file ON symbols(file_id);

CREATE TABLE IF NOT EXISTS "references" (
    reference_id      TEXT PRIMARY KEY,
    snapshot_id       TEXT NOT NULL REFERENCES snapshots(snapshot_id) ON DELETE CASCADE,
    file_id           TEXT NOT NULL REFERENCES files(file_id),
    source_symbol_id  TEXT REFERENCES symbols(symbol_id),
    target_name       TEXT NOT NULL,
    relationship      TEXT NOT NULL,
    start_line        INTEGER NOT NULL,
    start_column      INTEGER NOT NULL,
    end_line          INTEGER NOT NULL,
    end_column        INTEGER NOT NULL,
    resolution_method TEXT NOT NULL,
    resolution_status TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS references_by_snapshot ON "references"(snapshot_id);
CREATE INDEX IF NOT EXISTS references_by_file ON "references"(file_id);

CREATE TABLE IF NOT EXISTS dependency_edges (
    edge_id            TEXT PRIMARY KEY,
    repository_id      TEXT NOT NULL REFERENCES repositories(repository_id),
    snapshot_id        TEXT NOT NULL REFERENCES snapshots(snapshot_id) ON DELETE CASCADE,
    source_symbol_id   TEXT NOT NULL REFERENCES symbols(symbol_id),
    target_symbol_id   TEXT REFERENCES symbols(symbol_id),
    target_name        TEXT,
    edge_type          TEXT NOT NULL,
    resolution_method  TEXT NOT NULL,
    resolution_status  TEXT NOT NULL,
    confidence         TEXT NOT NULL,
    inferred           BOOLEAN NOT NULL DEFAULT FALSE,
    provenance_ref     TEXT,
    created_at         TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS edges_by_snapshot ON dependency_edges(snapshot_id);
CREATE INDEX IF NOT EXISTS edges_by_target ON dependency_edges(snapshot_id, target_symbol_id);
CREATE INDEX IF NOT EXISTS edges_by_source ON dependency_edges(snapshot_id, source_symbol_id);

CREATE TABLE IF NOT EXISTS index_generations (
    generation_id TEXT PRIMARY KEY,
    repository_id TEXT NOT NULL REFERENCES repositories(repository_id),
    snapshot_id   TEXT NOT NULL REFERENCES snapshots(snapshot_id),
    status        TEXT NOT NULL,
    stats_json    TEXT NOT NULL DEFAULT '{}',
    created_at    TEXT NOT NULL,
    published_at  TEXT
);

CREATE TABLE IF NOT EXISTS active_generations (
    repository_id TEXT PRIMARY KEY REFERENCES repositories(repository_id),
    generation_id TEXT NOT NULL REFERENCES index_generations(generation_id),
    updated_at    TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS evidence_items (
    evidence_id          TEXT PRIMARY KEY,
    repository_id        TEXT NOT NULL REFERENCES repositories(repository_id),
    snapshot_id          TEXT NOT NULL REFERENCES snapshots(snapshot_id),
    source_kind          TEXT NOT NULL,
    authority_tier       SMALLINT NOT NULL,
    file_path            TEXT,
    start_line           INTEGER,
    end_line             INTEGER,
    symbol_id            TEXT,
    content_hash         TEXT NOT NULL,
    excerpt              TEXT NOT NULL,
    freshness_status     TEXT NOT NULL,
    verification_status  TEXT NOT NULL,
    resolution_status    TEXT NOT NULL,
    provenance_json      TEXT NOT NULL DEFAULT '{}',
    created_at           TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS context_bundles (
    bundle_id           TEXT PRIMARY KEY,
    repository_id       TEXT NOT NULL REFERENCES repositories(repository_id),
    snapshot_id         TEXT NOT NULL REFERENCES snapshots(snapshot_id),
    task_query          TEXT NOT NULL,
    budget_tokens       BIGINT NOT NULL,
    used_tokens         BIGINT NOT NULL,
    policy_hash         TEXT NOT NULL,
    bundle_json         TEXT NOT NULL,
    created_at          TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS claims (
    claim_id          TEXT PRIMARY KEY,
    repository_id     TEXT NOT NULL REFERENCES repositories(repository_id),
    memory_type       TEXT NOT NULL,
    title             TEXT NOT NULL,
    summary           TEXT NOT NULL,
    scope             TEXT NOT NULL,
    status            TEXT NOT NULL,
    sharing_policy    TEXT NOT NULL,
    sensitivity       TEXT NOT NULL,
    created_by        TEXT NOT NULL,
    superseded_by     TEXT,
    retraction_reason TEXT,
    created_at        TEXT NOT NULL,
    updated_at        TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS claim_dependencies (
    claim_id        TEXT NOT NULL REFERENCES claims(claim_id) ON DELETE CASCADE,
    depends_on      TEXT NOT NULL,
    depends_on_kind TEXT NOT NULL,
    PRIMARY KEY (claim_id, depends_on, depends_on_kind)
);

CREATE TABLE IF NOT EXISTS claim_conflicts (
    conflict_id     TEXT PRIMARY KEY,
    repository_id   TEXT NOT NULL REFERENCES repositories(repository_id),
    claim_a_id      TEXT NOT NULL REFERENCES claims(claim_id),
    claim_b_id      TEXT NOT NULL REFERENCES claims(claim_id),
    scope           TEXT NOT NULL,
    status          TEXT NOT NULL,
    rationale       TEXT,
    resolved_by     TEXT,
    created_at      TEXT NOT NULL,
    resolved_at     TEXT
);

CREATE TABLE IF NOT EXISTS jobs (
    job_id          TEXT PRIMARY KEY,
    repository_id   TEXT NOT NULL REFERENCES repositories(repository_id),
    job_type        TEXT NOT NULL,
    state           TEXT NOT NULL,
    idempotency_key TEXT NOT NULL,
    payload_json    TEXT,
    retry_count     INTEGER NOT NULL DEFAULT 0,
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL,
    finished_at     TEXT,
    error_code      TEXT,
    error_message   TEXT,
    UNIQUE (repository_id, job_type, idempotency_key)
);

CREATE TABLE IF NOT EXISTS evaluation_runs (
    run_id       TEXT PRIMARY KEY,
    repository_id TEXT NOT NULL REFERENCES repositories(repository_id),
    snapshot_id  TEXT NOT NULL REFERENCES snapshots(snapshot_id),
    suite_name   TEXT NOT NULL,
    suite_hash   TEXT NOT NULL,
    policy_hash  TEXT NOT NULL,
    report_json  TEXT NOT NULL,
    created_at   TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS artifacts (
    content_hash TEXT PRIMARY KEY,
    media_type   TEXT NOT NULL,
    byte_length  BIGINT NOT NULL,
    created_at   TEXT NOT NULL
);

-- Governance tables (mirroring SQLite 0004_team_rbac_audit_up.sql).
CREATE TABLE IF NOT EXISTS workspaces (
    workspace_id TEXT PRIMARY KEY,
    name         TEXT NOT NULL UNIQUE,
    description  TEXT NOT NULL DEFAULT '',
    created_at   TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS workspace_members (
    workspace_id TEXT NOT NULL REFERENCES workspaces(workspace_id) ON DELETE CASCADE,
    actor        TEXT NOT NULL,
    role         TEXT NOT NULL CHECK (role IN ('viewer', 'contributor', 'verifier', 'admin')),
    added_at     TEXT NOT NULL,
    PRIMARY KEY (workspace_id, actor)
);

CREATE TABLE IF NOT EXISTS audit_events (
    event_id     TEXT PRIMARY KEY,
    workspace_id TEXT REFERENCES workspaces(workspace_id) ON DELETE SET NULL,
    actor        TEXT NOT NULL,
    role         TEXT NOT NULL,
    action       TEXT NOT NULL,
    resource     TEXT NOT NULL,
    outcome      TEXT NOT NULL CHECK (outcome IN ('allowed', 'denied', 'error')),
    detail_json  TEXT NOT NULL DEFAULT '{}',
    created_at   TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS audit_events_by_workspace ON audit_events(workspace_id, created_at DESC);
CREATE INDEX IF NOT EXISTS audit_events_by_actor ON audit_events(actor, created_at DESC);
