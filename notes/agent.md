# Agent contribution workflow

Start changes from a branch based on `main`. Commit and push the branch, then open a pull request targeting `main` for the maintainer to review and merge. Never commit or push changes directly to `main`.

## Source layout

- `src/main.rs`: process entry point and startup.
- `src/config.rs`: YAML configuration and command-line loading.
- `src/server.rs`: MCP server type, capabilities, and protocol handlers.
- `src/adapters/`: source-specific configuration and data access, one module per source.
- `src/tools/`: group MCP handlers by feature (e.g. `conversation.rs`, `memory.rs`). Define one router per feature and combine them in `mod.rs` at server startup.
- `src/types/`: MCP argument and response types, schema definitions, and serialization helpers, grouped by the same features. Keep storage-specific types and business logic in their own modules.
- `src/tests/`: unit tests for internal logic, included from `main.rs` with `#[cfg(test)]`.
- `tests/`: integration tests for externally visible behavior. Run the binary and exercise the MCP interface.

Keep module-local items private. Use plain `pub` for cross-module access, including unit tests.

Use `$1`, `$2`, … for SQLx bind parameters in both SQLite and PostgreSQL queries.
