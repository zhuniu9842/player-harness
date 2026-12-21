# Commercial Licensing & Contributor License Agreement (CLA)

## Split Open-Source Licensing

`player-harness` intentionally separates its open wire protocol from its runtime implementation:

| Scope | License | Purpose |
| --- | --- | --- |
| `spec/` & `crates/ogap-protocol/` | **Apache License 2.0** ([spec/LICENSE](spec/LICENSE)) | Free for anyone — indie developers, AAA game studios, or community adapter authors — to implement OGAP v0.2 adapters in any language, open or closed source. |
| `crates/harness-core/`, `crates/harness-gateway/`, `crates/player-bridge/`, `crates/ogap-verify/`, `web/` | **GNU AGPL-3.0-or-later** ([LICENSE](LICENSE)) **or Commercial License** | Free for personal use, research, and AGPL-compliant open-source projects. A Commercial License waives AGPL-3.0 network-copyleft source-disclosure requirements for proprietary products or commercial hosted services. |

## Obtaining a Commercial License

If you wish to embed, distribute, or operate the `player-harness` runtime (`crates/harness-*`, `crates/player-bridge`, `web/`) inside a closed-source commercial product or proprietary hosted service without AGPL-3.0 obligations, please open an issue or contact the repository maintainers via GitHub.

Note: Implementing an OGAP v0.2 game adapter using `spec/` or `crates/ogap-protocol/` **never** requires a commercial license.

## Contributor License Agreement (CLA)

To preserve the ability to offer both AGPL-3.0 and Commercial licenses cleanly for the core runtime, contributors submitting pull requests to AGPL-licensed directories grant the project maintainers a perpetual, worldwide, non-exclusive, royalty-free copyright and patent license to distribute and sublicense their contributions under both AGPL-3.0 and commercial terms. Contributions to `spec/` and `crates/ogap-protocol/` are licensed purely under Apache-2.0.
