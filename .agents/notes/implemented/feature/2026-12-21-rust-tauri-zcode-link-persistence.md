# Agent Note: Rust/Tauri ZCode 官方链接持久化

Status: implemented

## Problem

旧 Electron 将已经通过本机 MID 校验的官方链接保存为 profile 根目录的 `zcode-official.json`，而 Rust/Tauri 第一段只解析链接、不保存配置。若直接复用旧文件写入，会让新旧 writer 共享资料目录；若把链接和登录密文混在一起，又会扩大凭据迁移边界。链接保存还必须保证错误 MID 不覆盖已有有效配置。

## Decision

新增 `zcodeOfficialSaveLink` 和 `zcodeOfficialReadLink` Tauri actions。保存请求严格只接受 `{link}`，先由 `bridge_zcode::parse_link` 规范化 URL，再读取受信本机 `telemetry-state.json` 并调用 `RemoteLink::require_local_mid`；只有本机 MID 精确匹配才通过。保存内容固定为 Rust 资料目录中的 `{ "link": canonical_url }`，使用 `bridge_storage::replace` 临时文件、`sync_all` 和原子替换，不保存 SID/MID/name/app_version、账号、JWT 或 Relay ticket。

读取优先使用新 Rust 资料目录。新文件不存在时，才对旧 `legacy_data_dir/zcode-official.json` 做非破坏性只读候选；旧目录先经过同一受信 MID/目录检查，旧文件只接受单一 `link` 字段，任何坏 JSON、未知字段、链接文件、超限或 MID 不匹配都 fail closed。旧文件不改写、不删除，也不从 `zcode-official-auth*.enc` 恢复链接。原有 `zcodeOfficialParseLink` 保持纯读取和无副作用。

命令只返回链接规范化结果、SID/MID 和 `localMidVerified`，并明确 `connected:false`/`available:false`；本切片不实现官方登录、系统安全凭据、Relay handshake、设备上线或 workspace/session 读取。

## Alternatives considered

- **继续只解析不保存** — 不能保留用户明确保存的官方链接，后续每次都必须重新粘贴，因此不足以形成配置迁移边界。
- **直接覆盖旧 profile 文件** — 会让 Rust 与旧 Electron/Python writer 共享资料目录，并可能破坏旧版本回滚，所以拒绝。
- **把链接写进认证文件或保存 token** — 混淆非秘密配置与凭据 owner，扩大秘密暴露面，因此拒绝。
- **让 renderer 直接写 JSON** — renderer 不能决定本机 MID、文件身份或原子写入，保存动作必须由 Rust command 完成。

## Consequences

Windows Rust/Tauri 现在可安全保存并重新读取已绑定本机的官方链接，同时保留旧链接文件作为只读兼容候选。链接配置仍不会使设备登录或 Relay 连接自动发生；Python/Electron 官方远控 consumer、凭据和远端协议仍属于后续迁移范围。

## Verification

- `cargo test --locked -p bridge-desktop zcode_`：4 项通过，覆盖 canonical 保存/读取、错误 MID 不覆盖已有文件、legacy MID reader、坏 telemetry 和链接文件拒绝。
- `cargo fmt --all -- --check`、`cargo clippy --locked -p bridge-desktop --all-targets -- -D warnings`、`node scripts/check-rust-boundaries.cjs` 和 `npm run verify-notes` 需在全套回归中保持通过。
- 未读取真实 ZCode 凭据、未登录官方账号、未连接 Relay，未修改旧 profile 文件；真实设备/跨平台验收仍待后续切片。
