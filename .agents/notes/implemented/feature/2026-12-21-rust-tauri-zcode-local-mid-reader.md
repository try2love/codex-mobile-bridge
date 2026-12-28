# Agent Note: Rust/Tauri ZCode 本机 MID 受信读取

Status: implemented

## Problem

链接 parser 只能证明输入 URL 符合官方格式，不能证明链接属于当前电脑上的 ZCode 原 App。旧 Electron 实现从 `desktop-sessions/settings.json` 选择 `discovered.zcode.dataDirectory`、`zcodePrototype.dataDirectory` 或 `~/.zcode/v2`，再直接读取 `telemetry-state.json`；它没有拒绝链接目录、没有大小限制，也没有检查文件在读取期间是否被替换。若 Tauri 继续返回 `localMidVerified: false` 并让后续调用自行判断，renderer 可能把未绑定的 MID 当成本机设备。

## Decision

新增 `rust/desktop/src/zcode_mid.rs` 作为 Tauri adapter 内的只读受信 reader，保持 `bridge-zcode` 纯协议 crate，不把文件系统或 Tauri 依赖放进链接 value object。ZCode 特定目录/JSON/MID 规则留在 desktop；Unix 当前 UID 与跨平台 no-follow 文件打开原语统一由 `bridge-platform` 提供，Desktop 不直接依赖 `libc`。reader 只接受现有 legacy data directory 和 Rust 启动时确定的用户 home，不接受 renderer 任意路径，也不读取 `zcode-official-auth*.enc`、JWT、账号或 Relay 数据。

保留旧配置优先级：`discovered.zcode.dataDirectory` 优先于 `zcodePrototype.dataDirectory`，两者都没有时使用用户 home 下的 `.zcode/v2`。每个候选目录都必须是绝对、规范化、非 symlink/reparse 的目录，并通过现有 `bridge_platform::inspect_local_directory` 的原生目录身份检查；Unix 还要求当前用户拥有且目录不对组/其他用户开放。`desktop-sessions` 和 `settings.json` 同样拒绝链接目录或文件。

`telemetry-state.json` 使用跨平台 nofollow/no-reparse 打开，限制为 1 MiB，执行读取前、打开句柄和读取后的文件身份比较。读取同时保留已验证 parent 的 `LocalDirectoryIdentity`，核对打开句柄实际路径对应的 parent，再在读后复核 parent object id；目录被替换时即使叶文件重名也拒绝。Unix 以目录 fd 相对打开各路径组件和 no-follow 文件；Windows 逐段检查并再核验目录 object id，打开后再由 handle 实际路径重核 parent，拒绝重解析点/目录代次变化。资料路径文本逐段拒绝 `.` 和 `..`。JSON 只读取 `deviceMid` 字符串，要求非空、无边界空白、无控制字符且 UTF-8 字节长度不超过 128。缺失本机目录或 telemetry 时返回不可用，损坏、链接、超限、身份变化和不匹配均 fail closed。`zcodeOfficialParseLink` 先解析 URL，再通过 `RemoteLink::require_local_mid` 精确绑定本机 MID，只有成功时才返回 `localMidVerified: true`；命令不保存链接、不连接 Relay、不获取 token。

这段实现不会在 Tauri startup 期间唤醒或创建 `.zcode` 目录，也不把 legacy 设置迁移到新的 Rust profile。后续如需支持用户选择数据目录，应新增后端先验证再持久化的专用 command，不复用未经验证的通用 picker 返回值。

## Alternatives considered

- **继续只返回未核验链接** — 保留旧 parser-only 语义，无法形成本机设备 owner 边界，因此拒绝。
- **让 renderer 读取 telemetry 或提交任意路径** — 会把路径、symlink 和竞态判断放回不可信 UI，并可能暴露本机资料，不满足 Tauri 权限边界。
- **复用旧 Electron/Python holder** — 会重新引入旧 runtime、local-service 和跨进程凭据 owner，不能作为 Rust 迁移路径。
- **把 reader 放入 `bridge-zcode`** — 协议 crate 会依赖操作系统和文件格式，破坏当前 provider/domain 边界，因此保留在 desktop adapter。

## Consequences

新的链接命令现在可以证明 SID/MID 与当前本机 ZCode telemetry 记录一致，但只覆盖本机身份读取。官方登录、系统安全凭据、fresh ticket、Relay handshake、设备在线状态和 workspace/session 读取仍未迁移；旧 Electron/Python consumer 继续作为行为对照，不能据此宣称 Python 客户端运行链已退役。

## Verification

- 当前 Windows x64 `cargo test --locked --offline -p bridge-zcode -p bridge-platform -p bridge-desktop`：199 项通过、8 项忽略；覆盖 legacy precedence、默认目录回退、损坏/缺失/超限 telemetry、链接文件拒绝、父目录代次替换拒绝、dot-component 拒绝、Tauri command 的匹配/不匹配 MID、`bridge-platform` no-follow 打开和 ZCode 登录合同。
- 三 crate strict Clippy、`cargo fmt --all -- --check` 与 Windows MSVC `cargo check --locked --offline --tests`：通过；13-package Rust architecture boundary 通过。
- Linux ext4 合成结果：`bridge-desktop zcode_mid::tests` 6 项通过、`bridge-platform verified_file::tests` 2 项通过，ZCode login 定向 12 项通过、三 crate Linux strict Clippy 通过。完整 ZCode crate 另有一项 `relay_rpc::tests::timeout_kicked_bad_ack_and_close_are_terminal_without_automatic_replay` 50 ms timing fixture 收到 `Timeout` 而非 `Kicked`，单独复跑仍失败；该 Relay 测试未由本切片修改，不据定向测试宣称完整 Linux ZCode suite 通过。
- `node --test tests/rust-tauri-zcode-link.test.cjs`：通过，确认 adapter 仍只通过 `desktop_action` 调用 Rust command。
- 未读取真实 ZCode telemetry、未执行官方登录或 Relay 连接；Windows ACL owner、macOS/Linux 原生平台包和真实 ZCode 设备验收仍待后续切片。
