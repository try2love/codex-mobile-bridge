# Agent Note: Rust Windows ZCode 登录 DPAPI 原语

Status: implemented

## Problem

Rust/Tauri 尚不能安全保存 ZCode 官方登录结果。旧 Electron Windows 路径使用当前用户 DPAPI，但在 Rust provider 接入前，需要一个不携带文件、登录窗口或旧密文迁移责任的底层存储原语。若把尚未实现的能力描述成 ZCode 登录已接通，会混淆加密基础与账号/Relay 功能验收。

## Decision

`bridge-storage` 在 Windows 编译目标导出 `protect_zcode_login` 和 `unprotect_zcode_login`。两者只处理调用者提供的内存字节，不读写文件、不连接服务、不访问 ZCode 原 App 凭据，也不迁移 Electron/Python 旧密文。它们调用 `CryptProtectData` / `CryptUnprotectData`，固定使用应用与用途绑定的 entropy 和 `CRYPTPROTECT_UI_FORBIDDEN`，不设置 `CRYPTPROTECT_LOCAL_MACHINE`，因此数据保持 Windows 当前用户 DPAPI scope。密文带版本标记；不匹配的格式、用途或 DPAPI 上下文均失败关闭。

加解密期间由 DPAPI 分配的输出缓冲区在释放前清零；保护调用内部持有的明文副本和解密返回值由 `Zeroizing<Vec<u8>>` 清理。密文由调用者接管，调用者负责其后续生命周期。该 primitive 不提供应用级隔离：同一 Windows 用户可访问所需 DPAPI 上下文的其他进程仍不因本 API 获得阻隔。

本切片补充[Rust/Tauri ZCode 官方远控迁移提案](../../proposed/architecture/2026-12-21-rust-tauri-zcode-official-remote.md)的 Windows 存储基础，不取代[旧官方本机 RPC 与 Windows DPAPI 决定](2026-11-04-official-local-rpc-platforms.md)对当前 Electron/Python consumer 的描述。它也不改变[macOS 资料目录凭据 vault](2026-11-22-macos-profile-credential-vault.md)的独立平台方案。

## Alternatives considered

- **把 DPAPI 接入文件写入、登录 UI 和凭据迁移** — 能形成更完整的用户功能，但会把 provider、原子落盘、窗口 owner 与旧 Electron 格式验证混为一个未验收切片，因此仅增加无状态内存 API。
- **使用跨用户机器可解的 `CRYPTPROTECT_LOCAL_MACHINE`** — 可方便服务账号或多用户复用，但会扩大登录凭据可读主体，违反当前用户隔离要求，因此不设置该标志。
- **恢复旧 Bridge 密文或解密 ZCode 原 App 登录数据** — 可减少重新登录步骤，但尚无经验证的 Rust/Windows 密文兼容和来源身份合同；本切片不读取、复制或解密这些资料。

## Consequences

Windows Rust provider 后续可以在 Rust 内存边界调用带用途隔离的当前用户 DPAPI，而无需把 JWT交给普通 renderer、增加 Bridge 管理 IPC 或依赖 Electron/Python。API 不提供安全存储可用性探测、文件原子提交、账号 UI、OAuth 捕获、真实服务端交互或多平台后端；任何保存登录的调用方仍须自行实现窗口调用者校验、secret 生命周期、并发/代次门禁、私有原子写入和 fail-closed 处理。真实 DPAPI 行为的合成单测不代表真实账号登录或旧凭据导入验收。

## Verification

- Windows 本机 `cargo test --locked --offline -p bridge-storage`：69 项通过，包含 DPAPI 当前用户 round-trip、密文不包含合成测试明文与错误用途 entropy 拒绝；没有读取用户资料、访问真实凭据或保存测试密文。
- `cargo check --locked --offline --tests -p bridge-storage --target x86_64-pc-windows-msvc` 通过，确认 Windows SDK FFI 及 `cfg(test)` 绑定可编译；`cargo clippy --locked --offline -p bridge-storage --all-targets -- -D warnings` 和 Rust workspace 格式检查通过。
- 当前只有无状态内存原语通过合成测试；没有真实 ZCode 登录、DPAPI 文件持久化、旧 Bridge 密文导入或 Tauri 窗口/secret 捕获验收。
