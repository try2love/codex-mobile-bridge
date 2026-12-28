# Agent Note: Windows Electron Profile 到 Rust 资料迁移

Status: implemented

## Problem

Tauri 预览使用新的 Rust profile 目录，但 Windows 用户的旧 Electron 设置位置由
`bridge-location.json` 指向另一目录。直接切换会让用户丢失 Codex home 和本机语言
偏好；整目录复制又会把 Python Gateway、旧账号/凭据、云绑定和桌面运行记录带入
新运行时，且新旧版本可能同时写同一资料。

## Decision

Rust `Directory` 固定使用 `local_data_dir()/org.codexmobilebridge.rust.preview/rust-gateway`，目录 namespace 是 Rust 资料兼容身份，不从 Tauri bundle identifier 推导。后续正式 app id/version 切换必须继续使用此 Rust profile 根，不得因 bundle identity 变化而产生空白配置或让预览与正式版分裂写入。Tauri/WebView 本机缓存路径可能跟随 bundle identifier 改变；它与主 Rust `Directory` 分离，不承载 Rust 账号、凭据、会话或 Journal，UI 偏好如需保留另按字段评估。

Tauri 在打开独立 Rust `Directory` 后，仅当 Rust profile 尚未配置时读取当前用户配置
目录中的 `codex-mobile-bridge-desktop/bridge-location.json`，解析旧 `dataDir`。
迁移器只接受非链接目录、普通 `config.json`/`desktop.json` 文件和受限 JSON；读取
期间复读两份源文件以发现并发变化，文件上限各 1 MiB。它只导入 Codex home、端口、
LAN 开关、私网 IPv4 绑定、UI 语言、用户名、会话时长及通过
`pbkdf2-sha256` / 600,000 iterations 核验的登录 salt/hash。自动启动始终关闭，旧的
通知、IP 访问策略、连接、自定义可执行路径和 IPC 地址不会导入。

Rust `profile.json` 保存成功后写 `legacy-migration.json`，记录迁移源、时间、源文件
大小/SHA-256 和字段范围。旧资料原地保留、不修改、不删除；旧账户库、登录 session、
设备绑定/信任、云账户、凭据库、会话历史及其他 JSON/SQLite 不复制。若旧认证是免密、
算法/迭代数不兼容或找不到旧文件，迁移器不改源数据、不建立 Profile，应用留在
本机初始设置。迁移前应退出旧 Bridge，防止两个版本并行写源资料。

Linux `bridge-cli` 只在首次交互 Setup 中由用户按 Y 后复用此白名单迁移；等待确认期间再次解析旧 `bridge-location.json` 并核对其仍指向同一规范化源目录。后台 worker 不扫描旧桌面位置，账号、凭据、绑定、历史、通知与 Gateway 运行记录仍不迁移。CLI 专属确认和 pointer 校验见[Linux Ratatui 首次运行的旧 Profile 导入](../feature/2026-12-22-rust-cli-legacy-profile-import.md)。

本决定取代[仅使用独立 Rust 资料目录的早期边界](2026-12-20-rust-desktop-command-host.md)
中“不导入旧资料”的宽泛说法；不改变桌面不运行 Gateway 的架构决定，也不代表其余
旧数据已完成迁移。

## Alternatives considered

整目录复制或继续直接打开旧目录会携入旧 Python runtime 控制文件、秘钥和协议状态，
并绕过 Rust Directory 的 schema/单写者保护。只迁移设置、不带密码校验器会迫使用户
重置原账户；自动迁移免密登录则会创建难以安全解释的本机身份。因此采用字段白名单和
兼容 PBKDF2 verifier，其它身份模式明确要求本机重新初始化。

## Consequences

旧目录和账户等数据继续留给旧实现，对照测试和手工回滚仍可用；Rust 程序不会借用旧
Python worker、进程、HTTP 服务或凭据存储。Rust profile 只有一份写入者。账号、设备、
配对、信任历史及会话状态仍需独立迁移契约，不能因这次 Profile 导入而宣称完成。

## Verification

- `cargo test --offline -p bridge-storage -p bridge-desktop`：44 项通过，覆盖 Profile
  导入、原密码摘要验证、语言/LAN/Codex home 保留、关闭 auto-start、源资料不修改、
  迁移清单、重复启动幂等和不支持身份模式失败关闭。
- Tauri 启动调用迁移器的路径在 Windows 安装包真实首次启动迁移仍需验收；当前开发机
  Rust profile 已配置，不能将合成测试冒充现场用户资料迁移。
- Python/Electron 账号、云、绑定、信任和会话数据迁移均未完成。
