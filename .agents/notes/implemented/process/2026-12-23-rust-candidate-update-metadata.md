# Agent Note: Rust 候选包更新元数据合同

Status: implemented

## Problem

Rust Windows、Linux 和 macOS 候选包已经有独立的归档与 SHA-256 sidecar，但没有统一记录产品身份、版本、平台、架构和安装事务协议的候选 manifest。旧 `bridge-update.json` 签名器只理解 Electron/NSIS/DMG/Deb/AppImage 正式资产，直接复用会把未签名 Rust ZIP 误当作可安装更新。

## Decision

新增 `scripts/package-rust-update-manifest.cjs`。它扫描 Rust desktop archive、要求每个归档有匹配的 `.sha256` sidecar，重新计算摘要和大小，并生成 `rust-update-candidate.json` 及其 sidecar。manifest 固定声明 `runtime: rust-tauri`、`channel: candidate`、`installProtocol: rust-preview-transaction-v2`、`signed: false` 和 `updaterReady: false`；不读取签名私钥、不生成 `bridge-update.json`，也不修改桌面运行时。

`desktop.yml` 将不同架构的清单保存在各自的 `bridge-desktop-*-rust-build` 目录，Windows helper 单独交付给 Windows 构建。[Rust 运行链切换](2026-12-30-rust-runtime-cutover.md)由 `rust-assembly` 逐目标验证清单和文件，再生成完整目录。只有组装成功的 `bridge-rust-release-input` 能作为正式签名输入，避免不同平台同名清单相互覆盖。
Windows 本机 ZIP 与安装器打包在同一暂存目录生成候选清单和它的摘要，完成全部目标路径检查后，再与归档一同移入 `dist/rust-windows`。生成失败不替换已有产物；目标中的旧候选清单不能沿用到新 ZIP。`-Unpacked` 只生成目录，继续不声明归档或更新候选。清单生成器仍由三平台共同维护，Windows 不另写一份格式与摘要算法。

## Verification

发布范围回归确认 Windows helper 的上传名和下载名匹配，并检查三平台 Rust 制品均在正式下载范围之外。候选元数据与打包入口合计 17 项通过，桌面、签名发布、补丁发布及升级验收四份 YAML 均可解析。

`tests/rust-update-manifest.test.cjs` 覆盖多平台资产排序、产品 identifier、sidecar 缺失、摘要篡改和 manifest 自身摘要；与 Windows packaging contracts 合计 10 项通过。`js-yaml` 解析 workflow 通过；Rust candidate metadata 静态合同确认不含签名入口。
2026-12-29 Windows x64 对产品 `2.2.4` 执行实际 `-SkipBuild` 打包：先写入摘要自洽、但归档大小为 1 且内容摘要全零的旧候选，再确认入口自动替换旧记录，新的 ZIP 大小、ZIP 摘要、JSON sidecar 和六个载荷逐一匹配，`signed` 与 `updaterReady` 均为 false。另将候选目标改为空目录，打包失败后原 ZIP 内容与最后写入时间保持不变。两项夹具均恢复自身修改；对应 Node 合同 10 项再次通过。
同日 `-SkipBuild -Installer` 生成当前 `2.2.4` Setup，内嵌六个载荷与 ZIP 一致，Setup sidecar 和自动生成的候选清单均匹配。`test-rust-windows-installer.ps1` 的独立目录及随机登记夹具通过安装、升级、重复安装拒绝、恢复、回滚、卸载和用户文件保留；该次没有提供 `HistoryDirectory`，不代表已验证已发布的 Electron 历史包或现有用户安装。正式验收范围见[Windows 验证作业](2026-12-23-rust-windows-formal-validation-job.md)。

## Alternatives considered

在每个消费者逐项列出正式制品也能隔离下载，但矩阵和复用制品名单会分散在发布、补丁和升级三个工作流。候选统一更名使现有消费者共用同一选择规则，候选使用者通过独立名称下载。

直接修改旧 `sign-update.cjs` 会把 Rust 候选和已发布 Electron 资产混在同一签名 schema，破坏历史 updater；直接让 Tauri 读取该候选 manifest 会绕过签名和用户确认。因此先建立明确的 unsigned candidate 格式，待 installer、签名、发布来源 attestation 和回滚验收完成后再接入 updater。
仅在 CI 中生成清单可保持本机打包步骤少，但本机重新打包时会在同目录留下上次的有效 JSON，摘要却指向旧归档。调用者手动补跑也容易遗漏，因此本机归档入口调用同一生成器，增加一次 Node 调用和离线摘要读取。

## Consequences

三平台 Rust artifact 有统一、可审计的离线候选元数据。[桌面签名下载](../architecture/2026-12-25-rust-tauri-signed-downloads.md)另用发布密钥验证下载用途。安装器、自动更新、历史升级合同和真实平台验收仍由正式产品迁移负责。
