# Agent Note: Windows Rust 预览替换与回滚

Status: implemented

本篇保留多次 Windows Rust 预览安装及桌面 Gateway 的阶段性运行事实；其中打包、进程、listener、退出及烟测结果均属于当时版本的历史证据，不代表当前 Tauri 桌面提供 Gateway。当前桌面只作本机命令宿主，Linux `bridge-cli` 是唯一 Gateway 服务入口，见[当前宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)。

## Problem

Rust/Tauri 首轮 Windows 验收需要让用户从现有桌面入口打开预览版。独立启动会让用户难以确认日常入口是否已切换；直接覆盖正在运行的 Electron 文件会破坏加载中的程序，而复用旧版资料目录会把尚未迁移的认证、绑定和网关状态交给新格式读取。

## Decision

Windows x64 使用 Cargo Release 可执行文件制作自用预览 ZIP。打包清单逐项记录可执行文件、许可和说明文件的 SHA-256 与长度，包外校验文件记录 ZIP 摘要。需要嵌套资源时，归档路径统一使用 ZIP 规范的 `/` 分隔符；Windows 解压测试验证 helper 资源在安装前确实可被提取。清单与摘要用于检查包内一致性和传输损坏，不是发布者签名或来源证明。安装前核验 PE x64、文件清单、摘要与 WebView2 Evergreen Runtime；脚本不下载、不安装系统运行时。

用户退出安装路径下的 Bridge 后，安装脚本再次核验该目录无运行进程；不强杀程序、不触碰外部 Codex。安装脚本把旧安装目录原子移入工作树 `.local/windows-preview/<事务号>/previous-installation`，再将 Rust 程序放回原路径及原 EXE 名称。事务记录包含旧安装每个文件的 SHA-256 与新包摘要。交换失败时脚本恢复旧目录。旧版 NSIS 卸载器和注册信息保留在备份；回滚完成前不要运行旧卸载器。

回滚先要求目标目录无 Bridge 进程，逐文件核验预览内容与事务记录，再验证旧安装备份摘要，最后交换回原目录。桌面和用户资料仍分离：Rust 使用 `org.codexmobilebridge.rust.preview` 的新资料目录，旧版 Electron 资料、认证、绑定、信任设备与历史留在原位，不自动迁移也不被新网关打开。此替换是本机开发预览，不改变旧版协议或声明功能对等。

## Existing decisions reviewed

- [Rust 网关及桌面迁移](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)：继续定义完整迁移目标。本文只建立 Windows 可回滚观察入口，不降低 Python 退役的功能验收条件。
- [Tauri 桌面与 Linux CLI 宿主](../architecture/2026-12-16-rust-single-process-hosts.md)：保留 Linux CLI 的交互停止和脱离终端生命周期；当前桌面生命周期由[Tauri 桌面仅作本机命令宿主](../architecture/2026-12-20-rust-desktop-command-host.md)约束。本文中的 sidecar 与桌面 Gateway 安装结果均为历史记录。旧版原生会话和资料归属不能由安装交换接管。
- [旧版适配器的目录保留](../architecture/2026-12-04-codex-adapter-bundle-retention.md)与[同卷桌面备份交换](2026-11-14-local-macos-signing.md)：保留退出后替换、摘要核验和旧包回退原则；Windows 本预览无旧助手进程迁移和签名安装器。
- [网络设置](../feature/2026-11-29-network-settings-restart.md)：新旧安装使用不同网关资料，旧端口状态必须在切换前由用户正常停止。

## Alternatives considered

- 保留旧版安装并只侧载另一个预览 EXE：隔离最强，也不影响旧入口；但用户要求直接观察已安装入口切换，故不作为本轮结果。
- 生成正式 NSIS 升级包并复用旧产品身份：能保留标准卸载器体验，但 Rust 尚无数据迁移、旧产品协议兼容、正式签名及安装升级回滚验收，不可安全宣称为正式升级。
- 原位复用 Electron 资料目录：可以减少重新配置，但 Rust 预览要求新格式并拒绝旧网关 marker；强行共享会产生混写和凭据解释风险，因此保持资料目录隔离。

## Testing

最初 Electron 安装树备份仍由事务 `.local/windows-preview/20261216-201040-377/record.json` 保留；不要运行备份内旧 NSIS 卸载器。早期原位 Rust 预览事务为 `.local/windows-preview/20261217-081953-590/record.json`、`.local/windows-preview/20261217-090145-420/record.json`、`.local/windows-preview/20261217-134616-228/record.json` 与 `.local/windows-preview/20261217-144921-845/record.json`。2026-12-17 较早一代 Windows x64 Release ZIP SHA-256 为 `C4E8E9CDDBD144F50FDCC0C8054AF8C567A6F2C2B3E31134417BFA03BAB1C671`，安装事务 `.local/windows-preview/20261217-153254-819/record.json` 的 Rust EXE SHA-256 为 `815d38fc6d80970f510769c123cd27be6bedfba81ce7558e90bde757fc4148aa`，包内 Linux x64 helper SHA-256 为 `faf149255eb35b5058fe28ed47518598154ed5a813fa9ede4dc877395f1925b9`；安装六个 payload 文件均与当时事务清单一致。每次替换都保留其前一整棵安装树，隔离安装、备份和回滚测试通过。

2026-12-17 Debian WSL 对 `bridge-app`、`bridge-codex`、`bridge-transport`、`bridge-remote` 和 `bridge-gateway` 运行 `cargo test`：65 项 Codex、50 项 Gateway、4 项 application、10 项 transport、remote helper 2 项及 Gateway lifecycle 2 项通过，Codex 1 项忽略；同范围 Clippy、Rust 格式检查通过。Windows x64 MSVC workspace `cargo check`、10 个 Rust 包依赖边界检查及 `npm run verify-notes`（477 篇）通过。Windows 预览 package、六文件安装摘要及安装器隔离备份/回滚测试通过。Linux x64 helper release 构建成功；针对授权主机 `10.17.24.100` 的 v2 只读 smoke 返回 100 条会话与 22 个 Magpie 模型，当前模型存在、ID 为字符串，helper/cache 验证后清除。

2026-12-17 后续用户授权替换时，先核验安装路径中的唯一 Bridge Rust PID `42088`，尝试正常关窗后仅结束该预览进程；Codex App、daemon、CLI 和真实会话未触碰。安装事务 `.local/windows-preview/20261217-144921-845/record.json` 状态为 `installed`，替换前整树备份链仍保留。随后从新安装路径启动 Tauri Rust 预览，PID `43272` 的窗口标题为 `Bridge Rust`，六个文件摘要逐项与安装记录一致。架构分离后的最终构建再次通过受控安装替换事务 `.local/windows-preview/20261217-153254-819/record.json`；只停止经 PID、镜像名和绝对路径核验的 Bridge Rust PID `43272`，再启动新安装 PID `10204`，窗口标题仍为 `Bridge Rust`，六个 payload 摘要通过事务复核。首次设置密码及通过该 UI 登录尚未进行，不能据此宣称完整桌面会话验收。

Windows Rust 包将 Linux x64 `bridge-remote` binary 与完整性 sidecar 放入固定资源路径 `resources/remote/bridge-remote-linux-x64/`；安装 manifest 格式仍为 2。Rust stdio helper wire protocol 使用版本 2，新增只读 `ModelCatalog` 请求并明确拒绝 v1 帧；原位预览包因此携带新摘要的 helper。v2 helper 在 `10.17.24.100` 实际只读调用 List 与 Magpie ModelCatalog，验证 100 条会话、22 个模型与当前模型匹配；temporary helper/cache 已清理。这不是通过 Gateway HTTP/HostId 发起的端到端 smoke，也不验证真实 UI 登录。随后将 `Library` 与 `ModelCatalogReader` 保持为独立应用端口，并用组合型只读 `RemoteLibrary` 实现 HostId SSH factory；重跑 WSL 定向测试、Clippy、Windows x64 workspace check、架构边界和笔记门禁后重打包。事务 `.local/windows-preview/20261217-153254-819/record.json` 的六个文件摘要均已核对，当时运行的 Rust 窗口 PID 为 `10204`。包内 SHA 只检测一致性，不构成发行来源认证；产品级 helper 首次部署、升级确认和来源验证仍未实现。

2026-12-17 增加 SSH HostId SSE 只读快照轮询后重新构建并替换预览：ZIP SHA-256 `417122a7d08455d67badb0d378e36f5415ea00ca2b79a4f40acd11e596199e27`，Rust EXE SHA-256 `f7dff9e183066b37e6e0d143e16b9f483a7c88508cded440c72792e6133e4752`，安装事务 `.local/windows-preview/20261217-183237-238/record.json`。安装前核验并正常关闭唯一安装路径进程 PID `46380`；Codex、Magpie、daemon 和真实会话均未停止。安装后按事务逐项验证 6 个 payload 文件摘要并启动可见 Rust 窗口 PID `36752`，标题 `Bridge Rust`。窗口确认 Rust 控制台可启动、网关仍为停止状态、Codex 未连接；首次密码初始化、登录和真实 Gateway SSH SSE 仍未执行。该替换仅是预览，不代表 Python 客户端运行链已退役。

2026-12-17 v3 Observe 与 Direct Codex 旧回退移除后再次重建并替换预览：ZIP SHA-256 `ea33538fd325ef68dacef27d8495b451cb10ba099f0b4a94f4e818bc948de9aa`，Rust EXE SHA-256 `5a44a8ebb6f7f59771bc10723f29f3e9b4668eaa7f5cffd0327d94903a7c86e4`，包内 Linux x64 helper SHA-256 `327be38fcae9717e372d9cb84fdc613fc50240acedadf6ffa3c9ebe82f588a59`，安装事务 `.local/windows-preview/20261217-195409-263/record.json`。按绝对路径核验并退出旧 Bridge PID `36752`，未触碰 Codex、Magpie、daemon 或真实会话；新窗口 PID `31328` 启动，6 个 payload 摘要逐项通过事务校验。隔离安装/备份/回滚测试仍通过；首次密码初始化、登录、v3 Observe 真实 SSH Gateway 和 CC Switch 实机验收仍未完成。

随后仅因同步最终 Windows 文档重新打包（`-SkipBuild`，Rust/remote 二进制未变），按绝对路径退出 Bridge PID `31328` 并安装事务 `.local/windows-preview/20261217-201623-266/record.json`；六个 payload 摘要通过，启动新窗口 PID `49008`，标题 `Bridge Rust`。Codex、Magpie、daemon 与真实会话未触碰。再次同步该事务信息后仍只重打包文档（`-SkipBuild`），退出 PID `49008`，安装事务 `.local/windows-preview/20261217-202248-448/record.json`，启动窗口 PID `23944`，标题 `Bridge Rust`；六个 payload 摘要通过。该事务的首次密码初始化、登录、v3 Observe 真实 SSH Gateway 和 CC Switch 实机验收均未完成。

2026-12-17 本机 Skill 目录只读切片与 Direct Codex 旧连接退役后，使用 WSL ext4 重建 Linux x64 helper，再构建并原位安装 Windows x64 Tauri 预览。ZIP SHA-256 为 `d611ec67a813d0870786ef390aeb48b65b263d646be4968873a45c99df12cc34`，Rust EXE SHA-256 为 `8082c087f38c55d992593a7366e5a5b057d7e45f7d6fcd5edcaaa2a69c5e8475`，helper SHA-256 为 `33a04134c1a438a16c4b51350f7f13f480c8c2643e4e7d28a41b87598273a114`；事务 `.local/windows-preview/20261217-220037-329/record.json` 记录六个 payload 摘要与前一整棵安装备份。安装前仅核验并退出安装目录内 Bridge PID `23944`；正常关窗会隐藏窗口且进程继续驻留，因此再次核验该 PID 与绝对镜像路径后，只结束该 Bridge 进程。Codex App、CLI、Magpie、daemon 与真实会话未触碰。安装后启动可见 `Bridge Rust` PID `19864`，路径为原安装目录中的 `Codex Mobile Bridge.exe`；尚未设置独立预览密码、登录或连接真实 Codex runtime。隔离安装/回滚测试通过。当前工作树 `cargo test --workspace` 为 173 通过、1 忽略，Clippy 全 workspace 无问题，Windows MSVC workspace check 和 10 包边界检查通过；Python 直连/IPC/桌面定向回归 192 通过、6 跳过，前端 `npm run test:desktop` 为 2429 通过、9 跳过（Windows 通过临时 `python3` shim 运行 Harmony 资源测试），笔记校验 482 篇通过。兼容测试只证明 CC Switch/Magpie 合成目录测试通过及本机 Magpie `GET /v1/models` 返回 200/13 IDs；Rust app-server owner 预检失败且无 CC Switch 配置，真实 Rust Catalog API 尚未验收，详情见[Windows Codex 目录兼容 smoke](2026-12-17-windows-codex-catalog-compat-smoke.md)。Python 客户端运行链尚未退役。

2026-12-17 随后收紧迁移期 Python Direct Codex 可重连状态：本机必须同时存在当前控制 socket 和可用 proxy CLI；安装的 CLI 不再暗示 Bridge 会冷启动后台服务。Rust 本机 Skill 发送也已实现，在同一 live owner 下强刷 `skills/list`、校验 Skill ID、空闲态及 receipt 指纹。WSL ext4 定向测试通过：`bridge-app` 5 项、`bridge-codex` 74 项通过/1 忽略、`bridge-gateway` 54 项加生命周期 2 项通过、`bridge-storage` 14 项通过；对应 Clippy 和格式检查通过。Windows x64 `cargo check --locked --target x86_64-pc-windows-msvc --workspace` 编译 8 个 crate 通过；Python 直连/恢复/集成定向回归 233 通过、2 跳过；修改过的账号 UI/i18n Node 定向测试 41 通过。完整 `npm run test:desktop` 曾因 Windows 缺少 `python3` 命令在 Harmony 资源测试失败（其余测试 2428 通过、9 跳过），不能计为全量通过。

随后构建并替换 Windows x64 预览，ZIP SHA-256 `2b3fec4a5011d3c63e587ebb70c62c89d1bfa2dca71a0c4c961c12abbbb0adfd`，Rust EXE SHA-256 `310a2f1946e871a6cd6058c2ad8dcfbbc80e6cce794530a36b0cb2f473c45f38`，包内 Linux x64 helper SHA-256 保持 `33a04134c1a438a16c4b51350f7f13f480c8c2643e4e7d28a41b87598273a114`。隔离安装、备份、回滚测试通过；真实替换事务 `.local/windows-preview/20261217-232109-279/record.json` 保存六个 payload 摘要和上一安装整树备份。替换前按 PID 与绝对路径核验，只退出 Bridge PID `19864`；Codex、CLI、Magpie、daemon 与会话均未触碰。新预览启动为 `Bridge Rust` PID `6532`，安装目录与此前相同。尚未设置独立密码、登录、连接真实 Codex runtime 或执行真实 Skill/消息发送。该包仍不是 Python 运行链退役或全平台验收。

2026-12-18 重新构建并替换 Windows x64 Rust 预览，ZIP SHA-256 `2cadebde6d9fadb21f373b6363df99c95531b89dd04806c787d44edd5d1320aa`，Rust EXE SHA-256 `6e3b2f7c439ae9e6368e75d7aec056fc34c0052bfd24787d1d27546c43fa664b`，包内 Linux x64 helper v4 SHA-256 `ec62749fec87a510d3ce36cc3b0b52654230b19abf793916f87e178f806a41ba`。安装事务 `.local/windows-preview/20261218-005511-150/record.json`；替换前只按 PID、镜像名和绝对路径核验并结束旧 Bridge PID `6532`，未触碰 Codex App/CLI、Magpie、daemon 或真实会话。安装后六个 payload 摘要逐项匹配事务记录，新预览以 `Bridge Rust` 窗口启动（PID `48148`）。Rust `bridge-codex` 回归 83 项通过、1 项忽略；CC Switch/Magpie 目录合成契约仍有覆盖，但本机 Gateway 未启动、未登录，当前 Rust app-server owner 也尚未通过预览链路核验，因此本次没有真实已安装 Gateway/provider 互通验收；CC Switch 无已确认的活动 profile。安装时远端 v4 helper 尚未实测；随后完成的 helper 烟测见下段。该预览供用户观察，不代表 Python 客户端运行链或全平台验收完成。

随后使用同包 helper 在授权 SSH 主机 `10.17.24.100` 完成 v4 只读烟测，详细记录见[Rust SSH helper v4 Magpie 目录只读烟测](2026-12-18-rust-helper-v4-magpie-catalog-smoke.md)。确认 100 条索引行中有 Magpie thread，原生只读目录返回 22 个模型且当前模型存在；临时 helper 和 cursor key 已清理并核实版本+摘要缓存目录不存在。该测试验证远端 helper/Magpie，不验证 Windows Gateway HostId HTTP、Tauri UI 或 CC Switch 实机。

2026-12-18 建立 `bridge-control` 与 `bridge-gatewayd` 后再次构建、原位替换 Windows Rust 预览。新包将 Tauri 控制端和 Gateway worker 分为两个进程，ZIP SHA-256 `3270c4a5e56ca530ff2a82d6e80972ae19ba617c1e95da932dbf71fa2f275617`，桌面 EXE SHA-256 `941f9a88c8d7cd01965a248b401b81a7ec9f7379d43036565641b731bc836a31`，`bridge-gatewayd.exe` SHA-256 `5aff59269846aeeece88bb30d2626727aed7ffdeb630343a5d74675fbdbb3f62`，事务 `.local/windows-preview/20261218-030237-319/record.json`。安装前按 PID、名称与安装绝对路径核验并只退出 Bridge PID `48148`；当时 UI 显示 Gateway 停止，未停止 Codex App/CLI、Magpie 或其他进程。隔离安装/篡改拒绝/备份/回滚脚本通过。启动新预览 PID `32628` 后，通过 UI 启动 loopback Gateway，profile 的 `lan=false`；强制退出 Tauri 控制端后，worker PID `5820` 与 HTTP 仍存活，随后重新打开窗口 PID `8724`，UI 显示同一个 Gateway 运行中，worker PID 未变。`GET /` 使用正确 Host header 返回 200；该 smoke 验证控制端进程退出后的存活与重新接管，不等同托盘菜单正常退出的 GUI 自动化。测试完成后预览窗口和 loopback Gateway 保留运行，供用户观察。

Direct Codex 真实目录尝试通过显式忽略的 Windows smoke 执行；`LocalRuntime::connect_existing` 在 socket owner 预检返回 Winsock 10061，测试未发送 `config/read` 或 `model/list`，也未绕过 owner 限制。本机 Magpie `/v1/models` 无凭据 GET 返回 200、13 项；Rust Codex/Gateway 合成 CC Switch/Magpie 目录回归为 143 通过、1 忽略。CC Switch 未发现活动 profile；当前 Gateway app-server/owner 和登录链仍未验收，因此这些结果不能表述为 Windows Tauri provider 端到端兼容。Linux ext4 控制 crate/桌面 crate 7 项控制与 worker 测试、2 项 desktop tests 通过，桌面包包含 sibling worker；Linux GUI smoke 因 Debian WSL 缺少 Xvfb/Openbox 未运行，macOS 未验证。Python 客户端运行链仍未退役。

## Consequences

用户现在可从原入口启动最新 Rust 预览，并按事务链逐代回滚：最新事务恢复前一 Rust 预览，早期 Rust 事务再恢复 Electron 安装树。各代资料仍分离，Codex 原生 App、CLI、运行时和会话不受安装脚本控制。备份会额外占用磁盘空间；WebView2 缺失时需由用户另外准备；旧卸载注册仍指向备份内 NSIS 文件，若误运行会破坏预览入口。Rust 新预览仍须用户首次设置独立网关密码；本机 Codex owner proof、登录后的真实 session UI/控制尚未验收。SSH HostId 远端列表/历史 Gateway 路由已有旧包实测，v2 模型目录有真实 helper 直连 smoke；v3 Observe 和新目录 Gateway HTTP 路由尚未在目标主机或已安装 UI 验收。正式产品身份、资料恢复迁移、签名与全功能平台验收全部完成前，不应将本地预览替代视为 Python 运行链退役。
