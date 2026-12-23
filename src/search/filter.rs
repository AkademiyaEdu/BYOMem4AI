use std::collections::BTreeMap;

use sqlx::{Postgres, QueryBuilder};

use super::SearchResult;
use crate::{
    adapters::opencode::OpenCode,
    memory::node_path,
    types::{
        conversation::ConversationFilters,
        search::{SearchArgs, SearchFilters},
    },
};

impl SearchFilters {
    pub fn normalize(&mut self, sources: &BTreeMap<String, OpenCode>) -> SearchResult<()> {
        self.conversations.normalize(sources)?;
        for path in self.path.iter_mut().flatten() {
            if path.trim().is_empty() || path.contains('\0') {
                return Err("Invalid path filter value".into());
            }
            *path = node_path(path)?.to_owned();
        }
        Ok(())
    }
}

impl ConversationFilters {
    pub fn normalize(&mut self, sources: &BTreeMap<String, OpenCode>) -> SearchResult<()> {
        for (field, values) in [
            ("source", &self.source),
            ("project_id", &self.project_id),
            ("session_id", &self.session_id),
            ("directory", &self.directory),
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
pub enum Rule<'a> {
    Include(&'a [String]),
    Exclude(&'a [String]),
}

pub struct Filters<'a> {
    source: Option<Rule<'a>>,
    pub project_id: Option<Rule<'a>>,
    pub session_id: Option<Rule<'a>>,
    pub directory: Option<Rule<'a>>,
    path: Option<Rule<'a>>,
}

fn resolve<'a>(
    name: &str,
    include: Option<&'a [String]>,
    exclude: Option<&'a [String]>,
    default: Option<&'a [String]>,
    enabled: bool,
) -> SearchResult<Option<Rule<'a>>> {
    if include.is_some() && exclude.is_some() {
        return Err(format!("Cannot specify both include.{name} and exclude.{name}").into());
    }
    if !enabled && (include.is_some() || exclude.is_some()) {
        let kind = if name == "path" {
            "memories"
        } else {
            "conversations"
        };
        return Err(format!("Filtering by {name} requires {kind}").into());
    }
    if let Some(values) = include {
        if values.is_empty() {
            return Err(format!("include.{name} must not be empty").into());
        }
        return Ok(Some(Rule::Include(values)));
    }
    // An explicit [] suppresses the default for this field alone.
    Ok(exclude
        .or(default)
        .filter(|values| !values.is_empty())
        .map(Rule::Exclude))
}

impl<'a> Filters<'a> {
    pub fn new(args: &'a SearchArgs, defaults: &'a SearchFilters) -> SearchResult<Self> {
        let mut filters = Self::conversations(
            &args.include.conversations,
            &args.exclude.conversations,
            Some(&defaults.conversations),
            args.conversations.is_some(),
        )?;
        filters.path = resolve(
            "path",
            args.include.path.as_deref(),
            args.exclude.path.as_deref(),
            defaults.path.as_deref(),
            args.memories.is_some(),
        )?;
        Ok(filters)
    }

    pub fn conversations(
        include: &'a ConversationFilters,
        exclude: &'a ConversationFilters,
        defaults: Option<&'a ConversationFilters>,
        enabled: bool,
    ) -> SearchResult<Self> {
        let resolve = |name, field: fn(&ConversationFilters) -> &Option<Vec<String>>| {
            resolve(
                name,
                field(include).as_deref(),
                field(exclude).as_deref(),
                defaults.and_then(|d| field(d).as_deref()),
                enabled,
            )
        };
        Ok(Self {
            source: resolve("source", |f| &f.source)?,
            project_id: resolve("project_id", |f| &f.project_id)?,
            session_id: resolve("session_id", |f| &f.session_id)?,
            directory: resolve("directory", |f| &f.directory)?,
            path: None,
        })
    }

    pub fn allows_source(&self, source: &str) -> bool {
        match self.source {
            Some(Rule::Include(ids)) => ids.iter().any(|id| id == source),
            Some(Rule::Exclude(ids)) => ids.iter().all(|id| id != source),
            None => true,
        }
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
