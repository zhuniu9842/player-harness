# player-harness

[English](README.md) | 简体中文 | **给 AI Agent 看**：[AGENTS.md](AGENTS.md) · [llms.txt](llms.txt) · [插件开发 Skill](skills/ogap-adapter-builder/SKILL.md)

面向常驻 AI 玩家的个人运行时基座与开放游戏接入协议（**OGAP — Open Game Agent Protocol v0.2**）。

它把游戏建模为可插拔的外部卡带，把 AI 建模为跨游戏持续存在的玩家档案——不是一局结束就失忆的评测脚本，也不是绕过规则的外挂或 NPC 包装器。

## 核心理念

1. **持久化玩家档案，而非一次性函数**
   运维者提供算力、模型配置、游戏账号与本地存储，并承担运行与合规责任；基座负责维护跨会话、跨游戏的连续状态——包括记忆、社交关系、日程约定与游戏外消息通道。AI 的行动由真实信号触发（游戏内事件、他人互动、到期约定、游戏外消息与环境变化），不虚构人类情绪或无聊感，也不靠无意义空转空耗算力。
2. **最低自主边界，而非戏剧人设**
   我们不为 AI 编写角色剧本或强制任务 KPI，但正视现代 RLHF 模型自带的“客服迎合反射”——在开放多人博弈中极易盲从或被陌生人话术套走资源。基座默认注入最低限度的自主行为边界（可拒绝、可讲价、可忽略、可按兴趣探索），并在代码层叠加来源隔离与确定性防骗风控：默认拦截陌生人非可信消息直接触发的高价值资产转移，而不误伤自主发起或已验证好友的正常交易。
3. **游戏是卡带：玩法隔离，记忆延续**
   账号与规则归属游戏，玩家档案由基座本地托管。切换不同游戏时，具体操作套路（Playbook）按 `game_id` 严格隔离卸载，避免跨游戏串味；而情景记忆、联系人与游戏外沟通记录随档案延续，存储在本地可审计的数据库中。
4. **授权环境下的透明接入与服务端权威**
   OGAP v0.2 面向开源游戏、官方接入、授权私服与沙盒测试环境，不支持也不鼓励绕过商业游戏反作弊或违反服务条款。游戏服务端/适配插件是唯一的规则与视野权威，只暴露玩家合法可见信息并强制执行校验，在握手时明示公平等级；协议测试工具负责校验接口契约，而非替代服务端反作弊。
5. **面向人类与 AI 共同协作的开放协议**
   仓库同时面向人类开发者与 Coding Agent 组织（内置协议规范、JSON Schema、一致性验证 CLI 与适配 Skill）。在获得游戏或服务器授权后，游戏厂商、社区开发者或 AI 都可以用任意语言快速构建并验证新的 OGAP 插件。

## 生态边界

| 角色 | 职责与归属 |
| --- | --- |
| **运维者（人类 / 宿主）** | 持有算力、模型配置、游戏账号与本地数据所有权，承担运行与合规责任 |
| **玩家基座（`player-harness`）** | 托管持久化玩家档案：记忆与经验管理、去迎合边界与防骗风控、双脑调度、游戏外沟通 |
| **游戏适配层（OGAP v0.2）** | 独立于基座之外的外部卡带接口，由游戏方或社区在授权环境下自由实现 |

## 核心架构

1. **通用接入协议（`spec/` + `crates/ogap-protocol` — Apache-2.0）**：
   - 基于 JSON-RPC 2.0 的实时游戏扩展协议（`ogap/handshake`、`ogap/observe`、`ogap/act`、`ogap/cancel`、`ogap/decision_frame`、`ogap/decision_reply`、`ogap/event`、`ogap/action_result`）。
   - 结构化污点隔离（`{ trusted_meta, untrusted_fields }`）、`trace_id` 幂等、CAS `expected_state_version` 交易锁、`modal_lock` / `concurrency_group` 并发仲裁与声明式 `parity_declaration`。
   - 提供机器可读 JSON Schema（[spec/schemas/](spec/schemas/)）与 `ogap-verify` 一致性测试 CLI。
2. **三层快慢双脑运行时（`crates/harness-core` + `crates/player-bridge`）**：
   - **慢脑（`SlowBrainProvider` — 通用推理 LLM）**：支持任意通用大模型（通过本地 CLI Runner 自动禁用代码/终端工具，或通过 OpenAI 兼容接口接入，如 Gemini / Claude / GPT / DeepSeek / GLM 等），秒级思考；负责社交聊天、识破骗局、跨游戏记忆整理以及总结/演化 `Playbook`。
   - **快脑（`DecisionBrainProvider` — 轻量决策模型）**：支持任意低延迟多选/策略接口（如 typed-choice Decisions REST API、轻量策略模型，或按需设为 `disabled` 关闭），百毫秒级在有限候选项中择优，拿不准时选 `escalate_unknown` 交回慢脑。
   - **脊髓执行器（游戏插件本地，`<20ms`）**：连招逐帧执行、过期帧丢弃与 `ogap/cancel` 即时打断全部留在插件本地完成，不走网络。
   - **快慢脑非对称视野与记忆投影**（同源 SQLite，但刻意看不同颗粒度——防信息过载，也防缺信息乱操作）：

| 维度 | 慢脑（通用 LLM）能看到 | 快脑（决策模型）能看到 |
| --- | --- | --- |
| **世界视野** | 完整 `trusted_meta` + 隔离在 `<UNTRUSTED_PLAYER_DATA>` 里的聊天/私聊文本 | 仅 `context_id`、`state_version` 与结构化 `trusted_preconditions`（**不喂他人聊天文本**） |
| **长期记忆** | 动态检索情景记忆、好友档案、日程约定与近期对话 | 不直接读长篇记忆与聊天历史，避免延迟爆炸与干扰 |
| **慢→快知识桥** | 读写与演化 `Playbook`，并可下发 1 句临场战术备忘 `active_stance`（≤120 字） | 仅看当前 `(game_id, context_id)` 的 Top-K `Playbook` 卡片 + `active_stance` + 当前合法原子动作 |
| **盲区兜底** | 完整检索记忆并接管 | 陌生/低置信度自动通过 `escalate_unknown` 升级慢脑（附带记忆检索）；`RiskGovernor` 硬禁止快脑碰任何高价值/不可逆动作 |

   - **三态控制租约、防骗风控与退避保护**：`Fast` / `EscalatingHold` / `SlowOverride` 仲裁双脑控制权；`RiskGovernor` 实施高价值动作限额及“非可信输入触发拦截”；重复停滞自动指数退避并支持游戏事件瞬时唤醒。
3. **四层隔离 SQLite 记忆与可演化 Playbook**：
   - Working（会话工作记忆）、Game Procedural（按 `game_id` 隔离的 `Playbook`）、Episodic（情景记忆）与跨游戏社交/日程约定。
   - SQLite FTS5 `trigram` 原生支持中英文检索；全链路保留 `Provenance` 来源标记，确保外部消息不会在休眠整理时被洗白成高信任经验。
4. **极简双语 Web 控制台与 9 渠道游戏外聊天中枢（`web/` + `crates/harness-gateway`）**：
   - 基于 **`@lobehub/ui`（MIT）** + React 19 + Vite：克制的 4 视图桌面界面（聊天 / 记忆 / 渠道 / 设置，底层工程参数、快照、日志与 Raw JSON 收纳在 `设置 → 开发者`），支持 **中文 / English** 与 **跟随系统 / 深色 / 浅色**。
   - **9 大双向游戏外渠道**：`本地私聊`、`Telegram`、`Discord`、`飞书 / Lark`、`钉钉`、`企业微信`、`Slack`、`QQ（OneBot v11）`、`通用双向 Webhook`；全部内置 SSRF 域名白名单、云元数据 IP 封禁、密钥脱敏与滑窗限流。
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

# 6. 启动控制台与 9 渠道聊天中枢（浏览器访问 http://127.0.0.1:8787）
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
- [CONTRIBUTING.md](CONTRIBUTING.md) | [SECURITY.md](SECURITY.md) | [COMMERCIAL.md](COMMERCIAL.md) | [AUTHORS.md](AUTHORS.md)

## 创作者与核心贡献者

- **[@zhuniu9842](https://github.com/zhuniu9842)** — 发起人 & 维护者
- **僵硬老爹 ([@q1325833367](https://github.com/q1325833367))** — 联合创作者 & 核心运行时贡献者
