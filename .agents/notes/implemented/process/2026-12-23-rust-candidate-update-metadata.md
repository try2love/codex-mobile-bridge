# Agent Note: Rust 候选包更新元数据合同

Status: implemented

## Problem

Rust Windows、Linux 和 macOS 候选包已经有独立的归档与 SHA-256 sidecar，但没有统一记录产品身份、版本、平台、架构和安装事务协议的候选 manifest。旧 `bridge-update.json` 签名器只理解 Electron/NSIS/DMG/Deb/AppImage 正式资产，直接复用会把未签名 Rust ZIP 误当作可安装更新。

## Decision

新增 `scripts/package-rust-update-manifest.cjs`。它扫描 Rust desktop archive、要求每个归档有匹配的 `.sha256` sidecar，重新计算摘要和大小，并生成 `rust-update-candidate.json` 及其 sidecar。manifest 固定声明 `runtime: rust-tauri`、`channel: candidate`、`installProtocol: rust-preview-transaction-v2`、`signed: false` 和 `updaterReady: false`；不读取签名私钥、不生成 `bridge-update.json`，也不修改桌面运行时。

正式 `desktop.yml` 的 Rust Windows/Linux/macOS jobs 都生成该候选 manifest 并上传；旧 `package`、签名器和正式 updater 继续只消费 legacy 资产。

## Verification

`tests/rust-update-manifest.test.cjs` 覆盖多平台资产排序、产品 identifier、sidecar 缺失、摘要篡改和 manifest 自身摘要；与 Windows packaging contracts 合计 10 项通过。`js-yaml` 解析 workflow 通过；Rust candidate metadata 静态合同确认不含签名入口。

## Alternatives considered

直接修改旧 `sign-update.cjs` 会把 Rust 候选和已发布 Electron 资产混在同一签名 schema，破坏历史 updater；直接让 Tauri 读取该候选 manifest 会绕过签名和用户确认。因此先建立明确的 unsigned candidate 格式，待 installer、签名、发布来源 attestation 和回滚验收完成后再接入 updater。

## Consequences

三平台 Rust artifact 有统一、可审计的离线候选元数据。[桌面签名下载](../architecture/2026-12-25-rust-tauri-signed-downloads.md)另用发布密钥验证下载用途。安装器、自动更新、历史升级合同和真实平台验收仍由正式产品迁移负责。
