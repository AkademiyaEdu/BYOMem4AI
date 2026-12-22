use std::collections::BTreeMap;

use sqlx::{Postgres, QueryBuilder};

use super::SearchResult;
use crate::{
    adapters::opencode::OpenCode,
    memory::node_path,
    types::search::{SearchArgs, SearchFilters},
};

impl SearchFilters {
    pub fn normalize(&mut self, sources: &BTreeMap<String, OpenCode>) -> SearchResult<()> {
        for (field, values) in [
            ("source", &self.source),
            ("project_id", &self.project_id),
            ("session_id", &self.session_id),
            ("directory", &self.directory),
            ("path", &self.path),
        ] {
            for value in values.iter().flatten() {
                if value.trim().is_empty() || value.contains('\0') {
                    return Err(format!("Invalid {field} filter value").into());
                }
            }
        }
        for source in self.source.iter().flatten() {
            if !sources.contains_key(source) {
                return Err(format!("Unknown conversation source {source:?}").into());
            }
        }
        for path in self.path.iter_mut().flatten() {
            *path = node_path(path)?.to_owned();
        }
        for dir in self.directory.iter_mut().flatten() {
            // OpenCode stores Windows paths with forward slashes even on Windows.
            if dir.as_bytes().get(1) == Some(&b':') || dir.starts_with(r"\\") {
                *dir = dir.replace('\\', "/");
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Rule<'a> {
    Include(&'a [String]),
    Exclude(&'a [String]),
}

pub struct Filters<'a> {
    source: Option<Rule<'a>>,
    project_id: Option<Rule<'a>>,
    session_id: Option<Rule<'a>>,
    directory: Option<Rule<'a>>,
    path: Option<Rule<'a>>,
}

impl<'a> Filters<'a> {
    pub fn new(args: &'a SearchArgs, defaults: &'a SearchFilters) -> SearchResult<Self> {
        let resolve =
            |name: &str, field: fn(&SearchFilters) -> &Option<Vec<String>>| -> SearchResult<_> {
                let include = field(&args.include).as_deref();
                let exclude = field(&args.exclude).as_deref();
                if include.is_some() && exclude.is_some() {
                    return Err(
                        format!("Cannot specify both include.{name} and exclude.{name}").into(),
                    );
                }
                if include.is_some() || exclude.is_some() {
                    if name == "path" && args.memories.is_none() {
                        return Err("Filtering by path requires memories".into());
                    }
                    if name != "path" && args.conversations.is_none() {
                        return Err(format!("Filtering by {name} requires conversations").into());
                    }
                }
                if let Some(values) = include {
                    if values.is_empty() {
                        return Err(format!("include.{name} must not be empty").into());
                    }
                    return Ok(Some(Rule::Include(values)));
                }
                // An explicit [] suppresses the default for this field alone.
                Ok(exclude
                    .or_else(|| field(defaults).as_deref())
                    .filter(|values| !values.is_empty())
                    .map(Rule::Exclude))
            };
        Ok(Self {
            source: resolve("source", |f| &f.source)?,
            project_id: resolve("project_id", |f| &f.project_id)?,
            session_id: resolve("session_id", |f| &f.session_id)?,
            directory: resolve("directory", |f| &f.directory)?,
            path: resolve("path", |f| &f.path)?,
        })
    }

    pub fn apply(&self, sql: &mut QueryBuilder<Postgres>, kind: &str) {
        if kind == "memory" {
            subtree(sql, "c.location->>'path'", self.path);
            return;
        }
        for (column, rule) in [
            ("c.source", self.source),
            ("c.location->>'project_id'", self.project_id),
            ("c.location->>'session_id'", self.session_id),
        ] {
            let (values, suffix) = match rule {
                Some(Rule::Include(values)) => (values, ""),
                // Keep sessions without metadata when excluding named values.
                Some(Rule::Exclude(values)) => (values, " IS NOT TRUE"),
                None => continue,
            };
            sql.push(format_args!(" AND ({column} = ANY("))
                .push_bind(values)
                .push("))")
                .push(suffix);
        }
        subtree(sql, "c.location->>'directory'", self.directory);
    }
}

fn subtree(sql: &mut QueryBuilder<Postgres>, column: &'static str, rule: Option<Rule<'_>>) {
    let (values, op) = match rule {
        Some(Rule::Include(values)) => (values, "EXISTS"),
        Some(Rule::Exclude(values)) => (values, "NOT EXISTS"),
        None => return,
    };
    // Match full segments, including the node itself. Appending one separator also
    // handles filesystem roots and keeps '%' and '_' literal.
    sql.push(format_args!(" AND {op} (SELECT 1 FROM unnest("))
        .push_bind(values)
        .push(format_args!(
            "::text[]) AS f(prefix) WHERE starts_with(rtrim({column}, '/') || '/', rtrim(f.prefix, '/') || '/'))"
        ));
}
