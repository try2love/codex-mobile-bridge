# Agent Note: 手动 Windows Rust 预览 artifact 工作流

Status: implemented

## Problem

Windows 预览需要针对精确提交重复构建，验收者需要独立取得带摘要的 ZIP。若只能通过发布流程取得该包，验证提交就要依赖整套发行权限。

## Decision

新增仅 `workflow_dispatch` 触发的 `.github/workflows/windows-rust-preview.yml`。调用者可提供精确 `source_ref`，否则使用当前 workflow SHA；Ubuntu 与 Windows job 在 checkout 后都拒绝非 40 位小写提交 SHA 或 checkout 不匹配。工作流分为两个 job：Ubuntu x64 构建并校验 Linux x64 `bridge-remote` manifest；Windows runner 下载该 helper，调用 `scripts/package-rust-windows.ps1` 生成 Rust/Tauri ZIP 和 `.sha256`，重新计算 ZIP 摘要并运行隔离安装事务测试。成功后仅上传 `bridge-desktop-windows-rust-preview` artifact；不创建 GitHub Release、不签名、不修改正式更新清单、不安装到 runner 默认目录。Windows job 使用 `windows-rust-preview-artifact` 标识该预览产物，不将其混入正式发布矩阵。

[运行链切换](2026-12-30-rust-runtime-cutover.md)后，`desktop.yml` 在正式矩阵中使用同一 Rust 打包脚本，另生成安装器和候选元数据。手动作业按精确提交提供隔离预览。

## Alternatives considered

- **直接把 `desktop.yml` Windows package 切到 Rust ZIP** — 会让正式 workflow 产出没有签名安装器/更新清单的预览包，破坏既有发布和升级验收，因此拒绝。
- **只保留开发机 `npm run build:windows:rust`** — 不能给其他验收者提供同一源码的 CI 摘要和安装事务证据，因此增加手动 workflow。
- **自动在 push/main 发布 Rust ZIP** — 会产生未经真实 GUI/provider/登录验收的可下载产品，且扩大旧链切换范围；人工 `workflow_dispatch` 更符合当前预览状态。

## Consequences

维护者可以按精确提交下载 ZIP，复查助手、摘要和隔离安装事务。手动作业只对该提交负责，发布授权、升级和签名由发行流程验证。

## Verification

- 工作流静态检查：远端 helper 先构建并校验 SHA-256，再由 Windows job 下载；Windows ZIP sidecar 重新计算；隔离安装脚本只用 fixture。
- 未触发 GitHub workflow、未上传 artifact、未发布版本，也未修改正式 release 或当前本机安装。
- 相关源码/脚本由既有 Rust boundary、包装脚本和安装事务测试覆盖；真实 CI runner 结果需在用户手动触发后单独记录。
