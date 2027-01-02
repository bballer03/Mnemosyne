# Getting Help with Mnemosyne

Pick the channel that matches what you need.

## I think I found a bug

- **Heap-dump bug** (parser failures, wrong leak/dominator results, OQL crashes) → [open a Heap Dump Bug issue](https://github.com/bballer03/Mnemosyne/issues/new?template=heap_dump_bug.yml)
- **Other bug** (CLI crash, MCP error, install failure, regression) → [open a Bug Report](https://github.com/bballer03/Mnemosyne/issues/new?template=bug_report.yml)

Before filing: check [open and closed issues](https://github.com/bballer03/Mnemosyne/issues?q=is%3Aissue) and confirm you are on the latest release or recent `main`.

## I want to propose a new capability

[Open a Feature Request](https://github.com/bballer03/Mnemosyne/issues/new?template=feature_request.yml). Include the user problem, sketched UX, and acceptance criteria. Cross-check against [`docs/parity/ledger.csv`](../docs/parity/ledger.csv) first.

## I have a question or want to discuss design

Use [GitHub Discussions](https://github.com/bballer03/Mnemosyne/discussions) — not the issue tracker.

## I think I found a security vulnerability

**Do NOT open a public issue.** Use [GitHub Security Advisories](https://github.com/bballer03/Mnemosyne/security/advisories/new). See [`SECURITY.md`](../SECURITY.md) for full policy and supported versions.

## I want to contribute code

1. Read [`ARCHITECTURE.md`](../ARCHITECTURE.md), [`CONTRIBUTING.md`](../CONTRIBUTING.md) and [`docs/parity/NOW.md`](../docs/parity/NOW.md).
2. Follow the working rules in [`CLAUDE.md`](../CLAUDE.md).
3. Open a small PR. Fill the [PR template](PULL_REQUEST_TEMPLATE.md) end-to-end — risk, contract, performance, rollback all matter.

## I want to know what's coming next

- Parity tracker: [`docs/parity/ledger.csv`](../docs/parity/ledger.csv)
- Next step: [`docs/parity/NOW.md`](../docs/parity/NOW.md)
- Recent changes: [`CHANGELOG.md`](../CHANGELOG.md)
