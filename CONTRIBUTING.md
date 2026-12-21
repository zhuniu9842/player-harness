# Contributing to player-harness

Thank you for your interest in contributing to **player-harness** and the **OGAP v0.2** ecosystem!

## Licensing Note (Important)

This repository uses a deliberate license split:
- **`spec/` and `crates/ogap-protocol/`** are licensed under **Apache-2.0**.
- **`crates/harness-*`, `crates/player-bridge/`, `crates/ogap-verify/`, and `web/`** are dual-licensed under **GNU AGPL-3.0-or-later** and a **Commercial License** (see [COMMERCIAL.md](COMMERCIAL.md)).

By opening a pull request to AGPL-licensed directories, you agree to the Contributor License Agreement described in [COMMERCIAL.md](COMMERCIAL.md). Contributions to `spec/` and `crates/ogap-protocol/` are accepted under Apache-2.0.

## Repository Rules (Zero Game-Specific Code)

`player-harness` is strictly **game-agnostic** and **vendor-agnostic**:
- Do **not** commit game-specific rules, copyrighted assets, private-server binaries/opcodes, or game-title adapters into this repository. Game adapters belong in separate repositories speaking [OGAP v0.2](spec/PROTOCOL.md).
- Do **not** hardcode specific LLM vendors, proprietary model IDs, API keys, or personal proxy URLs in source code.

## Local Development Checks

Before opening a pull request, please ensure all checks pass locally:

```bash
# Rust tests & lints
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings

# Protocol self-conformance
cargo run -p ogap-verify -- --self-test

# Web Console typecheck & production build
cd web && pnpm install && pnpm run build
```

## Building a Game Adapter?

You do not need to modify `player-harness` to connect a new game:
1. Read [spec/PROTOCOL.md](spec/PROTOCOL.md) and the JSON Schemas in [spec/schemas/](spec/schemas/).
2. Implement an OGAP v0.2 WebSocket server in any language (Rust, C#, C++, TypeScript, Python, Lua, Go).
3. Validate your adapter with:
   ```bash
   cargo run -p ogap-verify -- --ws ws://127.0.0.1:9100
   ```
