# Agent Note: Rust Windows ZCode 登录文件存储

Status: implemented

## Problem

Windows Rust/Tauri 已有当前用户 DPAPI 的内存原语，但还没有一个可供登录状态读取使用的文件边界。直接让 Tauri 或普通 renderer 处理 JWT，会把密文格式、文件竞态、秘密投影和登录 UI 责任混在一起；沿用旧 Electron `zcode-official-auth.enc` 也没有经过 Rust/Windows 真实密文来源核验。

## Decision

`bridge-storage` 在 Windows 目标导出 `ZcodeLoginSecret`、`ZcodeLoginStatus`、`save_zcode_login` 和 `read_zcode_login_status`。文件格式为 `CMBZAUTH1\0` 加当前用户 DPAPI 密文；内部 JSON 严格限定 `version`、`jwt`、`provider`、`name` 四个字段，版本固定为 `1`。JWT 仅接受不超过 16 KiB 的 ASCII 可打印非空字符，provider 仅允许 `zai`、`zai_cn`、`bigmodel`，名称不超过 512 字节且不得包含控制字符；文件上限为 128 KiB。

保存只接收内存参数，不读取旧 Electron/Python 资料或 ZCode 原 App 凭据。目标路径必须是绝对路径，父目录和既有目标必须是普通目录/文件，Windows 重解析点与符号链接 fail closed。写入先同步独立临时文件，再以 `tempfile` 的 Windows 原子替换发布，并在发布后再次核验目标。读取先进行大小、普通文件、重解析点和读取期间元数据检查，再解密、严格解析和重新校验全部字段；缺少文件返回 `configured:false`，损坏、篡改、未知字段、错误版本或身份变化返回错误。

Rust 显式“忘记官方登录”可调用 `clear_zcode_login_guarded`。该操作需要此前捕获的同路径 `ZcodeLoginWriteGuard`：删除前检查父目录对象身份并按 `FILE_GENERIC_READ | DELETE` 打开目标，禁止其它句柄写入、删除或重命名；从仍打开的句柄核验普通文件、文件身份和 SHA-256，再对该对象句柄调用 `SetFileInformationByHandle(FileDispositionInfo)`。路径替换、链接、修改文件或父目录变化均拒绝；不存在的旧快照只有仍不存在时才返回无操作。它不经 renderer 读取或解密 JWT。

`ZcodeLoginSecret` 的 JWT 字段保持私有并使用 `Zeroizing<String>`，公开 accessor 只有 provider、name 和不含 JWT 的 status；需要交给另一个 Rust crate 时只能调用 `with_zcode_login(path, callback)` 加载并在闭包内使用 secret，或在已取得 secret 后调用 `with_jwt`，JWT 不会以 `String` getter、Serialize 或 Debug 字段投影出去；`read_zcode_login_status` 永远不返回 JWT。DPAPI 输出与 JSON 明文由底层原语和 `Zeroizing` 清理。该模块不提供 Tauri action、OAuth 窗口、网络请求、Relay 连接、旧密文迁移或 renderer 访问；后续 provider 仍须在 Rust 进程内建立调用者/代次门禁。

JWT 模型和脱敏投影在 `zcode_login_model.rs` 共享，`zcode_login_path` 保留各系统的资料格式。Mac 的[资料目录容器与行事务](2026-12-29-rust-macos-zcode-profile-vault.md)独立实现，不替换 Windows 的 DPAPI 与对象句柄删除。

本决定接续[Windows ZCode DPAPI 原语](2026-12-22-rust-storage-windows-dpapi-zcode-login.md)与[Rust/Tauri ZCode 官方远控迁移提案](../../proposed/architecture/2026-12-21-rust-tauri-zcode-official-remote.md)，不改变[旧 Electron/Python 本机安全存储决定](2026-11-04-official-local-rpc-platforms.md)或[macOS 资料目录凭据 vault](2026-11-22-macos-profile-credential-vault.md)。

## Alternatives considered

- **把 JWT 文件明文保存或只依赖文件权限** — 实现简单，但备份、临时文件和同用户进程都会暴露登录秘密；因此必须使用当前用户 DPAPI 且不提供明文回退。
- **自动读取并转换旧 Electron/Python 密文** — 可减少重新登录，但来源应用身份、格式和用户授权尚未形成可验证合同；本实现保留旧资料不动，不自动迁移。
- **验证快照后直接按路径 `remove_file`** — 检查与 unlink 之间存在替换竞态，可能删除另一进程刚写入的文件；清除路径必须使用锁定对象句柄与文件身份复核，拒绝路径式删除。
- **让状态 API 直接返回 `ZcodeLoginSecret` 或 JWT** — 可让 provider 立即调用，但会扩大普通 renderer/Tauri action 泄露面；首个文件切片只公开脱敏 status，secret 只在 storage 内部存在。

## Consequences

Windows Tauri 可以通过 Rust storage 保存、脱敏读取并按已核验文件对象清除自己的 DPAPI 登录，不接触旧客户端密文；需要显式 provider 调用时，`with_zcode_login` 只向 Rust 闭包传入受生命周期约束的 secret，`with_jwt` 只在闭包调用期间借出 `&str`，两者都不会产生公开 secret getter 或原始 secret 返回值。原子文件发布、对象句柄删除和损坏/链接防护有明确边界。该 API 只支持当前 Rust 私有资料，不迁移或删除旧 Electron/Python 登录；合成文件测试不代表真实用户登录或跨进程兼容。provider 仍必须把 secret 闭包限制在已核验请求范围内，不能将借用复制进 renderer、日志或持久化对象。

## Verification

- Windows-only 合成测试覆盖缺失状态、保存/覆盖、guarded clear、替换后保留新文件、`with_zcode_login` 仅投影 provider/name、`with_jwt` 闭包收到预期 JWT、status 的 JSON/Debug 不含 JWT、密文不包含 JWT、错误 provider/JWT/name、未知 JSON 字段、截断、超大文件、篡改和可用时的符号链接拒绝。`cargo test --locked --offline -p bridge-storage`：82 项通过；strict Clippy 通过。
- `cargo check --locked --offline --tests -p bridge-storage --target x86_64-pc-windows-msvc` 通过；Windows `bridge-desktop` target check 也通过。Tauri `zcodeOfficialAuthStatus` 只读动作返回脱敏状态/存储类型，`zcodeOfficialPrepare` 只在 Rust 内通过受信 local MID、保存链接和 DPAPI login 取得 fresh ticket，并返回 ticket 是否有效的非秘密摘要；不接受 renderer 参数、不返回 JWT/ticket token。`with_zcode_login` 只在闭包生命周期内提供受限 secret 对象。当前 workspace 回归为 583 项通过、3 项忽略。
- 本切片未访问真实资料、凭据或 ZCode 服务，也未执行真实 OAuth 登录；不迁移旧 Electron/Python 密文，不代表 provider 已接入或真实用户登录已验收。
