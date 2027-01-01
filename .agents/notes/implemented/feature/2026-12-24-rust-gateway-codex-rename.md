# Agent Note: Rust Gateway Codex 会话重命名

Status: implemented

## Problem

原版工作台的 Codex 会话菜单在可配置的 live session 中提供重命名。Rust Codex 已有 Tauri 本机重命名用例，但 Linux bridge-cli Gateway 的同一 URL 仍会进入未实现分支，导致原版界面在 Rust 会话上无法完成标题写入。重命名是原生 thread 元数据写入，不能用列表缓存覆盖，也不能在超时后猜测首次写入是否生效。

## Decision

Linux Rust Gateway 现在提供已认证的 POST /api/sessions/{id}/rename。请求必须包含非空 request UUID 和 1–120 个 Unicode 字符的标题，使用 deny_unknown_fields 拒绝额外字段。操作只接受 host=local，并要求当前 thread 已由用户显式恢复、owner/runtime/generation 仍通过验证且来源是本机 Codex CLI 或 IDE。

入口复用 bridge_app::submit、Journal 和已有 Operation::Rename。LiveCodexThread 负责 idle 检查、原生 thread/name/set、thread/read 标题确认及 owner 复核。accepted 返回新标题并唤醒会话列表，rejected 返回未修改，unknown 返回 rename_result_unknown 且不会自动重试。未恢复的 thread、owner 变化、非本机来源和无效标题均在原生写入前失败关闭。

原版 web/shell/app.js 仅在 access.gateway=rust 时把稳定 request UUID 加到 Codex 重命名请求，旧 Python 和其他 provider 继续使用原有请求形状。Gateway live 快照只对 idle 的 CLI/IDE session 设置 canConfigure，Tauri 仍沿用本机命令宿主和原版 UI，不启动 Gateway、不绑定 HTTP、不增加迁移专用控件。

## 当场审计

- [Tauri 本机 Codex 显式重命名](2026-12-20-rust-tauri-codex-session-rename.md)已经定义 Rust 原生标题写入、owner 复核和 unknown 回执，本篇复用相同 Operation::Rename 进入 Linux Gateway。
- [显式恢复与纯文本发送](../architecture/2026-12-16-rust-codex-explicit-resume-and-text-send.md)继续限制 live owner 和不可重放写入；本篇没有开放隐式 resume。
- [桌面仅作本机命令宿主](../architecture/2026-12-20-rust-desktop-command-host.md)继续禁止 Windows Tauri 通过 HTTP 暴露此 Gateway 路由。
- [Rust Gateway 消息管理回执读取](2026-12-24-rust-gateway-message-management-runtime.md)和本篇都沿用当前登录、local host 和 live owner 边界，互不共享可变账本。

## Alternatives considered

把标题直接写入 Rust 会话索引或本地 SQLite 可以绕过 app-server，但会让索引和原生 thread 名称分叉，拒绝。收到超时后用同一 UUID 再发一次可以提高表面成功率，但原生 thread/name/set 没有幂等请求 ID，可能产生重复或未知写入，因此只保留 unknown 并要求用户核对。未恢复时自动 resume 再改名可以覆盖更多会话，但会唤醒用户没有明确恢复的执行者，违反现有 owner 边界。

## Consequences

Linux Rust Gateway 的原版会话菜单现在可以重命名已经明确恢复且空闲的本机 Codex CLI/IDE session，结果继续由原生 thread/read 确认并写入持久回执。请求 UUID 绑定完整 owner，重复请求只得到原有回执，不会再次派发原生写入。

实时执行者断开、原生确认超时或运行时身份变化时，标题可能已经被 Codex 接受但 Gateway 只能返回 unknown；用户需要刷新原生会话核对，网页不会自动重试。Desktop、SSH、WSL、其他 provider、真实 Windows owner 与真实 Linux 用户会话仍需单独现场验收。

## Verification

- cargo test --locked --offline -p bridge-gateway 通过，新增用例覆盖认证请求、稳定 UUID、未恢复失败、控制字符标题和未知字段拒绝。
- cargo check --locked --offline -p bridge-gateway、cargo fmt --all -- --check、cargo clippy --locked --offline --workspace --all-targets -- -D warnings 和 node scripts/check-rust-boundaries.cjs 通过。
- node --test tests/desktop.test.cjs tests/rust-tauri-original-ui.test.cjs tests/rust-gateway-codex-rename.test.cjs 通过，原版 Tauri UI 没有新增迁移专用控件，Rust 请求 UUID 只在 Rust Gateway 路由加入。
- 尚未连接真实 Linux Codex app-server，也未执行真实 Windows 安装包重命名 smoke；合成 owner 和 fake server 证据不替代现场验收。
