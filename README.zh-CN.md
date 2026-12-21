# game-harness

[English](README.md) | 简体中文 | **给 AI Agent 看**：[AGENTS.md](AGENTS.md) · [llms.txt](llms.txt) · [插件开发 Skill](skills/ogap-adapter-builder/SKILL.md)

开源、游戏无关的 AI 玩家运行基座与通用接入协议（**OGAP — Open Game Agent Protocol v0.2**），让自主 AI 玩家以**真正的独立玩家身份**（去客服化、零预设人设、资源主权防骗）、**全配置驱动模型**与**可验证公平性**进入各类单机与多人游戏，并拥有跨游戏记忆、社交关系与线下聊天能力。

## 核心理念

大多数 AI 玩游戏项目要么深度绑定单一游戏，要么把 AI 当作无状态的单局脚本，缺少“玩家侧基座”与“游戏侧插件”的清晰边界。

`game-harness` 将**玩家**与**游戏**彻底解耦：
- **游戏侧**通过独立的 **OGAP v0.2** 插件（可用任意语言编写，仓库完全独立）提供玩家可见视野、合法动作集与规则校验。
- **基座侧**承载 AI 玩家的**跨游戏身份、四层隔离记忆、按游戏隔离的可演化 Playbook、快慢双脑调度、线下 9 渠道聊天与日程约定**——即使不挂载任何游戏也能持续在线互动。

## 核心架构

1. **通用接入协议（`spec/` + `crates/ogap-protocol` — Apache-2.0）**：
   - 基于 JSON-RPC 2.0 的实时游戏扩展协议（`ogap/handshake`、`ogap/observe`、`ogap/act`、`ogap/cancel`、`ogap/decision_frame`、`ogap/decision_reply`、`ogap/event`、`ogap/action_result`）。
   - 结构化污点隔离（`{ trusted_meta, untrusted_fields }`）、`trace_id` 幂等、CAS `expected_state_version` 交易锁、`modal_lock` / `concurrency_group` 并发仲裁与声明式 `parity_declaration`。
   - 提供机器可读 JSON Schema（[spec/schemas/](spec/schemas/)）与 `ogap-verify` 一致性测试工具，社区开发者（或 AI 编程助手）可快速生成并验证任意语言的适配插件。
2. **三层快慢双脑运行时（`crates/harness-core` + `crates/player-bridge`）**：
   - **慢脑（`SlowBrainProvider`）**：不绑定厂商，支持本地 CLI（自动禁用代码/终端工具）或任意 OpenAI 兼容接口，负责深度思考、社交对话、线下聊天与 Playbook 演化。
   - **快脑（`DecisionBrainProvider`）**：HTTP 长连接低延迟决策接口，在帧 TTL 内从候选 Playbook 与原子动作中快速择优，不确定时通过 `escalate_unknown` 安全交接给慢脑。
   - **三态控制租约、风控与退避保护**：`Fast` / `EscalatingHold` / `SlowOverride` 避免双脑打架；高价值动作限额；重复动作自动指数退避 + 游戏事件实时唤醒。
3. **四层隔离 SQLite 记忆与可演化 Playbook**：
   - Working（会话工作记忆）、Game Procedural（按 `game_id` 严格隔离的 `Playbook` 操作经验，切游戏自动卸载）、Episodic（情景记忆）与跨游戏社交/日程约定。
   - SQLite FTS5 `trigram` 原生支持中英文检索；全链路保留 `Provenance` 来源标记（外部聊天消息永不洗白成高信任经验）。
4. **极简中英双语控制台与 9 渠道线下聊天中枢（`web/` + `crates/harness-gateway`）**：
   - 基于 **`@lobehub/ui`（MIT）** + React 19 + Vite：克制的 4 视图桌面界面（**聊天** / **记忆** / **渠道** / **设置**，底层工程参数、状态快照、日志与原始 JSON 收纳在 `设置 → 开发者`），支持 **中文 / English** 与 **跟随系统 / 深色 / 浅色**。
   - **9 大开放式双向线下渠道**：内置 `本地私聊` + `Telegram`、`Discord`、`飞书 / Lark`、`钉钉`、`企业微信`、`Slack`、`QQ（OneBot v11）`、`通用双向 Webhook`；全部内置 SSRF 域名白名单、云元数据 IP 封禁、密钥脱敏与滑窗限流。
   - 可选 `--mcp` stdio 模式，以及物理隔离的只读观察者遥测与分页因果回放总线。

## 快速开始

```bash
# 1. 运行全量 Rust 单元与集成测试
cargo test --workspace

# 2. 验证内置 Mock 插件的 OGAP v0.2 协议一致性
cargo run -p ogap-verify -- --self-test

# 3. 验证任意第三方外部 OGAP v0.2 游戏插件
cargo run -p ogap-verify -- --ws ws://127.0.0.1:9100

# 4. 复制示例配置与环境变量模板（均在 .gitignore 中，不会被提交）
mkdir -p players
cp config/player.example.json players/player_01.json
cp .env.example .env.local

# 5. 构建 Web 控制台（首次需要）
cd web && pnpm install && pnpm run build && cd ..

# 6. 启动控制台与 9 渠道线下聊天中枢（浏览器访问 http://127.0.0.1:8787）
cargo run -p harness-gateway -- \
  --bind 127.0.0.1:8787 \
  --memory-db players/player_01.sqlite \
  --telemetry-log players/player_01.telemetry.jsonl \
  --player-config players/player_01.json \
  --env-file .env.local \
  --web-dist web/dist

# 7. 启动自主 AI 玩家连接真实 OGAP 插件
cargo run -p player-bridge -- --config players/player_01.json --env-file .env.local
```

## 开源协议拆分说明

本项目刻意将**开放协议层**与**运行时基座层**拆分授权：

| 目录 | 开源协议 | 说明 |
| --- | --- | --- |
| `spec/`、`crates/ogap-protocol/` | **Apache License 2.0**（[spec/LICENSE](spec/LICENSE)） | 任何游戏厂商、独立开发者或社区作者均可自由实现闭源或开源 OGAP 插件，零传染性 |
| `crates/harness-core/`、`crates/harness-gateway/`、`crates/player-bridge/`、`crates/ogap-verify/`、`web/` | **GNU AGPL-3.0-or-later**（[LICENSE](LICENSE)）+ **商业双许可**（[COMMERCIAL.md](COMMERCIAL.md)） | 个人、科研与开源项目免费使用；商业闭源集成或托管服务可通过商业授权豁免 AGPL 开源义务 |

## 第三方开源项目致谢

本项目站在多个优秀宽松协议（MIT / Apache-2.0 / ISC / Public Domain）开源项目之上构建，包括 **`@lobehub/ui` (MIT)**、**React (MIT)**、**Lucide (ISC)**、**Vite (MIT)**、**Tokio (MIT)**、**Axum (MIT)**、**SQLite / rusqlite**、**Serde** 与 **tokio-tungstenite**。完整依赖与许可证清单见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。

## 相关文档

- [spec/PROTOCOL.md](spec/PROTOCOL.md) — OGAP v0.2 协议规范
- [spec/schemas/](spec/schemas/) — 机器可读 JSON Schema
- [docs/DESIGN.md](docs/DESIGN.md) — 架构设计、快慢双脑租约与记忆污点隔离
- [docs/DECISIONS.md](docs/DECISIONS.md) — 架构决策记录（ADR）
- [docs/ROADMAP.md](docs/ROADMAP.md) — 路线图
- [CONTRIBUTING.md](CONTRIBUTING.md) | [SECURITY.md](SECURITY.md) | [COMMERCIAL.md](COMMERCIAL.md)
