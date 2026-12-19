#!/usr/bin/env bash
# D1 offline memory repair: structurally backfill untagged h_mems.
#
# The write invariant (memory-system specification invariant 7) requires every
# persisted h_mem to carry a 5W1H dimension, a dc_type and a dc_source. Rows
# written before the floor landed are backfilled structurally here — no model
# call, no content inference, no durable row deletion. Existing dimensions and
# provenance are preserved; only missing structural fields are filled, using
# the same shapes the current writers emit.
#
# The retired `memory_links` table is dropped only with the explicit
# `--drop-memory-links` flag. Nothing is deleted by default.
#
# Usage:
#   HKASK_DB_PASSPHRASE=... bash kask/scripts/backfill-memory-tags.sh --check
#   HKASK_DB_PASSPHRASE=... bash kask/scripts/backfill-memory-tags.sh
#   HKASK_DB_PASSPHRASE=... bash kask/scripts/backfill-memory-tags.sh --drop-memory-links
#
# Paths (effective settings, same resolution as the runtime):
#   HKASK_CURATOR_DB          default {data_dir}/agents/curator/curator.db
#   HKASK_CURATOR_PRIVATE_DB  default {data_dir}/agents/curator/curator-private.db
#   HKASK_KANBAN_DB           default {data_dir}/mcp/kata-kanban/kanban.db
#   HKASK_DATA_DIR            default ~/.local/share/zed-kask
#
# The editor must be stopped: this is an offline repair. A timestamped
# SQLCipher backup of every mutated database is written under
# {data_dir}/maintenance/ before any write.

set -euo pipefail

DATA_DIR="${HKASK_DATA_DIR:-$HOME/.local/share/zed-kask}"
CURATOR_DB="${HKASK_CURATOR_DB:-$DATA_DIR/agents/curator/curator.db}"
PRIVATE_DB="${HKASK_CURATOR_PRIVATE_DB:-$DATA_DIR/agents/curator/curator-private.db}"
KANBAN_DB="${HKASK_KANBAN_DB:-$DATA_DIR/mcp/kata-kanban/kanban.db}"

UNTAGGED="NOT (json_valid(ontology) AND json_type(ontology, '\$.dimensions') IS 'array' AND COALESCE(json_array_length(ontology, '\$.dimensions'), 0) > 0 AND COALESCE(length(json_extract(ontology, '\$.dc_type')), 0) > 0 AND COALESCE(length(json_extract(ontology, '\$.dc_source')), 0) > 0)"

command -v sqlcipher >/dev/null 2>&1 || {
    echo "sqlcipher is required" >&2
    exit 1
}

if [ -z "${HKASK_DB_PASSPHRASE:-}" ]; then
    printf 'SQLCipher passphrase: ' >&2
    stty -echo
    read -r HKASK_DB_PASSPHRASE
    stty echo
    printf '\n' >&2
fi
# SQL string literal escaping. The value is never placed on a command line.
PASS_SQL=${HKASK_DB_PASSPHRASE//\'/\'\'}

run_sql() {
    local db="$1"
    {
        printf ".bail on\nPRAGMA key = '%s';\n" "$PASS_SQL"
        cat
    } | sqlcipher "$db"
}

run_readonly() {
    local db="$1"
    {
        printf ".bail on\nPRAGMA key = '%s';\nPRAGMA query_only = ON;\n" "$PASS_SQL"
        cat
    } | sqlcipher "file:$db?mode=ro"
}

count_untagged() {
    local db="$1"
    [ -f "$db" ] || {
        echo "missing"
        return 0
    }
    run_readonly "$db" <<SQL | tail -n 1
SELECT count(*) FROM hmems WHERE $UNTAGGED;
SQL
}

count_table() {
    local db="$1" table="$2"
    [ -f "$db" ] || {
        echo "missing"
        return 0
    }
    run_readonly "$db" <<SQL | tail -n 1
SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = '$table';
SQL
}

count_memory_links() {
    local db="$1"
    if [ "$(count_table "$db" memory_links)" = "1" ]; then
        run_readonly "$db" <<'SQL' | tail -n 1
SELECT count(*) FROM memory_links;
SQL
    else
        echo "absent"
    fi
}

report() {
    local label="$1" db="$2"
    printf '%-18s hmems=%-8s untagged=%-8s memory_links=%s\n' \
        "$label" \
        "$(run_readonly "$db" <<'SQL' | tail -n 1
SELECT count(*) FROM hmems;
SQL
)" \
        "$(count_untagged "$db")" \
        "$(count_memory_links "$db")"
}

if [ "${1:-}" = "--check" ]; then
    report curator.db "$CURATOR_DB"
    report curator-private.db "$PRIVATE_DB"
    report kanban.db "$KANBAN_DB"
    exit 0
fi

DROP_MEMORY_LINKS=0
if [ "${1:-}" = "--drop-memory-links" ]; then
    DROP_MEMORY_LINKS=1
elif [ $# -gt 0 ]; then
    echo "unknown argument: $1" >&2
    exit 2
fi

if pgrep -x zed-kask >/dev/null 2>&1 || pgrep -x zed >/dev/null 2>&1; then
    echo "refusing offline repair: the zed-kask editor is running. Stop it and rerun." >&2
    exit 1
fi

STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
BACKUP_DIR="$DATA_DIR/maintenance/memory-backfill-$STAMP"
mkdir -p "$BACKUP_DIR"
chmod 700 "$BACKUP_DIR"

backup_db() {
    local db="$1" name="$2"
    [ -f "$db" ] || return 0
    # SQLCipher has no encrypted `.backup`; with the editor stopped an offline
    # file copy is the consistent snapshot. Carry WAL/SHM alongside so the
    # backup opens with every committed page.
    cp -p "$db" "$BACKUP_DIR/$name"
    [ ! -f "$db-wal" ] || cp -p "$db-wal" "$BACKUP_DIR/$name-wal"
    [ ! -f "$db-shm" ] || cp -p "$db-shm" "$BACKUP_DIR/$name-shm"
    chmod 600 "$BACKUP_DIR/$name" "$BACKUP_DIR/$name-wal" "$BACKUP_DIR/$name-shm" 2>/dev/null || true
    local source_count backup_count
    source_count="$(run_readonly "$db" <<'SQL' | tail -n 1
SELECT count(*) FROM hmems;
SQL
)"
    backup_count="$(run_readonly "$BACKUP_DIR/$name" <<'SQL' | tail -n 1
SELECT count(*) FROM hmems;
SQL
)"
    if [ "$source_count" != "$backup_count" ]; then
        echo "backup verification failed for $db" >&2
        exit 1
    fi
}

backup_db "$CURATOR_DB" curator.db
backup_db "$PRIVATE_DB" curator-private.db
backup_db "$KANBAN_DB" kanban.db

# Shared structural expressions: preserve a valid existing value, otherwise
# fill the field with the current writer's shape.
BASE="CASE WHEN json_valid(ontology) AND json_type(ontology) = 'object' THEN ontology ELSE '{}' END"
DIMS_PRESENT="json_valid(ontology) AND json_type(ontology, '\$.dimensions') = 'array' AND COALESCE(json_array_length(ontology, '\$.dimensions'), 0) > 0"
TYPE_PRESENT="json_valid(ontology) AND COALESCE(length(json_extract(ontology, '\$.dc_type')), 0) > 0"
SOURCE_PRESENT="json_valid(ontology) AND COALESCE(length(json_extract(ontology, '\$.dc_source')), 0) > 0"

# curator.db and curator-private.db: distillation watermarks, skill-use
# incidents, goal projections, and state/assertion knowledge.
apply_curator_db() {
    local db="$1"
    [ -f "$db" ] || return 0
    run_sql "$db" <<SQL
BEGIN IMMEDIATE;

UPDATE hmems SET ontology = json_set(
    $BASE,
    '\$.dimensions', CASE WHEN $DIMS_PRESENT THEN json(json_extract(ontology, '\$.dimensions')) ELSE json('["how","when"]') END,
    '\$.dc_type', CASE WHEN $TYPE_PRESENT THEN json_extract(ontology, '\$.dc_type') ELSE 'pko:StepExecution' END,
    '\$.dc_source', CASE WHEN $SOURCE_PRESENT THEN json_extract(ontology, '\$.dc_source') ELSE 'curator-mcp:distillation' END,
    '\$.pko_procedure', 'distillation',
    '\$.pko_step', 'distilled_through'
) WHERE entity LIKE 'curator:distilled:%' AND $UNTAGGED;

UPDATE hmems SET ontology = json_set(
    $BASE,
    '\$.dimensions', CASE WHEN $DIMS_PRESENT THEN json(json_extract(ontology, '\$.dimensions')) ELSE json('["what"]') END,
    '\$.dc_type', CASE WHEN $TYPE_PRESENT THEN json_extract(ontology, '\$.dc_type') ELSE 'SEPIO:0000001' END,
    '\$.dc_source', CASE WHEN $SOURCE_PRESENT THEN json_extract(ontology, '\$.dc_source') ELSE 'curator-mcp:skill-use-issue:' || substr(entity, length('skill_use_issue:') + 1) END
) WHERE entity LIKE 'skill_use_issue:%' AND $UNTAGGED;

UPDATE hmems SET ontology = json_set(
    $BASE,
    '\$.dimensions', CASE WHEN $DIMS_PRESENT THEN json(json_extract(ontology, '\$.dimensions')) ELSE json('["what","when"]') END,
    '\$.dc_type', CASE WHEN $TYPE_PRESENT THEN json_extract(ontology, '\$.dc_type') ELSE 'dcmitype:Dataset' END,
    '\$.dc_source', CASE WHEN $SOURCE_PRESENT THEN json_extract(ontology, '\$.dc_source') ELSE 'kask-bridge:goal-projection' END
) WHERE entity LIKE 'curator:goal:%' AND $UNTAGGED;

UPDATE hmems SET ontology = json_set(
    $BASE,
    '\$.dimensions', CASE WHEN $DIMS_PRESENT THEN json(json_extract(ontology, '\$.dimensions')) ELSE json('["what"]') END,
    '\$.dc_type', CASE WHEN $TYPE_PRESENT THEN json_extract(ontology, '\$.dc_type') ELSE 'SEPIO:0000001' END,
    '\$.dc_source', CASE
        WHEN $SOURCE_PRESENT THEN json_extract(ontology, '\$.dc_source')
        WHEN json_valid(value) AND json_type(value, '\$.source_thread') = 'text'
            THEN 'curator-mcp:distillation:' || json_extract(value, '\$.source_thread')
        ELSE 'curator:backfill:d1'
    END
) WHERE entity NOT LIKE 'curator:%'
  AND entity NOT LIKE 'skill_use_issue:%'
  AND $UNTAGGED;

UPDATE hmems SET ontology = json_set(
    $BASE,
    '\$.dimensions', CASE WHEN $DIMS_PRESENT THEN json(json_extract(ontology, '\$.dimensions')) ELSE json('["what"]') END,
    '\$.dc_type', CASE WHEN $TYPE_PRESENT THEN json_extract(ontology, '\$.dc_type') ELSE 'SEPIO:0000001' END,
    '\$.dc_source', CASE WHEN $SOURCE_PRESENT THEN json_extract(ontology, '\$.dc_source') ELSE 'curator:backfill:d1' END
) WHERE entity LIKE 'curator:%'
  AND entity NOT LIKE 'curator:distilled:%'
  AND entity NOT LIKE 'curator:goal:%'
  AND $UNTAGGED;

COMMIT;
SQL
}

apply_curator_db "$CURATOR_DB"
apply_curator_db "$PRIVATE_DB"

# kanban.db: the changes-counter row uses the kanban procedure shape.
if [ -f "$KANBAN_DB" ]; then
    run_sql "$KANBAN_DB" <<SQL
BEGIN IMMEDIATE;
UPDATE hmems SET ontology = json_set(
    $BASE,
    '\$.dimensions', CASE WHEN $DIMS_PRESENT THEN json(json_extract(ontology, '\$.dimensions')) ELSE json('["how","when"]') END,
    '\$.dc_type', CASE WHEN $TYPE_PRESENT THEN json_extract(ontology, '\$.dc_type') ELSE 'pko:StepExecution' END,
    '\$.dc_source', CASE WHEN $SOURCE_PRESENT THEN json_extract(ontology, '\$.dc_source') ELSE 'kanban:changes-counter' END,
    '\$.pko_procedure', 'kanban',
    '\$.pko_step', 'changes-counter'
) WHERE $UNTAGGED;
COMMIT;
SQL
fi

remaining=0
for db in "$CURATOR_DB" "$PRIVATE_DB" "$KANBAN_DB"; do
    count="$(count_untagged "$db")"
    if [ "$count" != "0" ] && [ "$count" != "missing" ]; then
        remaining=1
    fi
done
if [ "$remaining" -ne 0 ]; then
    echo "backfill incomplete: untagged rows remain (backup: $BACKUP_DIR)" >&2
    exit 1
fi

if [ "$DROP_MEMORY_LINKS" -eq 1 ]; then
    for db in "$CURATOR_DB" "$PRIVATE_DB" "$KANBAN_DB"; do
        [ -f "$db" ] || continue
        run_sql "$db" <<'SQL'
DROP TABLE IF EXISTS memory_links;
SQL
    done
    echo "dropped retired memory_links tables"
fi

echo "backfill complete; backup: $BACKUP_DIR"
report curator.db "$CURATOR_DB"
report curator-private.db "$PRIVATE_DB"
report kanban.db "$KANBAN_DB"