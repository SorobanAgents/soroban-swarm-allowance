# Security Policy

## Reporting a Vulnerability

Please report smart-contract or authorization vulnerabilities privately rather than opening a public GitHub issue.

- **Email:** sparkysolutions10@gmail.com
- **Subject prefix:** `[SECURITY] soroban-swarm-allowance Vulnerability Report`
- **Response target:** Acknowledgment within 48 hours and triage update within 7 business days.

Please include reproduction steps (for example failing `cargo test` cases or Soroban transaction simulation traces), affected entrypoints in `src/lib.rs`, and potential impact.

## Supported Scope

- `SwarmAllowanceContract` storage keys, ancestor-chain freeze/expiry validation (`assert_ancestors_active`), and SEP-41 SAC `transfer_from` budget invariants (`src/lib.rs`).
