# Agent Note: Rust 接管桌面与网关发行，移除 Python 运行链

Status: implemented

[桌面重新承载网关与原生会话](../../proposed/architecture/2027-01-01-rust-desktop-gateway.md)承接本轮同进程网关、跨平台 Hosted 初始化和 Windows 交付。下文保留本篇独立理由与原验收范围；当前扩展能力和现场验收缺口见该记录。

## Problem

同一个提交曾同时提供 Rust 预览和 Python 发行。开发机看到的 Tauri 窗口、CI 验收的冻结网关和用户下载的包可能走三条不同路径。Windows 两类安装器甚至使用相同文件名。只改默认启动命令会让旧测试、签名和制品复用继续选择已删除的解释器入口。

## Decision

本分支以 Rust/Tauri 作为桌面与网关的唯一运行实现。源码、测试夹具、维护工具和工作流一起切换。保留原版桌面页面和 Tauri 命令映射，窗口退出即结束程序。手机和 Web 网关由 Linux 的 `bridge-cli` 持有。控制台脱离后服务继续运行，重新接管并明确确认才能停服。远端操作仍由指定目标上经确认的版本化助手执行。

构建用 `desktop.yml` 的 Windows x64、Linux x64/ARM64、macOS x64/ARM64 矩阵。组装器只读取本次构建的五份清单，复算文件大小和摘要，拒绝缺件、多件、跨目标或同名覆盖。Linux CLI 随对应架构独立交付。签名前按同一个提交核对来源，离线候选清单只说明包的内容。下载授权与 Windows 安装授权使用各自的签名和 Rust 客户端校验。签名测试在临时副本中进行，测试信任根局限于测试进程。

每个维护入口都执行同一项静态约束。CI 调用 `cargo run --locked -p bridge-tools --bin python-residual -- --strict`，检查 Git 跟踪和未忽略的新文件。运行时验收另查进程、监听、身份、回执、撤权和退出。AI 工具遵循[当前原生协议](../simplification/2026-12-28-current-ai-protocols.md)，缺失能力就拒绝相关操作，未知写入结果必须由用户核实。

## Related decision audit

- [本地 Windows 打包](2026-12-21-windows-local-rust-package-entrypoint.md)、[助手制品](2026-12-19-rust-windows-artifact-ci.md)和[手动预览](2026-12-22-windows-rust-preview-artifact-workflow.md)共用 Rust 载荷，保留各自的入口、验收和交付范围。
- [运行链审计](2026-12-19-python-runtime-residual-audit.md)与[工具边界](../architecture/2026-12-24-rust-python-residual-audit.md)保留审计范围和风险理由。本决定取代保留可执行旧链直至所有平台完成验收的顺序。
- [Windows](2026-12-23-rust-windows-formal-validation-job.md)、[Linux](2026-12-23-rust-linux-formal-validation-job.md)和[macOS](2026-12-23-rust-macos-formal-build-job.md)保留各自的原生验证理由。[候选清单](2026-12-23-rust-candidate-update-metadata.md)继续隔离未签名产物。本决定取代与 Electron 作业并行发布的约定。
- [整体迁移](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)、[产品身份与资料恢复](../../proposed/architecture/2026-12-22-rust-tauri-product-identity-profile-transition.md)、[Hosted 同一写入进程](../../proposed/architecture/2026-12-30-rust-codex-hosted-stdio.md)和[ZCode 官方远控](../../proposed/architecture/2026-12-21-rust-tauri-zcode-official-remote.md)分别保留尚待验收的条件。旧安装识别和故障恢复仍需原始制品摘要。
- [云端网页](../feature/2026-11-07-cloud-web-proxy.md)保留账号、设备、浏览器作用域及撤权规则。隔离测试只使用临时资料与合成账号。旧版安装资料、独立插件、移动端系统通知与 SSH 用户授权各有独立约束。

## Alternatives considered

保留可选的 Rust 构建开关方便逐个平台对照旧包，但会继续要求 CI 维护 Python 依赖，且同一版本可对应不同运行链。保留原版界面并让 Tauri 在缺失命令时调用旧网关能快速维持表面功能，却会把本机权限交给另一个宿主，写入超时后也无法证明由谁执行。两条路径均不采用。

## Consequences

源码检出、默认打包和正式发布使用同一实现。删去旧测试后，尚未重建的覆盖需要在 Rust 入口或真实客户端补证。静态扫描为零只证明源文件和受检调用点清零。切换源码不授权修改现有安装、迁移用户账号、提升云端权限或发布版本。当前 Windows 与 Debian 隔离回归仍以 Rust 入口和原生夹具为准，真实账号、正式安装升级与跨平台签名继续单独验收。

## Verification

2027-01-01 在 Windows x64 从 `710645d7` 构建 2.2.5 未签名安装候选。Setup 的 SHA-256 为 `f92e91e0f05cbb374791e8a6f5ff39935a11afdf7c82a1ea4e51d615ee2c21dd`。安装器内八个文件逐一核验通过，同批载荷连续两轮启动和关闭原版 WebView2 窗口，网关操作禁用，进程无监听且退出码均为零。独立产品登记下复验安装、升级、重复升级拒绝、回滚、卸载及无关文件保留。官方 2.2.3 签名 ZIP 和原始安装器的 951 个条目核对通过，迁移中断后能从首次重命名处恢复，改动过的备份会被拒绝。

`cargo test --locked --offline --workspace --all-targets --no-fail-fast -- --test-threads=4` 在每个平台都运行了 103 个顶层目标。按无过滤的顶层汇总统计，Windows x64 通过 1,505 项、忽略 41 项，Debian x64 通过 1,463 项、忽略 26 项，ARM64 Mac 通过 1,406 项、忽略 12 项。三端均无失败，严格 Clippy 与格式检查通过。Windows 与 Debian 全量日志位于 `.tmp/rust-release-validation/s59-{win,deb}-full.log`，Mac 的快照、归档与窗口证据见 [Mac 原生构建](2026-12-23-rust-macos-formal-build-job.md)。

Windows x64 的 `2.2.4` 候选包核验了 NSIS 中全部八个载荷文件。原版 WebView2 窗口启动和关闭两轮，网关操作禁用，无监听，退出码均为零。独立安装目录和随机登记通过了已签名 2.2.3 原始制品迁移、安装、中断恢复、重复升级拒绝、回滚、卸载与无关文件保留。官方 Codex App 独立副本另以合成身份和回环模型验证建会话、发送、中断、重连审批、重复回应拒绝及解除后原生执行者存续。[Hosted 验证](../../proposed/architecture/2026-12-30-rust-codex-hosted-stdio.md)

Debian x64 的桌面包两次关闭后均退出，无网关监听和日志。CLI 包从 `start-linux.sh --cli` 进入。隔离网络内，Chromium 和 WebKit 宽窄窗口通过登录、历史、文件、SSE、WebSocket 和终端验证。脱离控制台后作业继续运行，接管并确认停服后才退出。打包与验收见 `s56-*-package.log`、`s57-*.log`。云网页另验来源、账号、设备隔离与撤权。[Linux 云账号](../architecture/2026-12-31-rust-linux-cloud-web.md)

Windows、Debian 与 Mac 的原生窗口加载官网页面，以合成会话验证单一回执权限、保存和忘记。Debian 独立密钥环专项另通过 10 项存储测试、1 项桌面测试。[隔离登录窗](../architecture/2026-12-22-rust-tauri-zcode-incognito-login-window.md)

`npm run test:desktop` 通过 2,871 项、跳过 13 项。浏览器首次全量有 31 项失败，重跑其中 30 项通过。余下的文件审阅用例修正了预取后的版本读取，重复 16 次和两组相关文件共 92 项均通过。[文件审阅](../feature/2026-12-29-rust-codex-recorded-file-review.md)

严格扫描在源码范围内报告 Python 文件和活动调用点均为零，18 个 Rust 包的依赖边界通过。真实账号授权、跨设备官方 Relay、Linux ARM64、Intel Mac、正式签名与升级仍需各自的原生证据。
