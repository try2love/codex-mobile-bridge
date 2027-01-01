# Agent Note: Linux 桌面的 ZCode 登录由系统密钥环保护

Status: implemented

## Problem

原版 Linux 桌面要求可用的系统密钥环。Rust 桌面能核对本机远控链接，登录页还缺少能保护密文的系统凭据存储。直接沿用 Mac 资料目录中的密钥会让复制目录的人同时取得密钥和登录资料。

## Decision

复用 [Mac 的单行登录事务](2026-12-29-rust-macos-zcode-profile-vault.md)和[隔离登录窗口](2026-12-22-rust-tauri-zcode-incognito-login-window.md)。Linux 使用 `secret-tool` 将随机密钥写入 Secret Service，并按应用、资料路径摘要和密钥标识回读验证。私有目录的 `.credential-vault/zcode-key-id` 只保存密钥摘要，SQLite 保存加密登录行。首次发布密钥时锁定私有目录，防止并发写入覆盖。保存与连接前复核本机链接。写入、读取及忘记登录都核对资料目录、登录行和密钥身份。连接存续时若密钥消失，复核失败会终止绑定并保留密文。Linux Tauri 桌面获得当前官网 session 的 completion 权限，`bridge-cli` 网关不获得桌面登录命令。

## 关联决策审计

[官方远控](../../proposed/architecture/2026-12-21-rust-tauri-zcode-official-remote.md)保留只读 Relay 和真实账号的验收范围。[Linux 云账号](2026-12-31-rust-linux-cloud-web.md)使用同一系统服务，云设备和 ZCode 使用不同的条目标识。[Windows 登录文件](2026-12-22-rust-storage-windows-zcode-login-file.md)由 DPAPI 保护。原生回执与连接权限各自继续由原决定约束。

## Alternatives considered

把登录直接交给密钥环可以省去 SQLite，但按属性覆盖登录无法同时比较原行版本、数据库对象和目录身份。分开存放密钥和密文可以继续用事务拒绝迟到写入，也能在忘记登录时只清除当前行。

## Testing

`s49-linux-ci.log` 和 `s51-linux-ci.log` 在独立 D-Bus、Secret Service、Xvfb、HOME 和资料目录中通过 10 项 Rust storage/credential-vault 负例与回归，以及 1 项桌面 `zcode_official_forget_clears_only_the_rust_login`。用例覆盖首次只读、保存、回读、忘记、密钥缺失、密钥替换、链接替换、并发首写、错误代次、旧资料保护和主窗 `desktop_action` 拒绝。`s50-deb-window.log` 核对 Linux 桌面退出后进程结束、无 Gateway listener 和无 Gateway 日志；`s50-deb-cli.log` 与 `s50-deb-web.log` 核对 Linux CLI 包、工作台、脱离后重接和确认停服。

## Consequences

Secret Service 锁定会中断读取，首次密钥发布中断可能留下未引用的条目；读取不会在已有密文上自动生成新密钥。真实账号授权、跨设备 Relay、ARM64 Linux 和签名仍需另验。
