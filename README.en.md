# BYOMem4AI

<div align="right">

**— Bring Your Own Memory for AI**

</div>

| [简体中文](./README.md) | English |
| ----------------------- | ------- |

<div align="center">

**It’s my AI. I should own all its memories, no matter which app or model I switch to.**

</div>

BYOMem4AI is a self-hosted [MCP](https://modelcontextprotocol.io/) server. You can share long-term memory across AI clients and connect multiple conversation databases to a single server. So far, **OpenCode 2** is the only client whose conversation database BYOMem4AI can read directly. Adapters for other AI clients are in the works, and pull requests are welcome!

## Features

You can enable just the features you need.

| Feature                                                                         | What you need                                                                                                       |
| ------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------- |
| Let your AI look through past conversations, tool calls, and files you attached | The path to your AI client’s database. BYOMem4AI opens it in read-only mode.                                        |
| Let your AI remember your preferences and maintain project notes                | A PostgreSQL 15+ database                                                                                           |
| Search conversations and the memory tree by topic or time range                 | A PostgreSQL database with [pgvector](https://github.com/pgvector/pgvector) and an OpenAI-compatible embeddings API |

### Basic AI client support

| AI client  | What’s supported                                                      | Setup                                                                      |
| ---------- | --------------------------------------------------------------------- | -------------------------------------------------------------------------- |
| OpenCode 2 | Direct access to past conversations, tool calls, and user attachments | Set the [SQLite database path](#conversation-history). No plugin required. |

**Any AI client that supports MCP can connect to BYOMem4AI. But until there’s an adapter for that client, it can’t sync its own conversation history for your AI to search.**

### Extra features for AI clients

| AI client  | Extra features                                                                                                                                                                             | Setup                                                                                                                                                               |
| ---------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| OpenCode 2 | Notify the server to update the conversation index after each turn.<br/>Add selected memories and catalogs to the system prompt in new sessions and refresh them after context compaction. | Enable [HTTP mode](#http-mode) and [install the OpenCode 2 plugin](https://github.com/AkademiyaEdu/BYOMem4AI-opencode2-plugin/blob/main/README.en.md#installation). |

### MCP tools

Here’s the full list of tools available to your AI.

| [Conversation history tools](#conversation-history) | What they do                                                                                    |
| --------------------------------------------------- | ----------------------------------------------------------------------------------------------- |
| `read_conversation`                                 | Page through messages and attachment details using message IDs, skipping tool calls.            |
| `get_turn`                                          | Read the entire turn containing a given message, including tool arguments, outputs, and errors. |
| `read_attachment`                                   | Retrieve an original attachment by user message ID and attachment index.                        |

| [Long-term memory tools](#long-term-memory) | What they do                                                                                           |
| ------------------------------------------- | ------------------------------------------------------------------------------------------------------ |
| `list_memory`                               | Browse several directories and their node summaries at once, with a separate depth for each directory. |
| `read_memory`                               | Read multiple nodes by path and see when each was created and last updated.                            |
| `create_memory`                             | Create a node at the root or under an existing node.                                                   |
| `update_memory`                             | Change the summary, replace or append to the body, or edit specific passages.                          |
| `move_memory`                               | Move or rename a node along with its subtree.                                                          |
| `delete_memory`                             | Soft-delete a node, optionally including all its descendants.                                          |

| [Search tool](#search) | What it does                                                                                            |
| ---------------------- | ------------------------------------------------------------------------------------------------------- |
| `search`               | Run a semantic search or filter by time. Each result includes an excerpt and a message ID or node path. |

## Quick start

With Rust and a C compiler installed, run this from the repository root:

```sh
cargo install --path . --locked
```

You can also build with `nix build .`. The executable will be at `./result/bin/byomem4ai`.

Copy [config.example.yaml](./config.example.yaml) to `config.yaml`:

```sh
cp config.example.yaml config.yaml
```

By default, only conversation history is enabled, and the server uses stdio. Uncomment the sections you need, then connect over [stdio](#stdio-mode) or [HTTP](#http-mode).

### Conversation history

Run `opencode debug paths db` and set `sources.opencode.db_path` to the path it prints.

To connect databases from multiple AI clients, add a separate entry for each under `sources`.

### Long-term memory

Create a PostgreSQL 15+ database and set `memory.database_url` to its connection URL.

### Search

Install [pgvector](https://github.com/pgvector/pgvector), then run the following in the database you use for long-term memory:

```sql
CREATE EXTENSION IF NOT EXISTS vector;
```

You can use an embeddings API provider or run your own embedding model. Set `search.base_url` (without the trailing `/embeddings`), `search.model`, and `search.api_key`.

BYOMem4AI builds the index at startup and checks for changes to long-term memory every 60 seconds by default. For incremental updates to the conversation index, [install the plugin](#extra-features-for-ai-clients).

### stdio mode

Your MCP client starts the server for you. For example, with OpenCode 2:

```sh
opencode mcp add byomem4ai --global -- byomem4ai --config "$PWD/config.yaml"
```

### HTTP mode

Run `byomem4ai generate-token`. Copy the `sha256:…` value into `http.auth.tokens.opencode` and save the original token for your client.

```sh
byomem4ai --config config.yaml
```

Use Streamable HTTP in your MCP client.

Authorization header: `Authorization: Bearer <Token>`

### MCP Server Instructions

BYOMem4AI can send selected memories to your AI as MCP server instructions. These can include tips on using BYOMem4AI itself.

1. Ask your AI to create memory nodes containing the instructions.
2. List their paths in `mcp.instructions.default` in the order you want them to appear.

To set different instructions for a particular token, use `mcp.instructions.by_token.<name>`.

## LICENSE

See [LICENSE](./LICENSE).
