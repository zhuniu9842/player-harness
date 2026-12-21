# Third-Party Open-Source Notices

`game-harness` is built on top of excellent open-source projects. Every third-party dependency used by `game-harness` is permissively licensed (**MIT**, **Apache-2.0**, **ISC**, or **Public Domain**), ensuring full license compatibility with both the **Apache-2.0** protocol crate (`crates/ogap-protocol`) and the **AGPL-3.0-or-later / Commercial** runtime (`crates/harness-*`, `web/`).

---

## Web Console (`web/`)

| Project | License | Role in `game-harness` | Upstream |
| --- | --- | --- | --- |
| **@lobehub/ui** | MIT | Companion Console UI component system & theme tokens (`SideNav`, `AgentAvatar`, `Markdown`, `ActionIcon`, `Segmented`, `ToastHost`) | https://github.com/lobehub/lobe-ui |
| **React / React DOM** | MIT | Web UI rendering framework | https://github.com/facebook/react |
| **Lucide React** | ISC | Minimalist monochrome vector icon set | https://github.com/lucide-icons/lucide |
| **Motion** | MIT | Lightweight animation engine required by `@lobehub/ui` | https://github.com/motiondivision/motion |
| **Vite** | MIT | Frontend bundler & dev server | https://github.com/vitejs/vite |
| **TypeScript** | Apache-2.0 | Static type checking | https://github.com/microsoft/TypeScript |

---

## Rust Runtime & OGAP Protocol (`crates/`)

| Crate / Project | License | Role in `game-harness` | Upstream |
| --- | --- | --- | --- |
| **Tokio** | MIT | Async runtime, timers, subprocess & task orchestration | https://github.com/tokio-rs/tokio |
| **Axum** | MIT | HTTP REST API, WebSocket observer stream, inbound webhook server | https://github.com/tokio-rs/axum |
| **rusqlite** & **SQLite** | MIT / Public Domain | Embedded four-layer memory, FTS5 trigram search, Playbooks, chat history | https://github.com/rusqlite/rusqlite |
| **Serde** & **serde_json** | MIT OR Apache-2.0 | Strict JSON-RPC 2.0 / OGAP v0.2 serialization & validation | https://github.com/serde-rs/serde |
| **tokio-tungstenite** | MIT OR Apache-2.0 | Async WebSocket client & server for OGAP plugins | https://github.com/snapview/tokio-tungstenite |
| **chrono** | MIT OR Apache-2.0 | RFC 3339 timestamps, TTL checks, offline commitment scheduling | https://github.com/chronotope/chrono |
| **tracing** & **tracing-subscriber** | MIT | Structured runtime diagnostics | https://github.com/tokio-rs/tracing |
| **thiserror** | MIT OR Apache-2.0 | Typed error definitions | https://github.com/dtolnay/thiserror |
| **uuid** | MIT OR Apache-2.0 | Idempotent `trace_id` & `session_id` generation | https://github.com/uuid-rs/uuid |
| **async-trait** | MIT OR Apache-2.0 | Async provider trait abstraction (`SlowBrainProvider`, `DecisionBrainProvider`, `OgapPlugin`) | https://github.com/dtolnay/async-trait |
| **http**, **bytes**, **futures-util** | MIT OR Apache-2.0 | Core HTTP types, byte buffers, and async stream combinators | https://github.com/hyperium/http |

---

## Full Transitive Dependency Manifests

Exact resolved versions and cryptographic checksums for all transitive dependencies are locked in [Cargo.lock](Cargo.lock) and [web/pnpm-lock.yaml](web/pnpm-lock.yaml).
