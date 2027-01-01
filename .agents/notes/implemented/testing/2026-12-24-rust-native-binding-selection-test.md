# Agent Note: 原生绑定选择夹具迁移至 Rust

Status: implemented

## Problem

`test-native-binding-selection.py` 通过临时生成 Java 测试类来编译真实 Android 生产类，覆盖已确认 Cookie 命名空间、旧 Cookie 回退和陈旧响应拒绝。Python 残留会让这条验证链继续依赖 Python 运行时，删除测试则会失去原生认证边界回归保护。

## Decision

验证入口由 `bridge-tools` 的 `test-native-binding-selection` Rust 二进制承担。Rust 在系统 `JAVA_HOME` 或 `PATH` 提供的 JDK 中调用 `javac` 与 `java`，测试源码写入隔离临时目录，编译仓库内真实 `BindingSelection.java`，并逐项运行原测试断言。工具不下载或安装 JDK、不读取凭据、不访问网络或真实服务；缺少 Java 工具时明确失败。脚本替换命令为 `cargo run --locked -p bridge-tools --bin test-native-binding-selection`。

手机业务权限与认证职责仍服从[原生手机业务策略](../architecture/2026-11-10-native-mobile-business-policy.md)：本夹具仅验证 Cookie 选择，不代替 HTTP 层认证、CSRF、owner 或路径权限检查。

## Alternatives considered

### 将 Java 断言重写成 Rust 单测

Rust 单测可以快速覆盖相同字符串逻辑，但它不会执行 Android 生产 `BindingSelection.java`，两端实现可能漂移。因此保留 Java 编译和运行，只把编排入口移植到 Rust。

### 继续保留 Python 启动器

轻量启动器能暂时兼容旧命令，但本次目标是移除该 Python 文件，且仓库的 Cargo 工具已可作为维护入口，因此以 Cargo 命令取代旧脚本。

## Consequences

验证覆盖继续直接绑定到 Android 生产实现，且不需要额外 Python 依赖。临时目录由 Rust 生命周期管理，测试结束自动清理。代价是开发者仍需预装可用 JDK；失败信息会指出缺失的工具或 Java 编译/执行输出，不会尝试安装依赖。

## Verification

使用 `cargo check --locked -p bridge-tools --bin test-native-binding-selection` 检查 Rust runner，并在可用 JDK 环境执行 `cargo run --locked -p bridge-tools --bin test-native-binding-selection`。结果必须包含 `Native binding cookie selection passed`；之后移除 Python 入口并验证不存在旧入口依赖。
