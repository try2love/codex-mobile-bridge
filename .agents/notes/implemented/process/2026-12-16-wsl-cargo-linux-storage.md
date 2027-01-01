# Agent Note: WSL Rust 构建把 Cargo I/O 留在 Linux 文件系统

Status: implemented

## Problem

Rust 依赖和 workspace 含有大量小文件。WSL 直接在 `/mnt/c` 运行 Cargo 会让枚举、打开与写入反复通过 Windows 挂载文件系统转换。只配置 Linux 目标目录不能消除 Windows 源目录访问带来的延迟。

## Decision

Windows 工作树保留 Git 和编辑入口。`scripts/cargo-linux.sh` 按规范化源目录计算稳定缓存键，在 `$HOME/.cache/codex-mobile-bridge/<key>/source` 同步根 Cargo manifest、锁文件、Rust crate 和网页构建输入。同步排除 Git 历史、`target`、`node_modules` 和桌面生成目录。rsync 和 tar 回退路径均保留 ext4 副本内 Tauri 已生成的前端。

同目录下的 `target`、`tmp` 与构建锁，及 `$HOME/.cargo` 和 `$HOME/.rustup` 均通过 `findmnt` 检查不是 WSL Windows 挂载类型。`CARGO_BUILD_TARGET_DIR`、`CARGO_BUILD_BUILD_DIR` 与 `CARGO_TARGET_DIR` 指向稳定缓存内的同一 `target`。提取到该项目缓存中的本机图形开发库只给该次 Cargo 子进程配置 PKG_CONFIG 与动态链接路径，不改动 Debian 系统包或全局 LD 配置。

`npm run build:linux:rust`、`npm run build:cli:linux` 均通过 `cargo-linux.sh package-linux desktop|cli` 在 Linux 副本中构建两个独立程序。直接调用打包脚本也检查源码、目标及临时目录的 Linux 文件系统，拒绝在 Windows 挂载下编译。打包按本机架构固定 GNU Linux target，拒绝不匹配的 `CARGO_BUILD_TARGET`，显式传入 Cargo target 与 target-dir，只从对应 target-triple 的 release 目录取产物；不会把旧的 host release 文件装入新包。ELF64、小端、受支持 ABI、可执行类型和机器架构通过后才检查运行时链接库，为无界面 CLI 拒绝图形依赖，生成分别附带许可证和 SHA-256 的 x64 或 ARM64 压缩包。WSL 当前实际验收为 Debian 13 x64。GitHub Actions 配置了 Ubuntu x64 和 ARM64 构建任务，尚未在远端执行。

共享中继把 `relay/web` 内的五项静态资源编入二进制，所有构建同步该目录。测试、检查和 Clippy 还同步工具校验所读的工作流、脚本、测试夹具、模块依赖清单和移动端源码与许可证。缺少这些输入会在独立的 ext4 副本中产生编译或夹具失败。

## 当场审计

- [整体迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)记录目标系统与完整功能验收。本篇只记录在 WSL 放置源码副本和构建 I/O 的工作流，不更改运行架构。
- [Codex WSL](../architecture/2026-10-24-codex-wsl-unified.md)仍持有发行版、账号、Codex 家目录与被动读取身份规则。显式构建只访问指定开发发行版，测试使用隔离资料。
- [Linux 单进程主机](../architecture/2026-12-16-rust-single-process-hosts.md)记录 CLI 与桌面的入口和生命周期。构建缓存与运行资料隔离。
- [移动端原生云构建](../feature/2026-11-30-native-cloud-entry-restoration.md)涉及另一套 Rust 工具链和移动端缓存。两者保持独立，没有同目标提案需要归档或否决。
- [项目开发规范](../../../../CONTRIBUTING.md)和[验证入口](../../../../tests/README.md)给出命令。工作树内本地输出已纳入忽略规则。

## Alternatives considered

把 `CARGO_TARGET_DIR` 设到 `/home` 仍会让 Cargo 反复读取 `/mnt/c` 上的 manifests、crate 源码和生成输入。使用 rsync 同步完整工作树会重复搬运无关 Git 对象、依赖安装和旧平台构建数据。按源码目录建立稳定缓存并同步 Cargo 输入，保留了工作树的 Git 状态，同时将高频读取和全部 Rust 输出放在 ext4。

## Testing

在 WSL 2 Debian 13 x64 上，`findmnt` 显示工作树挂载类型为 `9p`，Cargo、Rustup、源码副本、临时目录和目标目录均为 `ext4`。`cargo metadata` 返回的 workspace、target 和 build 目录都在缓存下。使用 Rust 1.100.1 连续两次运行 `time bash scripts/cargo-linux.sh build --locked --release -p bridge-desktop`，源码无变化且已有编译缓存，包含同步在内的用时分别为 1.140 秒和 1.126 秒。这些数字只反映本机热缓存，未测迁移前的同条件耗时。

Linux 打包入口回归由 `tests/linux-packaging-entrypoint.test.cjs` 和隔离 shell 夹具覆盖；夹具替代 Cargo、ELF 与挂载探针，检查 x64/ARM64 CLI 和桌面包命名、精确目标产物、旧 host 文件排除、目标环境冲突、Windows 挂载拒绝和 ELF 拒绝路径。当前 `bash -n` 通过，Windows 上 Node 定向测试为 2 项通过、Linux 夹具 1 项按平台跳过；随后在 Debian WSL 运行相同夹具，四种 x64/ARM64 CLI/桌面假包摘要验证及所有拒绝路径通过。夹具不编译真实应用、不启动服务，也不替代各架构原生构建与运行验收。

2026-12-23 在 Debian 13 x64 ext4 副本以 `CARGO_NET_OFFLINE=true` 分别运行 `bash scripts/cargo-linux.sh package-linux cli` 和 `package-linux desktop`，两个真实 x64 包均构建成功并通过各自 SHA-256 sidecar。CLI 归档解包后，在清空环境变量、无 `DISPLAY`/`WAYLAND_DISPLAY` 且仅保留 `/usr/bin:/bin` 的环境运行 `bridge-cli --version`，输出 `bridge-cli 0.1.1`；包内 `bridge-remote` 摘要与 manifest 一致，版本、平台和架构字段匹配。桌面归档只含 `bridge-desktop`、`LICENSE`、`NOTICE` 与 `README.md`，不含 Gateway、CLI、SSH helper 或 Python 源文件。桌面包本轮仅完成构建与归档核验，没有启动图形窗口或做 Linux 原生 UI 验收。

## Consequences

每次调用仍需从 Windows 枚举限定输入。rsync 增量传输，tar 回退会复制全部输入。构建锁避免同时替换同一缓存。源副本不含 `.git`，同步时会覆盖对副本的手动更改。完整验收仍须覆盖 CI 和实际运行目标。
