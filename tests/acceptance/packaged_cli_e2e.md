# Linux CLI package acceptance

Build the matching Linux CLI with `bash scripts/cargo-linux.sh package-linux cli`. Verify its SHA-256 and extract the complete package under `dist/rust-linux/`. Run the packaged workbench test in an isolated account with Node.js and the Playwright browsers installed.

```sh
node scripts/smoke-rust-web.cjs --packaged
```

The test drives the CLI, login, history, events, file policy and terminal lifecycle. Check the actual cases reported in the test log. Run the provider-specific native checks from [the validation guide](../README.md) for model changes, permissions, approvals and stop behavior. Record each client version and whether the client, account and model endpoint were real or synthetic.

Windows verification uses the [Tauri desktop smoke test](../../docs/windows-rust.md). The service test belongs to the Linux CLI package.
