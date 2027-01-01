# Agent Note: Mac Rust ZCode 使用资料目录凭据容器

Status: implemented

## Problem

Rust ZCode 已有当前官方协议、受限登录窗口和 Relay，但安全存储与桌面接线只在 Windows 可用。Mac 的旧 Electron/Python 路径已按用户选择使用资料目录密钥；重新引入系统钥匙串会恢复重编译后反复授权的问题。直接移植 Windows 的路径式文件模型还会丢失其按对象句柄清除的保护。

## Decision

Mac Rust 私有资料复用既有容器的 `.credential-vault/key`、私有权限、CMB1/AES-256-GCM 与用途附加认证数据；不读取或迁移旧 Electron 资料，不查询钥匙串。`rust/storage/src/credential_vault.rs` 使用工作区已有的 aws-lc-rs，明文及密钥由 Zeroizing 管理。Windows DPAPI 与对象句柄删除保持各自实现。

`rust/storage/src/zcode_login_unix.rs` 把 Mac 和 Linux 登录密文存入 `zcode-official-auth.sqlite3` 的单行表。原子事务先比较行代次、密文摘要、数据库对象和密钥身份，再保存或清除相符的行。`secure_delete` 清理旧单元格。链接保留独立的文件身份快照。读取空资料时不初始化数据库或密钥。已有密文而密钥缺失时拒绝重新生成，只有首次显式保存可无覆盖地发布新密钥。

`zcode_login_model.rs` 统一 JWT 模型、字段限制和脱敏投影。原版面板在三端共用登录窗口、流程、来源、设备身份和写入门禁。Windows 按对象句柄清除 DPAPI 文件。Mac 使用资料目录密钥。[Linux 系统密钥环](2026-12-31-linux-zcode-secret-service.md)保存随机密钥，资料目录只保存密钥标识和登录密文。

## Existing decisions reviewed

Mac 的独立登录权限绑定 `zcode-login` 窗口、官网远控路径和单一完成命令。`native-fixtures` 下的 `zcode-login-native` 复用生产窗口、捕获脚本、流程、MID 与存储。Mac 包装脚本先核对 Foundation 的主目录、资料和缓存隔离。三端均以合成数据验证官网页面，开发夹具单独构建。

- [Mac 资料目录容器](../../implemented/architecture/2026-11-22-macos-profile-credential-vault.md)：部分重叠，沿用用户已确认的密钥、格式与无钥匙串规则，Rust 使用自己的资料根。
- [Windows 登录文件](../../implemented/architecture/2026-12-22-rust-storage-windows-zcode-login-file.md)：部分重叠，复用字段与 secret 生命周期，不把 Windows 对象句柄删除替换为路径删除。
- [受限登录窗口](../../implemented/architecture/2026-12-22-rust-tauri-zcode-incognito-login-window.md)：部分重叠，保留全部调用者和一次性 flow 边界，平台存储另行实现。
- [桌面命令宿主](../../implemented/architecture/2026-12-20-rust-desktop-command-host.md)：保持无 Gateway、无 Bridge 管理 IPC，关闭时只回收自己持有的连接。无完全吸收或作废的既有笔记。

## Alternatives considered

系统 Keychain 可按签名提供更强的应用隔离，但已被用户针对本机重编译工作流明确替代；本次不重新引入。对 Mac 文件做快照后直接 unlink 最接近现有接口，却无法获得 Windows 的对象句柄删除语义，因此使用已存在依赖的 SQLite 行事务。复制 Windows DPAPI 文件代码并仅移除系统调用会遗失加密和身份核验，不采用。

## Testing

- ARM64 Mac 既有资料容器专项为 290 项通过、1 项原生专项忽略。最新跨平台工作区回归另见运行链切换笔记，不能把旧包级数字扩大成当前全部源码快照。
- Windows x64 同命令为 312 项通过、16 项原有专项忽略；Debian x64 存储与桌面分别为 142、146 项通过，桌面有 2 项原有专项忽略。三端受影响包的 `cargo clippy --locked --offline -p bridge-storage -p bridge-desktop --all-targets -- -D warnings` 通过。
- Mac 与 Windows 的既有 `bridge-zcode` 包级回归分别为 97、98 项通过，覆盖登录挑战、协议拒绝、Relay 身份、票据和连接回收。当前 Linux 登录协议专项和三端原生登录夹具结果见运行链切换笔记。
- Rust 与现有 Node 容器以合成数据双向验证 CMB1 和用途绑定；错误用途、篡改、缺失/截断密钥、链接、硬链接、公开权限与目录替换均拒绝。过期保存/清除、并发首写及密钥替换保留较新资料；忘记登录保留数据库并清除相符行。
- 桌面用例在 Mac 验证被动登录状态、无登录预检、忘记登录、HTTPS 导航白名单、flow 过期和取消。Windows、Linux 与 Mac 夹具都核对当前 session 捕获、保存、忘记和远端 `desktop_action` 拒绝；Linux CLI 仍不导出登录存储 API。
- Debian 首次执行缺少 Node，补入现有 Node 24 验证工具路径后通过互操作。未限定并发的扩大回归分别遇到目录锁和 Harness 重载失败，定向复跑及仓库规定的 4 线程回归通过；不据此放宽生产锁或重试写入。
- `node --test tests/private-credentials.test.cjs tests/desktop-credentials-ipc.test.cjs tests/rust-tauri-zcode-link.test.cjs tests/rust-tauri-zcode-original-ui-bridge.test.cjs` 在 Mac 为 22 项通过；Windows 为 17 项通过、5 项 Unix 专项跳过。新增权限合同核对 Mac/Windows 平台集合、固定窗口、远端 origin 和单一 completion 权限。Mac 独立源码快照先建立仓库约定的 `.tmp/` 测试根目录。
- ARM64 Mac 执行 `bash scripts/smoke-rust-macos-zcode.sh <zcode-login-native>`，实际加载官方 HTTPS 页面，由生产捕获脚本经原生 IPC 提交合成登录，再验证保存和忘记。两次正确配置均通过，回包只记录页面加载、资料隔离及完成结果。夹具命令包装生产 `ZcodeLoginWindow::complete`；Console 并发写入门禁由桌面回归覆盖。
- 反例仅通过构建覆盖将 capability 限定为 Windows：页面正常加载但 completion 无法完成，夹具明确失败；恢复 Mac 权限后再次通过。另一个反例移除 `CFFIXED_USER_HOME`，Foundation 前置检查拒绝，标记程序未启动。Mac 包含夹具的严格 Clippy 与 Windows 例子编译/严格 Clippy 通过。
- Windows 与 Mac 的原版桌面、Tauri 外壳及 ZCode 面板 Node 回归分别为 137 项通过。Mac 扩大回归首次因缺少 `pngjs`、`js-yaml`、`builder-util` 开发依赖失败；在独立目录按仓库锁文件安装开发依赖并禁用 lifecycle scripts 后复跑通过。
- 真实账号授权、完整人工交互、真实账号 Relay、Intel、签名及正式升级仍待验收；合成原生回执不替代这些证据。
- ARM64 `2.2.4` 登录修正候选及全部原生日志已通过 Xterminal 下载完成。本机核对 ZIP、sidecar、包内助手和产品身份，归档无 Python/Electron 或开发夹具；接续时 2,989 项快照摘要与工作树一致。候选摘要及主窗运行范围见[Mac 构建验收](../process/2026-12-23-rust-macos-formal-build-job.md)。

## Consequences

Mac 获得不依赖 Python/Electron 或钥匙串的登录存储及桌面接线，Windows 的删除边界仍由其原生对象句柄实现。资料目录密钥不提供同用户应用隔离，与已确认的 Mac 容器边界一致；SQLite 格式增加独立维护成本，不能伪装成旧 Electron 文件的自动兼容。secure_delete 清理正常数据库页中的旧值，不承诺底层存储或系统备份擦除。跨进程行事务不能授权一个已经变化的数据库路径；所有操作仍复核目录、数据库与密钥对象。
