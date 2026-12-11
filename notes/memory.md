# Long-term memory

Create an empty PostgreSQL 15+ database and add this top-level section to the
YAML file passed to `byomem4ai --config config.yaml`:

```yaml
memory:
  database_url: "postgresql://byomem4ai@localhost:5432/byomem4ai"
```

The server runs embedded SQLx migrations at startup. The database user needs
permission to create tables and functions in the target schema. Both stdio and
HTTP use the same pool. Omit `memory` to run without PostgreSQL or memory tools.
The tree is independent of `sources`; it starts empty.

## Example MCP calls

| Tool | Arguments |
| --- | --- |
| `create_memory` | `{"path":"project","summary":"Projects"}` |
| `create_memory` | `{"path":"project/A","content":"# Project A"}` |
| `list_memory` | `{}` |
| `read_memory` | `{"paths":["project/A","project"]}` |
| `update_memory` | `{"path":"project/A","summary":"Current plan"}` |
| `move_memory` | `{"path":"project/A","destination":"project/B"}` |
| `delete_memory` | `{"path":"project","recursive":true}` |

`list_memory` defaults to `path: "/"` and `depth: 2`. After the first two
calls the directory is:

```json
{
  "[project]": {
    "__summary__": "Projects",
    "__no_content__": true,
    "A": null
  }
}
```

Brackets mean a node has children, even at the depth boundary. Omit brackets
in paths. Strings are summaries; `null` here means no summary. Only nodes
with `__no_content__: true` lack a body. A node can have both a Markdown body
and children. Empty segments, `[name]` and `__name__` are reserved.

- Reads return only the requested bodies, in order. A missing path fails
  the request; an existing node without a body returns `content: null`.
- Creation and moves require an existing parent and an unused destination.
- Updates replace only supplied fields. Omit a field to keep it, or pass
  `null` to clear it. There is no revision history.
- Deletion is soft. A node with children requires `recursive: true`.

## Tests

`cargo test` runs without a database. The integration tests in `tests/memory.rs`
start the compiled server over stdio, each with its own empty PostgreSQL database.
To include them, use a test server with permission to create databases:

```sh
DATABASE_URL=postgresql://localhost/postgres cargo test -- --include-ignored
```
