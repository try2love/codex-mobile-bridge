# DSH upgrade fixtures

These are unmodified source bytes from this repository's history, used only in
isolated upgrade tests. They are not a production allowlist or a claim that all
Git commits are trusted releases.

- `revision3-host.mjs`: `3ad8f0a:bridge/clients/deepseek/host.mjs`
- `revision11-host.mjs`: `069ba77e:bridge/clients/deepseek/host.mjs`

Tests cover both platform line endings, receipts created by an earlier trusted
installer, and actual legacy installations without receipts that require a
confirmed stopped-host repair. Native DSH processes are never launched.
