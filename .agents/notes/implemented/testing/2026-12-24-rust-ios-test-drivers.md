# Agent Note: Rust iOS 原生验收测试驱动迁移

Status: implemented

## Problem

仓库中的 14 个 `scripts/test-ios-*.py` 驱动承担生产 iOS Swift 源码片段提取、隔离夹具生成、Apple `Info.plist` 与 `.app` 资源包组装、受控本地回环 HTTP/SSE 传输（含 Range 分段续传、无重定向、User-Agent、Cookie/Cloud View 授权头、慢流与超时控制）以及 `xcrun swiftc` / `xcrun simctl` 调用。移除 Python 运行时后，若缺少等价的 Rust 验收工具，iOS 原生认证恢复、渠道切换、云电脑入口、下载与通知回归将失去可执行驱动。

## Decision

[Preview 5 同步](../process/2026-12-28-upstream-preview4-rust-tauri.md)后，通知和收件箱夹具直接引用生产来源选择、后台切换及推送方法。回环服务器依据游标和修订号等待变更，根据请求头返回收件与后续回执。推送注册要求本站来源、会话、CSRF 和夹具令牌，撤销须匹配先前登记的设备。云端按顺序核对首次请求携带更新检查和下一次只推进游标这两次请求。只验证 Swift 片段非空会漏掉服务器返回 404、重复注册以及滥发更新查询。

将全部 14 个 `scripts/test-ios-*.py` 迁移为 `bridge-tools` 包下的独立二进制 `rust/tools/src/bin/test-ios-*.rs`，共享实现位于 `rust/tools/src/ios_tests/`，原内嵌 Swift 断言夹具按独立片段保存在 `rust/tools/src/ios_tests/swift/*.swift.inc`，与移动端共享驱动 [Rust 移动端原生测试驱动迁移](2026-12-24-rust-mobile-test-drivers.md) 保持并列拆分。完成对拍验证后物理移除 14 个 `scripts/test-ios-*.py`。

各二进制严格保留原脚本的验证语义与外部契约：

- 继续从 `mobile/ios/BridgePreview/*.swift` 与 `mobile/tests/*.swift` 按原定起止锚点提取生产实现（包括 [iOS 原生刷新导航守卫](../bug-fix/2026-11-20-ios-native-reload-navigation.md)、[旧网关通知订阅回退](../bug-fix/2026-11-30-mobile-notification-subscription-fallback.md)、[云切网路径回调](../bug-fix/2026-12-05-cloud-notification-and-network-recovery.md) 及 [云文件下载凭据隔离](../feature/2026-11-07-cloud-web-proxy.md)），锚点缺失或策略守卫失配时立即报错，不以桩实现替代生产 Swift 代码。
- 保留原默认 `.tmp/*` 工作目录、环境变量（`BRIDGE_MOBILE_TEST_WORK`、`BRIDGE_IOS_CLOUD_ONLY=1`）和命令行参数：`test-ios-channel-binding` 支持 `--device`、`--compile-only`、`--focus {full,remaining,seed-diagnostic,concurrent,ownership}` 及模拟器启动/安装/收据核验/关机生命周期；`test-ios-cloud-network` 支持 `--baseline-ref <git-ref>` 与 `--generate-only`。
- 使用 `std::net::TcpListener` 实现五个隔离回环 HTTP 夹具（`binding-recovery`、`cloud`、`downloads`、`events`、`reachability`），完整保留 `BridgeMobile/2.2.3-preview.4-iOS` User-Agent、作用域与中继 Cookie、`X-CMB-Cloud-View` 授权头、Range/If-Range/ETag/409/416、302 不跟随重定向、超限响应、SSE `/api/updates` 心跳与变更推送、慢流滴灌和原始请求头字节计数校验。
- 在缺少 `xcrun` 或 `swiftc` 的非 macOS 环境显式报错退出，不静默跳过原生编译与执行。

## Alternatives considered

### 保留 Python 脚本或用轻量脚本包装解释器

无需迁移回环 HTTP 夹具，但直接违反分支移除 Python 代码与运行时的目标，仍要求 CI 与开发者环境维护 Python 3 才能运行 iOS 原生验收。

### 在纯 Rust 中模拟 Swift 逻辑而不调用 `swiftc` / `simctl`

可以在 Windows/Linux 上直接跑完，但会脱离真实 `URLSession`、`NoRedirect`、`WKHTTPCookieStore`、`NWPath` 类型检查与生产 Swift 源码编译边界，违背不得删减或弱化原生验证语义的约束。

### 与 `test-mobile-*` 合并为单一多子命令程序

能减少 `src/bin/` 入口文件数，但会打断既有按脚本名一一对应的调用习惯与参数边界，也会与并行维护的 `mobile_tests` 模块产生不必要的文件冲突。独立 `test-ios-<name>` 二进制让 CI 和本地命令只需把 `python3 scripts/test-ios-<name>.py` 替换为对应 Cargo 二进制调用。

## Consequences

- **收益**：14 个 iOS 验收驱动完全脱离 Python，仅依赖 `bridge-tools` 既有工作区依赖（`anyhow`、`serde_json`、`tempfile`、`uuid` 与 `std`），并在 Rust 单元测试中直接覆盖全部生产 Swift 夹具提取与五类回环 HTTP 协议不变量。
- **代价与边界**：Swift 生产代码的起止提取锚点仍需与 `mobile/ios/BridgePreview/` 同步维护；真实 Swift 编译、Foundation 网络栈及 iOS Simulator `WKHTTPCookieStore` 执行仍需在配备 Xcode 的 macOS 环境完成。工作流与外围脚本中的旧命令调用需由集成阶段同步切换到 `cargo run --locked -p bridge-tools --bin test-ios-<name> --`（或预构建的 `target/release/test-ios-<name>`）。

## Verification

- `test-ios-cloud-network` 提取的 `receiveNetworkPath` 也会处理尚未完成的入口恢复。控制器夹具提供恢复任务、通道代次和当前地址，并声明重试与离线列表回调，使 Swift 编译器可以核对完整的生产方法。`--generate-only` 验证源码生成，编译和执行由 macOS 作业核验。
- 事件夹具单独提取前后台回调。`test-ios-events` 的控制器提供同一类入口恢复任务、回到前台时的重试标记与恢复回调。完整事件与仅云端事件两种生成路径共用这些成员。

- `cargo test --offline --locked -p bridge-tools --bin test-ios-binding-recovery`：4 项单元测试通过，覆盖全部 14 个工具的生产 Swift 夹具生成、CLI 参数解析与拒绝、以及 `binding-recovery` / `cloud` / `downloads` / `events` / `reachability` 五个回环 HTTP 服务器的认证、Range、SSE、重定向与超时契约。
- 对全部 14 个 `test-ios-*` 二进制逐一运行 `cargo clippy --offline --locked -p bridge-tools --bin <bin> -- -D warnings` 与 `cargo build --offline --locked -p bridge-tools --bin <bin>`：全部零警告编译通过。
- 在隔离受控的假 `xcrun` / `swiftc` 工具链下，对原 14 个 Python 脚本与新 14 个 Rust 二进制执行 18 个场景（含 `channel-binding --compile-only`、`channel-binding --focus ownership`、`cloud-network --generate-only`、`cloud-network --baseline-ref 6b245a2e78d2a153f8fea89c1470f405d8da7a47`、`events` 的 `BRIDGE_IOS_CLOUD_ONLY=1`）对拍：生成的 Swift 夹具、`Info.plist` 键值、子进程命令序列与回环服务器验收全部一致。
- `node --test mobile/tests/*.test.cjs` 与 `npx tsx .agents/skills/write-notes-like-deepseek/scripts/verify-*.ts` 通过。本机为 Windows，无 `xcrun` / `swiftc`，直接运行二进制会在生成夹具后于调用 `xcrun` / `swiftc` 处按预期显式报错；真实 Swift 编译与 Simulator 执行需在 macOS runner 验收。
