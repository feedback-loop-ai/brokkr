use super::{pi64, pstr, MockDb, SqlRes};

pub(crate) const CATALOG_COLUMNS_SQL: &str = "SELECT a.attname, ic.data_type, ic.is_nullable, has_column_privilege(c.oid, a.attnum, 'SELECT')::int FROM pg_catalog.pg_attribute a JOIN pg_catalog.pg_class c ON c.oid = a.attrelid JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace LEFT JOIN information_schema.columns ic ON ic.table_schema = n.nspname AND ic.table_name = c.relname AND ic.column_name = a.attname WHERE n.nspname = current_schema() AND c.relname = $1 AND c.relkind IN ('r', 'p') AND a.attnum > 0 AND NOT a.attisdropped";
pub(crate) const FORMAT_TYPE_COLUMNS_SQL: &str = "SELECT a.attname, format_type(a.atttypid, NULL), CASE WHEN a.attnotnull THEN 'NO' ELSE 'YES' END, has_column_privilege(c.oid, a.attnum, 'SELECT')::int FROM pg_catalog.pg_attribute a JOIN pg_catalog.pg_class c ON c.oid = a.attrelid JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace WHERE n.nspname = current_schema() AND c.relname = $1 AND c.relkind IN ('r', 'p') AND a.attnum > 0 AND NOT a.attisdropped";

fn mock_table_spec(table: &str) -> Option<&'static crate::schema::TableSpec> {
    if table == crate::schema::SCHEMA_META_TABLE.name {
        return Some(&crate::schema::SCHEMA_META_TABLE);
    }
    crate::schema::SchemaKind::ALL
        .into_iter()
        .flat_map(|kind| kind.tables().iter().chain(kind.additive_tables().iter()))
        .find(|spec| spec.name == table)
}

fn mock_pg_check_def(expr: &str) -> String {
    if let Some((lhs, rhs)) = expr.split_once(" OR ") {
        format!("CHECK ((({lhs}) OR ({rhs})))")
    } else {
        format!("CHECK (({expr}))")
    }
}

fn parse_quoted_pg_ident(raw: &str) -> (String, &str) {
    let mut rest = raw
        .trim_start()
        .strip_prefix('"')
        .expect("quoted pg identifier");
    let mut out = String::new();
    loop {
        let pos = rest.find('"').expect("closing quote in pg identifier");
        out.push_str(&rest[..pos]);
        rest = &rest[pos + 1..];
        if let Some(after) = rest.strip_prefix('"') {
            out.push('"');
            rest = after;
        } else {
            return (out, rest);
        }
    }
}

pub(super) fn drop_mock_index(db: &mut MockDb, norm: &str) {
    let target = norm
        .strip_prefix("DROP INDEX IF EXISTS ")
        .expect("DROP INDEX IF EXISTS prefix")
        .trim_end_matches(';')
        .trim();
    let (schema, rest) = parse_quoted_pg_ident(target);
    let after_dot = rest.trim_start().strip_prefix('.').expect("schema.index");
    let (index, _) = parse_quoted_pg_ident(after_dot);
    db.indexes.remove(&(schema.clone(), index.clone()));
    db.index_defs.remove(&(schema, index));
}

pub(super) fn resolved_schema(db: &MockDb, schema_override: Option<&str>) -> Option<String> {
    schema_override
        .map(str::to_string)
        .or_else(|| db.search_path.current_schema())
}

fn exec_identity_query(
    db: &MockDb,
    schema_override: Option<&str>,
    database: &str,
    user: &str,
    norm: &str,
) -> Option<SqlRes> {
    let schema = resolved_schema(db, schema_override);
    if norm == crate::fence::SELECT_SESSION_CONTEXT_SQL {
        return Some(Ok((
            vec![vec![
                Some(database.to_string()),
                schema,
                Some(user.to_string()),
            ]],
            "SELECT 1".into(),
        )));
    }
    if norm == "SELECT current_schema()" {
        return Some(Ok((vec![vec![schema]], "SELECT 1".into())));
    }
    if norm == "SELECT 1 AS brokkr_fence_alive" {
        return Some(Ok((vec![vec![Some("1".into())]], "SELECT 1".into())));
    }
    None
}

pub(super) fn exec_schema(
    db: &mut MockDb,
    schema_override: Option<&str>,
    database: &str,
    user: &str,
    norm: &str,
    params: &[Option<String>],
) -> Option<SqlRes> {
    if let Some(res) = exec_identity_query(db, schema_override, database, user, norm) {
        return Some(res);
    }
    if norm.starts_with("SELECT 1 FROM pg_index ix") {
        let (schema, table, index) = (pstr(params, 0), pstr(params, 1), pstr(params, 2));
        let found = db
            .indexes
            .get(&(schema.to_string(), index.to_string()))
            .is_some_and(|t| t == table);
        let rows = if found {
            vec![vec![Some("1".into())]]
        } else {
            vec![]
        };
        return Some(Ok((rows, "SELECT 1".into())));
    }
    if norm.starts_with("SELECT pg_get_indexdef(i.oid) FROM pg_index ix") {
        let (schema, index) = (pstr(params, 0), pstr(params, 2));
        let rows = db
            .index_defs
            .get(&(schema.to_string(), index.to_string()))
            .map(|def| vec![vec![Some(def.clone())]])
            .unwrap_or_default();
        return Some(Ok((rows, "SELECT".into())));
    }
    if norm == "SELECT has_any_column_privilege(c.oid, 'SELECT')::int FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace WHERE n.nspname = current_schema() AND c.relname = $1 AND c.relkind IN ('r', 'p')" {
        return Some(exec_table_exists(db, pstr(params, 0)));
    }
    if norm == CATALOG_COLUMNS_SQL {
        return Some(exec_catalog_columns(db, pstr(params, 0), true));
    }
    if norm == FORMAT_TYPE_COLUMNS_SQL {
        return Some(exec_catalog_columns(db, pstr(params, 0), false));
    }
    if norm
        .starts_with("SELECT column_name, data_type, is_nullable FROM information_schema.columns")
    {
        return Some(exec_schema_columns(db, pstr(params, 0)));
    }
    if norm.starts_with("SELECT c.conname, pg_get_constraintdef(c.oid) FROM pg_constraint") {
        let table = pstr(params, 0);
        let checks = mock_table_spec(table).map_or(&[][..], |spec| spec.checks);
        let rows = checks
            .iter()
            .filter(|c| {
                !db.omit_checks
                    .contains(&(table.to_string(), c.name.to_string()))
            })
            .map(|c| {
                let def = db
                    .override_check_defs
                    .get(&(table.to_string(), c.name.to_string()))
                    .cloned()
                    .unwrap_or_else(|| mock_pg_check_def(c.expr));
                vec![Some(c.name.to_string()), Some(def)]
            })
            .collect();
        return Some(Ok((rows, "SELECT".into())));
    }
    exec_schema_meta_and_alter(db, schema_override, norm, params)
}

fn exec_schema_meta_and_alter(
    db: &mut MockDb,
    schema_override: Option<&str>,
    norm: &str,
    params: &[Option<String>],
) -> Option<SqlRes> {
    if norm.starts_with("INSERT INTO brokkr_pg_schema_meta") {
        db.schema_meta
            .entry(pstr(params, 0).into())
            .or_insert_with(|| pi64(params, 1));
        return Some(Ok((vec![], "INSERT 0 1".into())));
    }
    if norm == "SELECT version FROM brokkr_pg_schema_meta WHERE component = $1" {
        let rows = db
            .schema_meta
            .get(pstr(params, 0))
            .map(|v| vec![vec![Some(v.to_string())]])
            .unwrap_or_default();
        return Some(Ok((rows, "SELECT".into())));
    }
    if norm == "UPDATE brokkr_pg_schema_meta SET version = $2::integer WHERE component = $1 AND version = $3::integer" {
        let comp = pstr(params, 0);
        let next = pi64(params, 1);
        let prev = pi64(params, 2);
        let affected = if db.schema_meta.get(comp) == Some(&prev) {
            db.schema_meta.insert(comp.into(), next);
            1
        } else {
            0
        };
        return Some(Ok((vec![], format!("UPDATE {affected}"))));
    }
    exec_schema_alter(db, schema_override, norm)
}

fn exec_schema_alter(db: &mut MockDb, schema_override: Option<&str>, norm: &str) -> Option<SqlRes> {
    if norm == "UPDATE brokkr_fence_epochs SET cooldown_until = NULL WHERE cooldown_until = 0" {
        let schema = resolved_schema(db, schema_override).unwrap_or_else(|| "public".into());
        let mut count = 0usize;
        for ((s, _), val) in &mut db.fence_cooldown_until {
            if s == &schema && *val == Some(0) {
                *val = None;
                count += 1;
            }
        }
        return Some(Ok((vec![], format!("UPDATE {count}"))));
    }
    let rest = norm.strip_prefix("ALTER TABLE ")?;
    let parts: Vec<&str> = rest.split_whitespace().collect();
    match parts.as_slice() {
        [table, "ADD", "COLUMN", "IF", "NOT", "EXISTS", column, ..] => {
            db.omit_columns
                .remove(&((*table).to_string(), (*column).to_string()));
            Some(Ok((vec![], "ALTER TABLE".into())))
        }
        [table, "DROP", "CONSTRAINT", "IF", "EXISTS", cname] => {
            db.override_check_defs
                .remove(&((*table).to_string(), (*cname).to_string()));
            Some(Ok((vec![], "ALTER TABLE".into())))
        }
        [table, "ADD", "CONSTRAINT", cname, "CHECK", ..] => {
            db.omit_checks
                .remove(&((*table).to_string(), (*cname).to_string()));
            Some(Ok((vec![], "ALTER TABLE".into())))
        }
        [table, "ALTER", "COLUMN", column, "DROP", "NOT", "NULL"] => {
            db.override_column_meta
                .remove(&((*table).to_string(), (*column).to_string()));
            Some(Ok((vec![], "ALTER TABLE".into())))
        }
        [_, "ALTER", "COLUMN", _, "DROP", "DEFAULT"] => Some(Ok((vec![], "ALTER TABLE".into()))),
        _ => None,
    }
}

fn exec_table_exists(db: &MockDb, table: &str) -> SqlRes {
    if db.omit_tables.contains(table) {
        return Ok((Vec::new(), "SELECT 0".into()));
    }
    let has_select = if db.denied_tables.contains(table) {
        false
    } else if let Some(granted) = db.column_select_grants.get(table) {
        mock_table_spec(table).is_some_and(|spec| {
            spec.columns.iter().any(|c| {
                !db.omit_columns
                    .contains(&(table.to_string(), c.name.to_string()))
                    && granted.contains(c.name)
            })
        })
    } else {
        true
    };
    let readable = u8::from(has_select).to_string();
    Ok((vec![vec![Some(readable)]], "SELECT 1".into()))
}

fn column_has_select(db: &MockDb, table: &str, col: &str) -> bool {
    !db.denied_tables.contains(table)
        && db
            .column_select_grants
            .get(table)
            .is_none_or(|cols| cols.contains(col))
}

fn column_meta(db: &MockDb, table: &str, col: &crate::schema::ColumnSpec) -> (String, String) {
    let key = (table.to_string(), col.name.to_string());
    db.override_column_meta.get(&key).map_or_else(
        || {
            (
                col.col_type.information_schema_type().to_string(),
                col.is_nullable_word().to_string(),
            )
        },
        |(t, n)| (t.clone(), n.clone()),
    )
}

fn table_exposes_info_schema_columns(db: &MockDb, table: &str) -> bool {
    db.table_reference_grants.contains(table) || db.table_insert_grants.contains(table)
}

fn catalog_column_meta(
    db: &MockDb,
    table: &str,
    col: &crate::schema::ColumnSpec,
    use_info_schema: bool,
    readable: bool,
) -> (Option<String>, Option<String>) {
    if use_info_schema {
        if readable || table_exposes_info_schema_columns(db, table) {
            let (ty, null_word) = column_meta(db, table, col);
            (Some(ty), Some(null_word))
        } else {
            (None, None)
        }
    } else {
        let (ty, null_word) = column_meta(db, table, col);
        let key = (table.to_string(), col.name.to_string());
        let ty = db.column_domain_types.get(&key).cloned().unwrap_or(ty);
        (Some(ty), Some(null_word))
    }
}

fn visible_table_columns(db: &MockDb, table: &str) -> Vec<&'static crate::schema::ColumnSpec> {
    if db.omit_tables.contains(table) {
        return Vec::new();
    }
    mock_table_spec(table)
        .map_or(&[][..], |spec| spec.columns)
        .iter()
        .filter(|c| {
            !db.omit_columns
                .contains(&(table.to_string(), c.name.to_string()))
        })
        .collect()
}

fn exec_catalog_columns(db: &MockDb, table: &str, use_info_schema: bool) -> SqlRes {
    let rows = visible_table_columns(db, table)
        .into_iter()
        .map(|c| {
            let readable = column_has_select(db, table, c.name);
            let (ty, null_word) = catalog_column_meta(db, table, c, use_info_schema, readable);
            vec![
                Some(c.name.to_string()),
                ty,
                null_word,
                Some(u8::from(readable).to_string()),
            ]
        })
        .collect();
    Ok((rows, "SELECT".into()))
}

fn exec_schema_columns(db: &MockDb, table: &str) -> SqlRes {
    let exposes_columns = table_exposes_info_schema_columns(db, table);
    let rows = visible_table_columns(db, table)
        .into_iter()
        .filter(|c| exposes_columns || column_has_select(db, table, c.name))
        .map(|c| {
            let (ty, null_word) = column_meta(db, table, c);
            vec![Some(c.name.to_string()), Some(ty), Some(null_word)]
        })
        .collect();
    Ok((rows, "SELECT".into()))
}

pub(super) fn exec_emptiness_probe(db: &MockDb, norm: &str) -> Option<SqlRes> {
    let non_empty = match norm {
        "SELECT 1 FROM brokkr_runs LIMIT 1" => !db.runs.is_empty(),
        "SELECT 1 FROM brokkr_events LIMIT 1" => !db.events.is_empty(),
        "SELECT 1 FROM brokkr_projected_runs LIMIT 1" => !db.proj_runs.is_empty(),
        "SELECT 1 FROM brokkr_projected_events LIMIT 1" => !db.proj_events.is_empty(),
        "SELECT 1 FROM brokkr_queue_entries LIMIT 1" => !db.queue_entries.is_empty(),
        "SELECT 1 FROM brokkr_queue_waits LIMIT 1" => !db.queue_waits.is_empty(),
        "SELECT 1 FROM brokkr_provider_cooldowns LIMIT 1" => !db.cooldowns.is_empty(),
        "SELECT 1 FROM brokkr_worktrees LIMIT 1" => !db.worktrees.is_empty(),
        "SELECT 1 FROM brokkr_queue_latches LIMIT 1" => !db.queue_latches.is_empty(),
        _ => return None,
    };
    let rows = if non_empty {
        vec![vec![Some("1".into())]]
    } else {
        vec![]
    };
    Some(Ok((rows, "SELECT".into())))
}

pub(super) fn exec_ddl_or_lock(
    db: &mut MockDb,
    schema_override: Option<&str>,
    norm: &str,
) -> Option<SqlRes> {
    if norm.starts_with("CREATE INDEX") {
        let missing_priority = norm.contains("brokkr_queue_entries")
            && db
                .omit_columns
                .contains(&("brokkr_queue_entries".into(), "priority".into()));
        if missing_priority {
            return Some(Err((
                "42703".into(),
                "column \"priority\" does not exist".into(),
            )));
        }
        let rest = norm
            .strip_prefix("CREATE INDEX IF NOT EXISTS ")
            .expect("mock CREATE INDEX uses IF NOT EXISTS");
        let name = rest
            .split_whitespace()
            .next()
            .expect("CREATE INDEX names an index");
        let schema =
            resolved_schema(db, schema_override).expect("mock search_path has a current schema");
        db.index_defs
            .entry((schema, name.to_string()))
            .or_insert_with(|| norm.to_string());
        return Some(Ok((vec![], "CREATE INDEX".into())));
    }
    if norm.starts_with("DROP INDEX") {
        drop_mock_index(db, norm);
        return Some(Ok((vec![], "DROP INDEX".into())));
    }
    if norm.starts_with("CREATE OR REPLACE FUNCTION ") {
        return Some(Ok((vec![], "CREATE FUNCTION".into())));
    }
    if norm.starts_with("DROP TRIGGER IF EXISTS ") {
        return Some(Ok((vec![], "DROP TRIGGER".into())));
    }
    if norm.starts_with("CREATE TRIGGER ") {
        return Some(Ok((vec![], "CREATE TRIGGER".into())));
    }
    if let Some(rest) = norm.strip_prefix("CREATE TABLE IF NOT EXISTS ") {
        let table_name = rest
            .split_whitespace()
            .next()
            .expect("CREATE TABLE names a table");
        db.created_tables.insert(table_name.to_string());
        db.omit_tables.remove(table_name);
        return Some(Ok((vec![], "CREATE TABLE".into())));
    }

    if norm.starts_with("LOCK TABLE ") {
        return Some(Ok((vec![], "LOCK TABLE".into())));
    }
    None
}
