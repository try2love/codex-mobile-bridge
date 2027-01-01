# Agent Note: Rust 移动端原生测试驱动迁移

Status: implemented

## Problem

Android/iOS 原生回归依赖 14 个 `scripts/test-mobile-*.py` 驱动，它们负责生成隔离的 Java/Swift 夹具、编译生产源码并运行断言。移除 Python 运行时后这些回归将失去入口；其中渠道切换脚本还会解析另一个 Python 脚本的 AST，会话脚本的旧夹具也已跟不上 `EventClient` 新增的诊断调用。

## Decision

将 14 个驱动全部迁移为 `rust/tools/src/bin/test-mobile-*.rs` 独立二进制，公共路径、进程超时、依赖下载与校验、源码片段提取和证明服务器放在 `rust/tools/src/mobile_tests/`。每个二进制继续使用原来的 `.tmp` 工作目录、`JAVA_HOME`/PATH/JDK 查找策略、环境变量（`BRIDGE_MOBILE_TEST_WORK`、`BRIDGE_MOBILE_JSON_JAR`、`JSON_JAR`）和命令行开关（`--prepare-only`、`--baseline`、`--android-only`）。

Rust 二进制保留原有真实编译和执行路径：从生产 Java/Swift 源文件和 `mobile/tests/` 夹具生成隔离测试，再调用 `javac`、`java`、`xcrun swiftc` 和编译后的探针，不把原生断言替换成空桩。`test-mobile-channel-binding` 的内存回环 `ProofServer` 等价替代 Python `ThreadingHTTPServer`，提供相同 HMAC 证明、伪造身份、损坏证明、延迟响应与挑战复用语义；`test-mobile-channel-handoff` 不再解析 Python AST，直接把共享 JSON 夹具写入 Rust 测试夹具。需要固定 `org.json` JAR 的驱动读取 `scripts/build-dependencies.json` 的 URL 与 SHA-256，在缺失时用 `curl` 下载并始终校验摘要。

证明服务器让监听套接字保持非阻塞，以便退出时能结束接收循环。macOS 接受的连接可继承非阻塞模式，首段请求尚未到达时读取会提前失败。每条连接在工作线程中显式切回阻塞模式，读写各设 5 秒超时。仅延长客户端等待时间无法让已经结束的工作线程继续响应。

`test-mobile-session` 为当前 `EventClient` 使用的 `CloudDiagnostics.record` 增加最小隔离桩，使生产会话测试能够在当前源码上真正编译并执行。缺少 JDK 或 `xcrun` 时显式报错退出。14 个驱动均由 Rust 提供，源码与打包范围见[运行链切换](../process/2026-12-30-rust-runtime-cutover.md)。

## Alternatives considered

### 保留 Python 驱动或 shell 包装

能直接复用已有脚本，但会继续保留 Python 运行依赖，也与移除 Python 工具链的目标冲突。Rust 驱动直接使用现有 `bridge-tools` 依赖和跨平台路径逻辑，不再需要解释器。

### 用纯 Rust 重写 Java/Swift 断言或删减用例

可以消除外部工具链依赖，但会丢失对真实 Android/iOS 生产实现的编译和调用覆盖，违背保留原生回归的要求；Swift/Java 的动态调用、反射和平台语义也无法由静态 Rust 断言等价替代。

### 合并成单个多命令二进制

可以减少目标数量，但会改变每个脚本的参数、环境变量与工作目录契约，CI 与本地调用点需要额外适配。逐个保留二进制名称和参数语义，调用方只需替换解释器入口。

## Consequences

驱动需要 JDK，Swift 部分需要 macOS 的 Xcode/`xcrun`。Windows 上可执行 Java-only 或 `--android-only` 用例。夹具以 Rust 字符串保存在 `mobile_tests/fixtures.rs` 和各驱动中，修改对应 Java/Swift 源码或标记时需要同步检查。

## Verification

- Windows x64 与 Debian x64 分别通过 `test-mobile-channel-binding` 的 5 项 Rust 单测，覆盖回环请求、挑战记录、错误身份、错误证明和拒绝随附凭据。见 `.tmp/rust-368-proof.log` 与 `.tmp/rust-368-proof-deb.log`。
- `test-mobile-downloads` 在同一次 `javac` 调用中编译 `DirectTransportFixture.java` 和生产 `ArtifactDownload.java`。下载任务现在通过 `DirectTransport` 打开连接，JDK 夹具把回环请求交给原有测试处理器。真机局域网路由和签名归属由直连专项验证。

- 对 14 个目标 `--bin` 逐个执行 `cargo build --offline --locked -p bridge-tools`、`cargo clippy --offline --locked -p bridge-tools -- -D warnings` 与 `cargo test --offline --locked -p bridge-tools`：全部通过；覆盖 SHA-256/HMAC 向量、JSON 转义、源码片段提取、换行归一化和回环证明服务器合同。全 `--bins` 构建另受并行无关的 `android_checks` 源文件影响，不在本任务范围。
- 用隔离的假工具链对比修复前原 Python 14 个脚本与 Rust 二进制的生成文件、命令序列和退出码：17 个场景（含 `--baseline`、`--android-only`）全部匹配，证明夹具与调用参数等价（渠道绑定仅规范化随机端口）。该假 JDK 仅用于夹具差异对比，验证后删除；随后为 `test-mobile-session` 补上 `CloudDiagnostics` 隔离桩。
- 使用现有 OpenJDK 21 运行真实 Java 测试：`channel-handoff` 31 项、`cloud-diagnostics`、`cloud-recovery`、`connection-entry`、`downloads` 6 组、`events`、`releases`、`session`、`notification-permissions --android-only`、`urls --android-only` 均通过；`cloud-notification-routing`、`computer-order`、`discovery` 的 Java 部分输出 PASS，随后因本机无 `xcrun` 停于 Swift 阶段。`channel-binding` 的 `ChannelBindingTests` 与真实 Java `DelayedProbe` 对本 Rust 证明服务器的延迟/伪造/损坏挑战检查通过（用受控假 `xcrun` 越过前置 Swift 编译以观察后续 Java 探针阶段）；真实 Swift 探针仍需 macOS 执行。`connection-entry --baseline` 与原脚本一致复现 HEAD 上已不存在的旧缺陷并失败，非迁移回归。
