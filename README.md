# BYOMem4AI

<div align="right">

**——Bring Your Own Memory for AI**

</div>

| 简体中文 | [English](./README.en.md) |
| -------- | ------------------------- |

<div align="center">

**我的 AI，我理所应当拥有他的全部记忆，无论换到什么软件，无论换到什么模型**

</div>

BYOMem4AI 是一个可自托管的 [MCP](https://modelcontextprotocol.io/) 服务。你可以让不同的 AI 客户端共用一份长期记忆，也可以把多个会话数据库接到同一个服务上。目前仅支持直接读取 **OpenCode 2** 的会话数据库，其他 AI 客户端的数据库适配还在开发中（欢迎提交 Pull Request 以帮助本项目支持更多 AI 客户端）

## 项目功能

本项目有多种功能，你可以根据自己的需求启用不同的功能

| 功能                                   | 需要配置                                                                                                                |
| -------------------------------------- | ----------------------------------------------------------------------------------------------------------------------- |
| 让 AI 翻阅历史对话、工具调用和用户附件 | AI 客户端的数据库路径（本工具只读取数据）                                                                               |
| 让 AI 记录偏好、维护项目笔记           | 一个 PostgreSQL 15+ 数据库                                                                                              |
| 让 AI 能够按语义或时间查找对话和记忆树 | 一个安装了 [pgvector](https://github.com/pgvector/pgvector) 扩展的 PostgreSQL 数据库，以及兼容 OpenAI 的 Embeddings API |

### AI 客户端基本支持

| 客户端名称 | 支持内容                             | 需要配置                                 |
| ---------- | ------------------------------------ | ---------------------------------------- |
| OpenCode 2 | 直接读取历史对话、工具调用和用户附件 | [SQLite 数据库路径](#历史会话)，无需插件 |

**注：只要你的 AI 客户端支持 MCP 协议，就可以接入 BYOMem4AI，但尚未适配的客户端无法同步自身的历史会话供 AI 检索**

### AI 客户端额外功能

| 客户端名称 | 额外功能                                                                                              | 需要配置                                                                                                              |
| ---------- | ----------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------- |
| OpenCode 2 | 每轮聊天后主动通知服务端更新会话索引<br/>把指定记忆和目录注入到新会话的系统提示词内，压缩上下文后刷新 | 启用 [HTTP 模式](#http-模式)并[安装 OpenCode 2 插件](https://github.com/AkademiyaEdu/BYOMem4AI-opencode2-plugin#安装) |

### MCP 工具

这是 AI 能用的全部工具

| [历史会话工具](#历史会话) | 功能                                                   |
| ------------------------- | ------------------------------------------------------ |
| `read_conversation`       | 按消息 ID 分页读取对话正文和附件信息，省略工具调用。   |
| `get_turn`                | 读取指定消息所在的整轮对话，包括工具参数、输出和错误。 |
| `read_attachment`         | 按用户消息 ID 和附件序号读取原始附件。                 |

| [长期记忆工具](#长期记忆) | 功能                                         |
| ------------------------- | -------------------------------------------- |
| `list_memory`             | 批量浏览目录和节点摘要，可分别指定展开深度。 |
| `read_memory`             | 按路径批量读取节点正文及创建、更新时间。     |
| `create_memory`           | 在根目录或已有节点下创建记忆。               |
| `update_memory`           | 修改摘要，替换、追加或局部编辑正文。         |
| `move_memory`             | 移动或重命名节点及其子树。                   |
| `delete_memory`           | 软删除节点，可递归删除子树。                 |

| [搜索工具](#搜索) | 功能                                                       |
| ----------------- | ---------------------------------------------------------- |
| `search`          | 按语义或时间检索，返回原文片段及对应的消息 ID 或节点路径。 |

## 快速开始

准备好 Rust 和 C 编译器，在仓库根目录安装：

```sh
cargo install --path . --locked
```

也可以用 `nix build .` 构建，程序在 `./result/bin/byomem4ai`

将 [config.example.yaml](./config.example.yaml) 复制为 `config.yaml`：

```sh
cp config.example.yaml config.yaml
```

默认只启用历史会话和 stdio。请按需取消对应配置段的注释，修改后通过 [stdio](#stdio-模式) 或 [HTTP](#http-模式) 接入

### 历史会话

运行 `opencode debug paths db`，将输出填入 `sources.opencode.db_path`

若你需要接入多个 AI 客户端的数据库，可以在 `sources` 下分别配置

### 长期记忆

创建一个 PostgreSQL 15+ 数据库，填写 `memory.database_url`

### 搜索

安装 [pgvector](https://github.com/pgvector/pgvector) 插件，在长期记忆使用的数据库中执行：

```sql
CREATE EXTENSION IF NOT EXISTS vector;
```

你需要一个有 `嵌入模型` 的 API 提供商或自己运行一个 `嵌入模型`，然后填写 `search.base_url`（地址末尾省略 `/embeddings`）、`search.model` 和 `search.api_key`

启动时自动建立索引，默认情况下每 60 秒检查一次记忆变动，若你需要会话增量更新请[安装插件](#ai-客户端额外功能)

### stdio 模式

由 MCP 客户端启动进程，以 OpenCode 2 为例：

```sh
opencode mcp add byomem4ai --global -- byomem4ai --config "$PWD/config.yaml"
```

### HTTP 模式

运行 `byomem4ai generate-token`，将输出的 `sha256:…` 填入 `http.auth.tokens.opencode`，Token 保存好

```sh
byomem4ai --config config.yaml
```

MCP 客户端使用 Streamable HTTP

身份认证头：`Authorization: Bearer <Token>`

### MCP Server Instructions

可以自动注入一些记忆库内的东西（也可以提供软件本身的使用说明）

设置方式：

1. 让 AI 在记忆库中创建提示词节点
2. 将路径依次填入 `mcp.instructions.default`

要为某个 Token 单独配置，请配置 `mcp.instructions.by_token.<名称>`

## 许可证

见 [LICENSE](./LICENSE)
