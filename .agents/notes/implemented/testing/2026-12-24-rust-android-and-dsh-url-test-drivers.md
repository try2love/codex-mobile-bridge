# Agent Note: Android 原生验收与 DSH 移动地址测试驱动迁移至 Rust

Status: implemented

## Problem

仓库中 7 个 `scripts/test-android-*.py` 与 `scripts/test-dsh-mobile-urls.py` 负责 Android 原生逻辑回归、隔离 APK 构建、可丢弃模拟器 instrumentation 验收以及 Android/iOS 双端 DSH Mobile URL 边界测试。移除 Python 工具链后，这些原生回归和设备验收流程需要等价的 Rust 驱动入口，同时不能用纯 Rust 重写或空桩绕过对生产 Java/Swift 代码的真实编译与执行，也不能削弱一次性模拟器、隔离应用包名、签名校验及不可用平台门禁。

## Decision

在 `bridge-tools` 包（`rust/tools/src/bin/`）下按原名一一迁移为 8 个独立二进制：`test-android-cloud-cache`、`test-android-reachability`、`test-android-task-notifications`、`test-dsh-mobile-urls`、`test-android-app-updates`、`test-android-cloud-cache-device`、`test-android-cloud-home` 和 `test-android-gateway-menu`，共享实现位于 `rust/tools/src/bin/android_checks/`，不引入额外 Cargo 依赖。

4 个宿主侧原生逻辑驱动（`host.rs`）保留原有真实编译与运行语义：
- `test-android-cloud-cache` 从生产 `OfflineBridge.java` 提取 `same`、`currentOnUiThread`、`previewAccount` 方法与命令动作分支，结合 `GatewayURL.java`、`CloudDownloadGrant.java` 编译运行 `CloudCacheTests`，继续要求 `JAVA_HOME` 与 `BRIDGE_MOBILE_JSON_JAR` 门禁。
- `test-android-reachability` 使用固定 `scripts/build-dependencies.json` 中的 `android-test-json`（缺失时通过 HTTPS `curl` 下载并强制校验 SHA-256），编译 `GatewayURL.java`、`GatewayProbe.java` 与回环 HTTP 探测夹具 `GatewayProbeTests`，验证 11 类快/慢确认预算、无凭据与取消行为。
- `test-android-task-notifications` 校验已有 `json-20240303.jar` SHA-256，写出 20 个 Android 系统服务替身，编译生产 `TaskNotifications.java` 与 `mobile/tests/TaskNotificationTests.java` 执行独立事件、重试去重、点击路由与清理断言。
- `test-dsh-mobile-urls` 读取 `mobile/tests/dsh-mobile-url-cases.json` 生成 `DshURLTests.java` 编译运行，并调用 `xcrun swiftc` 编译运行 `GatewayURL.swift`、`DshMobileURL.swift` 与 `DshMobileURLTests.swift`；缺少 JDK 或 macOS `xcrun` 时显式报错失败，不静默跳过任一端。

4 个设备与 APK 验收驱动（`device.rs`）保留全部参数契约、隔离边界与平台门禁：
- `test-android-gateway-menu`、`test-android-cloud-cache-device`、`test-android-cloud-home` 强制要求显式 `--serial emulator-NNNN`，拒绝真机序列号与未指定设备；`test-android-cloud-cache-device` 额外锁定 `--application-id io.github.try2love.codexbridge.cachefixture` 并通过 `aapt2 dump badging` 校验目标 APK 包名匹配后才允许安装。
- `test-android-app-updates` 保留 `--work-dir` 必须位于仓库 `.tmp` 内且无父目录穿越/符号链接的边界，省略 `--device` 时仅构建签名隔离包 `io.github.try2love.codexbridge.updatenotificationtest`；传入 `--device` 时先检查包未预装，按 `normal`、`restart`、`denied`、`channel` 四阶段切换 `POST_NOTIFICATIONS` 权限运行 instrumentation，任一阶段失败保留已装夹具供诊断，全部通过后拉取证据并卸载。
- 完整 APK 构建使用 `aapt2`、`javac --release 8`、`d8 --min-api 26`、同目录 `build-offline-shell` Rust 二进制（缺失时明确报错阻断，不回退调用 Python）、JDK `jar uMf`、`zipalign` 与 `apksigner`（通过 `env:<store-pass-env>` 读取已有签名口令环境变量）。`test-android-cloud-home` 在失败或中断时仍逐项执行 `wm size`、`font_scale`、`uimode night` 恢复与 `am force-stop`，并对 `run-as` 拉取的证据文件名做白名单与非符号链接校验。

删除策略遵循“已在当前环境完成全部原生断言实测才移除 Python”的准则：本机 Windows 已通过真实 OpenJDK 21 完整跑通的 3 个纯 JVM 驱动（`scripts/test-android-cloud-cache.py`、`scripts/test-android-reachability.py`、`scripts/test-android-task-notifications.py`）立即物理删除；含 macOS `xcrun swiftc` 阶段的 `scripts/test-dsh-mobile-urls.py` 及依赖本地 Android SDK/签名密钥/可丢弃模拟器的 4 个设备驱动暂留原 Python 文件，待对应平台/模拟器完成端到端实测或离线壳构建器合入后再移除。

相关既有笔记审计与互链：
- [Rust 移动端原生测试驱动迁移](2026-12-24-rust-mobile-test-drivers.md)：部分重叠，负责 `scripts/test-mobile-*.py` 系列；本篇覆盖 `scripts/test-android-*.py` 与 `scripts/test-dsh-mobile-urls.py` 及其 APK/ADB 设备验收编排。
- [手机慢连接在超时后做有界可达确认](../bug-fix/2026-11-19-mobile-slow-reachability-confirmation.md)、[移动端独立通知事件与点击路由](../bug-fix/2026-11-08-independent-mobile-notification-events.md)、[Android 电脑与聊天选项菜单](../feature/2026-10-28-android-gateway-options-menu.md)、[移动端云电脑首页](../feature/2026-12-01-mobile-cloud-computer-home.md)、[Android 复用网关通知流接收版本更新](../feature/2026-12-09-android-update-notifications.md)、[DSH 原生 Mobile 与独立插件兼容契约](../feature/2026-10-29-dsh-mobile-and-plugin-compatibility.md)：部分重叠，被测生产行为与验收边界保持不变，执行入口迁移到 `bridge-tools`。

## Alternatives considered

### 用纯 Rust 重写 Android/DSH URL 与通知逻辑断言以脱离 JDK/Swift/Android SDK

可以让所有测试在任意无外部工具链机器上直接绿灯，但不再编译和执行 `mobile/android/` 与 `mobile/ios/` 下的真实生产源码，也无法验证 `aapt2`/`d8`/Android `Instrumentation` 生命周期，违背等价原生回归要求。

### 在无 macOS / Android SDK 环境下直接删除全部 8 个 Python 脚本

虽然 8 个 Rust 二进制及模拟工具链单元测试均已通过，但 `test-dsh-mobile-urls` 的 Swift 段需要 macOS `xcrun`，4 个设备脚本需要本地 Android SDK、离线壳构建产物 `build-offline-shell` 与一次性模拟器。直接删除未在目标平台跑完原生链路的入口违反“只删有 Rust 等价且验证过的 Python”约束。

## Consequences

- 调用方可通过 `cargo run -p bridge-tools --bin <name> -- <原参数>` 或预编译 `target/{debug,release}/<name>` 执行全部 8 项测试，命令行参数、环境变量、工作目录与退出门禁与原脚本保持一致；CI workflow 与 `tests/README.md` 等共享文档可在统一收口阶段按新命令切换。
- `test-android-app-updates` 与 `test-android-cloud-home` 在打包离线壳时查找与自身同目录的 `build-offline-shell` 可执行文件，需与负责 `scripts/build-offline-shell.py` 迁移的 `bridge-tools` 二进制配套编译。
- 实际验证证据：
  - `cargo clippy --offline -p bridge-tools`（8 个 `--bin` `-D warnings`）与 `cargo test --offline -p bridge-tools`（8 个 `--bin` 单元测试：源码提取、DSH 用例生成、SHA-256 篡改拒绝、20 个通知替身完整性、模拟器序列号/包名/badging 门禁、4 阶段更新权限切换与失败保留、菜单与缓存结果判定、云首页证据白名单与异常恢复、跨平台伪造 SDK 构建流水线顺序）全部通过。
  - 使用本机 OpenJDK 21（`21.0.13.1`）+ 固定 `json-20240303.jar` 实测 `test-android-cloud-cache`、`test-android-task-notifications`、`test-android-reachability` 全部退出码 `0` 通过；`test-dsh-mobile-urls` 的 Java 段通过并在 Windows 缺少 `xcrun` 处按预期门禁返回非零；4 个设备二进制在缺少模拟器/签名配置时按门禁拒绝执行。
