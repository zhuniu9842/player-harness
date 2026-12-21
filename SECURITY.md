# Security Policy

## Security Architecture

`player-harness` is designed around explicit defense-in-depth boundaries because autonomous AI players interact with untrusted in-game messages, external IM platforms, and local processes:

1. **Taint Separation & Provenance Fencing**:
   - All OGAP v0.2 observations separate `trusted_meta` from `untrusted_fields`.
   - Every memory/social entry persisted in SQLite records its `Provenance` (`SelfObserved`, `ExternalUntrusted`, `VerifiedExternal`), and Sleep Consolidation never promotes `ExternalUntrusted` inputs into trusted Playbooks.
2. **SSRF Protection on External Channels**:
   - Outbound IM/webhook delivery enforces HTTPS by default, explicit host allowlists, and unconditional blocking of cloud metadata endpoints (`169.254.169.254`, `fd00:ec2::254`, etc.).
3. **Secret Redaction & Tool Stripping**:
   - Outbound telemetry, logs, and channel messages scrub API key / bearer token patterns.
   - CLI-backed slow brains receive explicit `disable_tools_args` so coding/shell/filesystem tools are disabled during gameplay.
4. **Read-Only Observer Isolation**:
   - The Observer Telemetry & Replay Bus is physically isolated from player perception paths.

## Supported Versions

| Version | Supported |
| --- | --- |
| `0.2.x` | Yes |
| `< 0.2.0` | No |

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities (such as SSRF bypasses, webhook verification flaws, prompt-to-shell escapes, or credential leaks).

Instead, report vulnerabilities privately via **GitHub Security Advisories** ("Report a vulnerability" in the repository's Security tab) with:
- A clear description of the vulnerability and affected crate/file;
- Minimal reproduction steps or proof-of-concept payload;
- Suggested remediation if available.

We aim to acknowledge reports within 72 hours and coordinate a fix before public disclosure.
