# Agent Note: Windows Rust/Tauri 无 Gateway 预览原位验收

Status: implemented

## Problem

旧 Windows Rust 预览仍在 Tauri 进程内提供 Bridge HTTP Gateway。用户要求桌面不再承载自己的 Gateway、不使用 Bridge 命名管道或 Unix socket，并要求退出桌面时整个程序结束；唯一持续服务入口是 Linux `bridge-cli`。源码改动只有在新包覆盖实际安装并经过现场检查后，才能证明用户可观察到新的 Windows 生命周期。

## Decision

用 Windows x64 Rust/Tauri 预览包替换现有 Bridge 安装，保留安装脚本生成的完整回滚事务；正常退出旧版主窗口后执行安装，随后从固定安装目录显式启动新 Tauri 程序。安装包不包含或启动 `bridge-gatewayd.exe`；Tauri 桌面没有 Bridge HTTP listener 或 Bridge 管理套接字。当前已安装版提供本机命令 UI，主窗口关闭会结束整个进程。Linux `bridge-cli` 的独立服务生命周期不变。

## Artifacts

- 版本：`0.1.0`
- ZIP SHA-256：`ba1264a4ce9c2013666d8a2c43fd4b50991a0c085f814c6d8a5f09cf66034988`
- Tauri EXE SHA-256：`8bd76a738fec08016ca548d86b3f9220bca15f7ba120e21894c55bd0c8aadc8d`
- 安装事务：`.local/windows-preview/20261220-043059-220/record.json`
- 安装目录：`C:\Users\Administrator\AppData\Local\Programs\Codex Mobile Bridge`
- Rust 本机资料摘要：7 个文件，SHA-256 `5f2187d9dcefbd9b4dbd2f2d8de5b2d0b3109ed91c5e9126eabecc90dc1fa550`

2026-12-20 最新安装事务：`.local/windows-preview/20261220-061600-351/record.json`，版本 `0.1.0`，ZIP SHA-256 `a4d6f2e451cf26fb2bdf5ba53ce5b1bc2a43b7fc1d0a85971af6a7d7b7cbbb7a`，安装 EXE SHA-256 `0be54bf7fbaedbb22d49cde23acfe3f5559cedf330d529085f6f134159c042e9`。事务状态为 `installed`，新旧安装各 4 个 payload，旧安装备份保留于该事务目录。

2026-12-20 会话索引搜索更新事务：`.local/windows-preview/20261220-071020-730/record.json`，版本 `0.1.0`，ZIP SHA-256 `4377a393d794c1a53bbd6339d057a999e9bf520a9b716ac31c45707c276308b7`，安装 EXE SHA-256 `74bc252bcad7736503c8b1b4363c6dc8f766c4c6d1c89f9bed2785f86595d862`；事务为 `installed`，旧文件备份由安装器保留。

2026-12-20 单会话状态更新事务：`.local/windows-preview/20261220-081007-341/record.json`，版本 `0.1.0`，ZIP SHA-256 `aa83d11ce9c0e781a47136145523443541848d9ea1d52973807b59477705dadd`，安装 EXE SHA-256 `e9e36b5907b768fc7b40884d78dce561b1025908dcc96424dd17f204447d7e70`；事务为 `installed`，四个 payload 与旧文件备份均由安装器校验保留。

2026-12-20 Git 只读面板与前端边界护栏更新事务：`.local/windows-preview/20261220-155341-490/record.json`，版本 `0.1.0`，ZIP SHA-256 `0cb41e2ecdd000c3af13897ff0cccdd77d06a2a03db3aebcca58d602b1edd467`，安装 EXE SHA-256 `60bb2b4c25a004782f42a68e56aeed694becf564b2f3f4a1396a92750e24db4d`；事务为 `installed`，四个 payload 摘要匹配，旧安装备份保留。

2026-12-20 profile 只读诊断面板更新事务：`.local/windows-preview/20261220-160119-886/record.json`，版本 `0.1.0`，ZIP SHA-256 `2aed8ec82bc2e09da6fc1608153f02fe0565f65f1d6e7609914256e50dcdaba8`，安装 EXE SHA-256 `ce9e0f9a1e5f9752d362a303fdd969fa40de1338c614648d4021215106a96500`；事务为 `installed`，四个 payload 摘要匹配，旧安装备份保留。

2026-12-20 工作区文件预览更新事务：`.local/windows-preview/20261220-161222-024/record.json`，版本 `0.1.0`，ZIP SHA-256 `3a9442bd88c12f5592a7b74727a393ef0c91401e3833aa66f622619220f3c547`，安装 EXE SHA-256 `c8b1a72987acc1083c8f6c7ce6f8ccd699c169168aeed32e5e20760524fcc901`；事务为 `installed`，四个 payload 摘要匹配，旧安装备份保留。

2026-12-20 Claude 历史 fail-closed 更新事务：`.local/windows-preview/20261220-162104-544/record.json`，版本 `0.1.0`，ZIP SHA-256 `e110b698e74851535b173d57b5d2ec2134772a34ebb001c3367442490900b165`，安装 EXE SHA-256 `57e5ae4bf30cfa50741423d69eead0015bf4ad4b4314c8075f6285c039cf6fc3`；事务为 `installed`，四个 payload 摘要匹配，旧安装备份保留。

2026-12-20 Codex Skill 选择器更新事务：`.local/windows-preview/20261220-163124-758/record.json`，版本 `0.1.0`，ZIP SHA-256 `3ffdbba600fa0d91180136784e14feea01d10016e4d201bc7886222e23900d31`，安装 EXE SHA-256 `8f080f82e001bd0fa4ee0e8d5a510ad71bba7c222393113da98d30aa482dd937`；事务为 `installed`，四个 payload 摘要匹配，旧安装备份保留。

2026-12-20 Codex stop 控件更新事务：`.local/windows-preview/20261220-164426-879/record.json`，版本 `0.1.0`，ZIP SHA-256 `f482c9dbb069ebecadbd4abc68baea59a64d821e04233e7981c57c0d22a4614d`，安装 EXE SHA-256 `e4498565821664cb95b2015b7c6061392b3ac274205c6e96c917d9b7d10e433b`；事务为 `installed`，四个 payload 摘要匹配，旧安装备份保留。

2026-12-20 Codex 发现诊断更新事务：`.local/windows-preview/20261220-170507-386/record.json`，版本 `0.1.0`，ZIP SHA-256 `99865d7a40fc7815e0073e8d0fe145afe50e161536872755d32823f9972f9445`，安装 EXE SHA-256 `a962b94ad8b51470f81b036fb8eee55029c0446d6b66c5e94157830c1b48352e`；事务为 `installed`，四个 payload 摘要匹配，旧安装备份保留。

2026-12-20 Codex 诊断 UI 与 revisions 更新事务：`.local/windows-preview/20261220-171801-740/record.json`，版本 `0.1.0`，ZIP SHA-256 `d591d451e35fdb81cb5bb7a5a28a1008a058091ef1bf984b5dade390f3e0827b`，安装 EXE SHA-256 `e8b7351b2102fabc90db34a1b684fc30fee17283b46e12fc6e76459ae1569289`；事务为 `installed`，四个 payload 摘要匹配，旧安装备份保留。

2026-12-20 Codex 新建会话、诊断 UI 与 revisions 完整更新事务：`.local/windows-preview/20261220-174357-523/record.json`，版本 `0.1.0`，ZIP SHA-256 `0a52d79940222ea263c7adf17d89212050c2cb9646a0c4dbe525ad1c71a5d8b4`，安装 EXE SHA-256 `19976eefc806585c07f8d197ccf3220b7c2e377a9ee43277e517b27eada4466b`；事务为 `installed`，四个 payload 摘要匹配，旧安装备份保留。

## Verification

- `npm run build:windows:rust` 成功；manifest v4 仅含 4 个 payload 文件，ZIP 恰有 5 个文件（另含 manifest），没有 Gateway、helper 或资源目录；包 SHA-256 与 `.sha256` 一致。
- `powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/test-rust-windows-preview-install.ps1` 通过；覆盖新四文件包安装、摘要篡改拒绝、v3 manifest 拒绝、旧六文件事务恢复、崩溃恢复、幂等和回滚。首次测试发现安装脚本仍要求旧 helper 目录；安装器现改为要求无资源目录，重跑全套隔离测试通过。
- WSL Debian ext4 上 `cargo fmt --all -- --check` 与 `cargo test --offline --locked -p bridge-desktop -p bridge-cli` 通过：Tauri 14 项、CLI 5 项和 PTY 生命周期 3 项。
- `cargo clippy --offline --locked -p bridge-desktop -p bridge-cli --all-targets -- -D warnings -A clippy::collapsible_if` 通过。未忽略该 lint 的首次运行仍被既有 `rust/codex/src/catalog.rs` 嵌套 `if` 提示阻断。
- `node scripts/check-rust-boundaries.cjs` 验证 11 个 workspace crate；另静态拒绝 Desktop 依赖 Gateway/Axum 或新增 TCP listener。`bash -n scripts/smoke-rust-linux.sh` 与 `git diff --check` 通过。
- 本次安装前核对 PID `42108` 属于安装目录中的 Bridge EXE，8787 无 listener；正常关闭主窗口后进程退出。安装事务已验证状态为 `installed`，新包 4 个 payload 文件及旧安装 6 个回滚文件的 SHA-256 全部匹配。当前本机 Rust 资料仍为 7 个文件，目录摘要与替换前一致。
- 安装后 PID `54320` 正常显示 Tauri 主窗口，桌面目录没有资源目录或 Gateway/helper 文件，8787 无 listener。关闭主窗口后整个进程退出，再启动 PID `34428` 留给用户观察；重开后仍无 8787 listener。
- WSL Debian ext4 上运行 `bash scripts/cargo-linux.sh test --locked -p bridge-desktop -p bridge-cli`：Tauri 14 项、CLI 5 项和 PTY 生命周期 3 项通过。`node scripts/check-rust-boundaries.cjs` 验证 11 个 crate；Linux GUI Xvfb/D-Bus smoke 未在 Windows 上运行。
- CC Switch/Magpie 不经 Windows Gateway 进行端到端验证。本次只确认了桌面无服务及正常退出，不代表这些 provider 已有 Tauri 桌面 API。
- 最新事务由 `npm run build:windows:rust` 构建并原位替换。安装版首页实际显示“桌面版不运行 Gateway 服务”和 Linux CLI-only 说明；未点击会话列表或历史按钮，没有读取会话正文。窗口 X 关闭后，该事务对应的 PID `41436` 已不存在；随后重开 PID `52472`，获得可见主窗口且自身没有 TCP listener 或安装目录内伴随进程。桌面保持运行供用户观察。
- 最新包 manifest 的四个 payload 摘要与安装记录一致；旧安装四个文件的回滚备份保留。安装过程仅替换 Bridge 文件，没有关闭 Codex App/CLI，也未启动 Gateway 或读取 Codex 会话。新历史按钮的代码与合成回归见[Tauri 本机 Codex 会话历史](../feature/2026-12-20-rust-tauri-codex-session-history.md)。
- 按此前 CC Switch/Magpie 兼容请求，在当前 Tauri 界面显式尝试一次 `codexCatalog` 只读目录读取。连接现有 Codex control socket 时以 Winsock `10061` 拒绝，未取得原生身份或模型目录；该路径在 `config/read`/`model/list` 前失败关闭，没有启动 daemon、切换 provider、发送写 RPC 或读取会话正文。它不构成 Windows CC Switch/Magpie 真实 owner 兼容验收；Rust fixture 与[远端 Magpie v5 helper 烟测](2026-12-20-rust-helper-magpie-v5-live-smoke.md)是独立证据，当前 CC Switch 活动 profile 仍未验收。
- 会话索引搜索包原位替换后，安装 EXE 摘要与事务及包清单匹配。通过 `CloseMainWindow` 关闭 PID `15156` 后确认该安装程序退出，再启动 PID `16224` 留给用户观察；重开进程自身没有 TCP listener。没有启动/停止 Codex、切换账号或 provider、发送消息或读取历史正文。
- 单会话状态包安装后启动 PID `50872`，窗口标题为 `Codex Mobile Bridge`，安装 EXE 摘要与事务匹配；进程没有 TCP listener，唯一子进程为系统 WebView2。未点击状态按钮，因为当前没有可核验的 Codex owner/socket；没有启动、恢复、停止 Codex 或读取真实会话。
- 2026-12-20 live UI/审批包安装后，Bridge PID `53884` 仍无 TCP listener，唯一子进程为 WebView2。按兼容性请求对本机 Magpie `127.0.0.1:3425/v1/models` 做只读 HTTP 探针，返回 200 和 13 个模型 ID；未读取凭据、未切换 profile/provider、未调用 Codex Tauri live action。该结果只证明 Magpie 自身 loopback 目录可用，不等同 Tauri owner/catalog 或真实会话收发验收；当前 Windows 未发现活动 CC Switch 进程。
- Git 面板包原位替换后启动 PID `36100`，安装目录内只有 Tauri EXE、许可文件和 README，唯一子进程为系统 WebView2，自身 TCP listener 数为 `0`。通过 `CloseMainWindow` 关闭该 PID 后进程退出，再次启动得到 PID `36100`（当前保持运行供用户观察；实际重开 PID 以现场为准），确认桌面退出即整体退出且没有残留 Bridge 服务。
- 同日对授权主机 `10.17.24.100` 做只读兼容探针：`/root/.local/bin/magpie --version` 返回 `0.1.6157`，`127.0.0.1:3425/v1/models` 返回 HTTP `200` 和 `22` 个模型项；`cc-switch` 活动进程未发现，未读取配置内容、凭据或切换 profile。该结果只证明 Magpie OpenAI-compatible endpoint 可访问，不构成 Tauri Codex owner、CC Switch profile 或真实消息收发验收。
- profile 只读诊断包原位替换后启动 PID `45392`，唯一子进程为 WebView2，自身 TCP listener 为 `0`；通过 `CloseMainWindow` 关闭后进程退出，再启动 PID `14536` 留给用户观察，重开后 listener 仍为 `0`。当前安装包仍只含 EXE、许可文件、README 和 manifest，不含 Gateway/helper/resource 目录。
- 工作区文件预览包原位替换后启动 PID `16376`，唯一子进程为 WebView2，自身 TCP listener 为 `0`；通过 `CloseMainWindow` 关闭后进程退出，再启动 PID `11052` 留给用户观察，重开后 listener 仍为 `0`。当前安装包仍只含 EXE、许可文件、README 和 manifest，不含 Gateway/helper/resource 目录。
- 同一版本在 WSL Debian ext4 build copy 运行 `bash scripts/cargo-linux.sh test --locked -p bridge-cli -p bridge-desktop`：CLI 单测 `5` 项、PTY 生命周期 `4` 项、Desktop `33` 项全部通过；CLI 的 Ctrl+C、终端 hangup、第二控制台接管和 S+Y 停止语义保持不变。
- Claude 历史边界包原位替换后启动 PID `51628`，唯一子进程为 WebView2，自身 TCP listener 为 `0`；通过 `CloseMainWindow` 关闭后进程退出，再启动 PID `49912` 留给用户观察，重开后 listener 仍为 `0`。未启动 Claude CLI、未恢复历史会话、未读取真实用户归档。
- Codex Skill 选择器包原位替换后启动 PID `21496`，唯一子进程为 WebView2，自身 TCP listener 为 `0`；通过 `CloseMainWindow` 关闭后进程退出，再启动 PID `48984` 留给用户观察，重开后 listener 仍为 `0`。未连接真实 Codex owner、未读取 Skill 文件内容或发送真实消息。
- Codex stop 控件包原位替换后启动 PID `35096`，唯一子进程为 WebView2，自身 TCP listener 为 `0`；通过 `CloseMainWindow` 关闭后进程退出，再启动 PID `27352` 留给用户观察，重开后 listener 仍为 `0`。未连接真实 Codex owner、未发送真实停止请求。
- Skills 切片后 `npm run test:desktop` 运行 206 个前端测试文件，`2484` 项通过、`9` 项按既有平台条件跳过、无失败；`cargo clippy --locked --workspace --all-targets -- -D warnings -A dead_code`、`cargo fmt --all -- --check`、`node scripts/check-rust-boundaries.cjs`（12 packages）和 `npm run verify-notes`（571 篇）均通过。
- Stop 切片后 `cargo test --locked -p bridge-desktop` 的 `33` 项全部通过；`npm run test:desktop` 运行 207 个前端测试文件，`2488` 项通过、`9` 项按既有平台条件跳过、无失败。新增停止请求只在 live owner 返回活动 turn 时出现，未连接真实 Codex owner 或发送真实停止操作。
- Stop 切片后再次在 WSL Debian ext4 build copy 运行 `bash scripts/cargo-linux.sh test --locked -p bridge-cli -p bridge-desktop`：CLI 单测 `5`、PTY 生命周期 `4`、Desktop `33` 全部通过；Ctrl+C、终端 hangup、接管及 S+Y 停止回归保持通过。
- Codex 发现诊断切片后 `cargo test --locked -p bridge-desktop` 的 `34` 项全部通过；`cargo clippy --locked --workspace --all-targets -- -D warnings -A dead_code`、`cargo fmt --all -- --check`、`node scripts/check-rust-boundaries.cjs`（12 packages）和 `npm run verify-notes`（574 篇）均通过。诊断命令仅从本机 Codex 索引读取总体或指定 thread 的来源计数与 rollout 可读性，拒绝路径、未知字段、非法或空 UUID，不启动 owner、Gateway、HTTP listener、命名管道或 Unix socket。
- 诊断切片包原位替换后启动 PID `45012`，安装目录只有 Tauri EXE、许可文件和 README，唯一子进程为 WebView2，自身 TCP listener 为 `0`；通过 `CloseMainWindow` 关闭后进程退出，再启动 PID `48428` 留给用户观察，重开后 listener 仍为 `0`。安装包四个 payload 摘要与事务一致，未关闭 Codex、未启动 Gateway、未读取真实会话正文。
- 诊断 UI 与 revisions 包原位替换后启动 PID `40008`，安装目录只有 Tauri EXE、许可文件和 README，唯一子进程为 WebView2，自身 TCP listener 为 `0`；通过 `CloseMainWindow` 关闭后进程退出，再启动 PID `17284` 留给用户观察，重开后 listener 仍为 `0`。安装包四个 payload 摘要与事务一致；诊断 UI 只按用户点击读取有界状态，revisions 只读返回 database/thread 修订戳，不关闭或启动 Codex/Gateway。
- 新建会话、诊断 UI 与 revisions 完整包原位替换后，`npm run test:desktop` 为 `2499` 项通过、`9` 项按既有平台条件跳过、无失败；`cargo test --locked -p bridge-desktop` 为 `36` 项通过，边界检查为 `12` packages，Notes 为 `578` 篇。安装前停止并核对 PID `17284`，安装后 PID `46068` 通过 `CloseMainWindow` 退出，再启动 PID `36808` 留给用户观察；唯一子进程为 WebView2，自身 TCP listener 为 `0`。包仅含 Tauri EXE、许可文件、README 和 manifest，不含 Gateway/helper/resource 目录。
- 受管 SSH 主机只读入口与本地化修复后的最新事务为 `.local/windows-preview/20261220-175657-973/record.json`；ZIP SHA-256 为 `ea7a5ce04422b6759e40208f6a965d83385c6f2d8dabdcf2675526d41488d883`，安装 EXE SHA-256 为 `c4a8563ca58c29ace1ce6931ae0ee14c72d1bf9999eb76e07d23d2e70b9b721a`。安装目录为 `C:\Users\Administrator\AppData\Local\Programs\Codex Mobile Bridge`，当前观察 PID `48020`，唯一子进程为 WebView2，自身 TCP listener 为 `0`；未停止 Codex、CC Switch、Magpie、SSH/WSL 或真实会话。
- 本次修复后 `npm run test:desktop` 为 `2501` 项通过、`9` 项按既有平台条件跳过、无失败；`cargo test --locked -p bridge-desktop` 为 `38` 项通过，`cargo clippy --locked --workspace --all-targets -- -D warnings -A dead_code`、`cargo fmt --all -- --check`、`node scripts/check-rust-boundaries.cjs`（12 packages）和 `npm run verify-notes -- --quiet`（580 篇）均通过。桌面无 Bridge Gateway、HTTP listener、命名管道或 Unix socket；Linux `bridge-cli` 的文件锁、状态文件和 pidfd 服务控制保持不变。
- 上述本地化修复包已在 Windows 原位替换：事务 `.local/windows-preview/20261220-181359-660/record.json`，安装目录为 `C:\Users\Administrator\AppData\Local\Programs\Codex Mobile Bridge`。ZIP SHA-256 为 `098b184009e3764e0ca5f00f06bea6187ac974b34be536cb1397d0dcdccbd446`，安装 EXE SHA-256 为 `44962823ed9da24dd8f91f22841dd47851dd434c7fecfacdce788e1816883124`；启动后 PID `33640` 的可执行文件路径已核验，唯一子进程为 WebView2，自身 TCP listener 为 `0`，当前留给用户观察。未停止 Codex、CC Switch、Magpie、SSH/WSL 或真实会话。
- 同一源码在 Linux 文件系统副本运行 `bash scripts/cargo-linux.sh test --locked -p bridge-cli -p bridge-desktop`：CLI 单测 `5`、PTY 生命周期 `4` 和 Desktop `38` 全部通过；验证 Ctrl+C、终端 hangup、第二控制台接管以及仅 S+Y 停止服务的语义保持不变。
- 安装后再次做 Windows provider 只读兼容探针：`magpie.exe` 监听 `127.0.0.1:3425`，`GET /v1/models` 返回 HTTP `200` 和 `13` 个模型 ID；未读取凭据、未切换 profile/provider、未发送模型请求。检测到 `codex.exe` app-server 进程，但本次 Tauri 控制端点未返回可核验响应；未重启 Codex，也未发现 `cc-switch` 进程。因此该结果仅证明 Magpie OpenAI-compatible 目录可访问，不构成当前 Tauri owner/catalog 或真实会话兼容验收。
- Codex 历史活动摘要切片包已在 Windows 原位替换：事务 `.local/windows-preview/20261220-183236-411/record.json`，ZIP SHA-256 为 `3dc6929192d1ddc7686a88a376400560039173badc9fa0ef9e1886c6215a9a7a`，安装 EXE SHA-256 为 `03416453d8e9ffe4057247510d8b847c2088d5cc0fc9869fbda777cff91ab09c`。启动后 PID `36532` 的可执行文件路径已核验，唯一子进程为 WebView2，自身 TCP listener 为 `0`，当前留给用户观察；未停止 Codex、CC Switch、Magpie、SSH/WSL 或真实会话。
- 活动切片回归结果：`npm run test:desktop` 为 `2502` 项通过、`9` 项按既有平台条件跳过、无失败；`cargo test --locked -p bridge-desktop` 和 Linux 文件系统副本的 `bridge-desktop` 均为 `39` 项通过，Linux CLI 为 `5` 个单测与 `4` 个 PTY 生命周期测试。活动响应只包含已有有界摘要，不包含原始 diff、命令参数、工具参数或凭据。
- 文档同步后的最终 Windows 包事务为 `.local/windows-preview/20261220-183741-708/record.json`，ZIP SHA-256 为 `ad8d650fa19ddc7c8cdff49c603831678ee714272bada9d4e4f0a512c4c9c050`，安装 EXE SHA-256 仍为 `03416453d8e9ffe4057247510d8b847c2088d5cc0fc9869fbda777cff91ab09c`，README 摘要为 `925eeabc5658d1cc86df44c1cfa42b9ac4beae015e071e1b2dc5cd4b8c77bcfb`。当前观察 PID `48960`，唯一子进程为 WebView2，自身 TCP listener 为 `0`；替换只停止已核验 Bridge PID，未停止 Codex、CC Switch、Magpie、SSH/WSL 或真实会话。
- 显式 Codex 重命名切片包事务为 `.local/windows-preview/20261220-191054-701/record.json`，ZIP SHA-256 为 `35a586aa2ea95ead4b817b1a91d4088b4195ee91b9805816234849e4bf9cef1c`，安装 EXE SHA-256 为 `021f26c33838fc64435adf09c4b98116ad3bffa5ad48e01d4c8bf41902422e10`；四个 payload 摘要均与事务一致，安装器隔离安装/崩溃恢复/幂等/回滚测试通过。通过 `CloseMainWindow` 关闭已核验的旧 Bridge PID `18908` 后完成替换；新 PID `54068` 首次启动后又通过主窗口正常关闭，确认整个 Bridge 进程退出，再重开 PID `51020` 留给用户观察。重开后只有 WebView2 子进程，自身 TCP listener 为 `0`。EXE 未签署 Authenticode；此包没有 `resources` 目录或 Gateway/helper 文件。未停止 Codex、CC Switch、Magpie、SSH/WSL 或真实会话，也未对真实 Codex 会话执行重命名。
- 新版本回归：`cargo test --locked --workspace` 为 `376` 项通过、`2` 项忽略；`npm run test:desktop` 为 `2505` 项通过、`9` 项跳过、无失败；Rust 格式、Desktop Clippy、12-crate boundary、583 篇 Notes 均通过。`scripts/smoke-rust-web.cjs` 已移除旧 Unix 控制 socket 调用并改读 Linux CLI 私有状态文件/loopback health；Windows 本轮只运行 Node 语法和静态 boundary 检查，Linux 浏览器 smoke 未运行（它需要 Linux CLI、Playwright 与浏览器）。
- 安装后 provider 只读探针发现 Magpie 进程，`127.0.0.1:3425/v1/models` 返回 HTTP `200` 与 `13` 个模型 ID；没有发现 CC Switch 进程。探针不读取凭据或 profile、不切换配置、不发送模型请求；这仅证明本机 Magpie 目录端点可访问，不构成 Tauri Codex owner/catalog 或 CC Switch 端到端兼容验收。
- Windows 登录启动移植包事务为 `.local/windows-preview/20261220-194129-504/record.json`，ZIP SHA-256 为 `152e4df3f38c49d8f29c495f9e43b75fc5bc537888960bddd611b6fa9ed446d2`，EXE SHA-256 为 `05fc6361b112ca340810f4551d0ac3a06d2a4cb5b84f3178fc1cadecb2b7dc26`。隔离安装/崩溃恢复/幂等/回滚测试通过；安装后验明同一 EXE 加 `--login-startup` 参数保持隐藏，普通启动显示 Tauri 主窗，两个启动都无 TCP listener。测试后隐藏测试进程以已核验 PID 结束，正常桌面 PID `49352` 留给用户观察。没有设置或清理真实 HKCU Run 值，也没有验证真实 Windows 用户登录触发。

Windows 登录提示修正后的最终预览事务为 `.local/windows-preview/20261220-195202-298/record.json`，ZIP SHA-256 为 `729b499e8198661bcbed356f6ed53f96f8d5417a10e5b8e2b6ac4f2fcd83fa2f`，EXE SHA-256 为 `4cf7d2f3b5cfdd4b6078a5f1d2b47cb428e67142b0de4e6e92c8d7967bccba66`。再次通过隔离安装/恢复/回滚测试后原位安装。以进程创建时间核验父子关系，隐藏登录启动测试 PID `45208` 无 listener，随后正常可见 PID `48068` 留给用户观察且无 listener。Windows 本机 Weixin loopback listener 因 PID 复用误判排除在 Bridge 进程树外，没有停止该进程。没有写真实 HKCU Run 项，也没有验证真实 Windows 登录触发。

活动 Codex 额度只读切片的最终 Windows x64 包事务为 `.local/windows-preview/20261220-230958-883/record.json`，ZIP SHA-256 为 `b2eef9423641dbbfdbbca88c810b9ab109b79d7556dd0c27b63eb728c69d09d6`，安装 EXE SHA-256 为 `7a4cdee39b8865b8a8417ed3596efd6832a743927875a506b7f102c122d2ebc6`。替换前只关闭已核验的 Bridge PID `49132`，未停止 Codex、CC Switch、Magpie、SSH/WSL 或真实会话；安装后 PID `23684` 的唯一子进程是 WebView2，自身 TCP listener 为 `0`，安装目录仍只有 Tauri EXE、许可文件和 README。窗口保持运行供用户观察；真实 Codex owner/quota 未连接，额度合成测试与 Magpie `/v1/models` 只读探针不构成真实 Tauri provider 验收。

- 最新 Rust 全工作区回归从 Debian WSL ext4 副本运行：`cargo test --locked --workspace` 为 432 项通过、2 项忽略；`npm run test:desktop` 为 2520 项通过、9 项跳过。Claude 模型目录 let-chain 风格修正后，workspace Clippy（仅放行既有 `dead_code`）与 `cargo fmt --all -- --check` 通过；Rust boundary 检查通过 12 个包，Notes 校验通过 588 篇。
- 最新 Windows x64 包事务为 `.local/windows-preview/20261220-235703-611/record.json`；版本 `0.1.0`，ZIP SHA-256 为 `00bc52fa3e24ec2ad1382908560e82a97919ef154ebee9c2c0ab2f2dce721b7c`，安装 EXE SHA-256 为 `fea7bef4f893dcccb2afa92e3ef2e4bd357cce00098d6bf431e4f2d2c068f82a`。安装器确认事务为 `installed`，4 个 payload 摘要匹配，旧安装备份保留；预览 EXE 未签 Authenticode。
- 安装后以 Bridge 安装路径核验并只向旧 PID `23684` 的主窗口发正常关闭；进程退出后完成替换。新 PID `34588` 通过窗口关闭正常退出，再启动 PID `42428` 留给用户观察；它没有 TCP listener，唯一直接子进程是 WebView2，安装目录只含 EXE、LICENSE、NOTICE 和 README。
- 安装后 Magpie `127.0.0.1:3425/v1/models` 只读返回 HTTP `200` 与 13 项；没有发现 CC Switch 进程。此探针只证明 Magpie 自身 endpoint 可达，不证明 Tauri catalog 已接入；当前没有可核验的 Tauri Codex owner 结果，因此 CC Switch/Magpie 端到端兼容仍未验收。没有读取凭据、切换 provider/账号、启动或停止 Codex，或操作真实会话。
- Claude 模型目录 UI 切片的 Windows x64 包事务为 `.local/windows-preview/20261221-002931-239/record.json`；ZIP SHA-256 为 `188bc356518c28cede74be404914310f693365598e9766c6b10b97909cfacc8c`，安装 EXE SHA-256 为 `12970277d6f06366cb80078b113d2aaaa004700483eaf41d5e429282ab2e4b7a`。目标进程为已核验安装路径的 Bridge；安装后 PID `37604` 存活，唯一直接子进程为 WebView2，自身 TCP listener 为 `0`。定向 Claude UI 测试 21/21 通过，完整 `npm run test:desktop` 为 2525 项通过、9 项跳过、无失败；Rust boundary 检查通过 12 个包，Notes 校验 588 篇通过。该预览没有连接真实 Claude/Codex 会话，也没有访问或改写 CC Switch/Magpie 配置。
- 最新 Windows x64 Rust/Tauri 预览事务为 `.local/windows-preview/20261221-030614-389/record.json`；ZIP SHA-256 为 `7712ca00539347678fbc561bd2637b30bbec43b093bdfeb4a58e5dcf23e429e8`，安装 EXE SHA-256 为 `a6afce6b530e6b720289afe430e47067b2ef1111856ca6b7f39cdacd63a776b3`。事务状态为 `installed`，4 个新 payload 与 4 个回滚文件均由事务清单核验；安装器隔离崩溃恢复、幂等和回滚测试通过。已核验旧 Bridge PID `37604` 的安装路径与 EXE 摘要后请求正常关闭，未停止它的 Codex 子进程；随后启动安装版 PID `46788`，运行 EXE 摘要匹配事务、主窗口可见且所有者 PID 匹配、唯一直接子进程为 WebView2、TCP listener 为 `0`，当前保持运行供用户观察。安装期间未点击会话写入操作、切换账号/provider 或调用远端主机。
- 本轮 `cargo test --locked -p bridge-desktop` 48 项通过，`cargo clippy --locked -p bridge-desktop --all-targets -- -D warnings` 无问题；Windows `bridge-platform` 26 项测试和 MSVC Clippy/格式检查通过。`node --test tests/desktop.test.cjs tests/rust-account-identity-ui.test.cjs` 为 122 项通过，Rust boundary 检查通过 12 个包，`npm run verify-notes` 验证 594 篇笔记和 5 个归档封印。完整 `npm run test:desktop`、全 Workspace Rust 测试、安装后真实 Codex/CC Switch/Magpie 行为及 macOS/Linux GUI 原生验收仍未由本轮证明。
- 2026-12-21 用当前工作树在 WSL Debian ext4 重建 Linux x64 v5 `bridge-remote`，SHA-256 为 `a6d943a210aa8c050d2d7e839ced70923013bd3486efc95be3aa9336549473d4`。在授权 Xterminal 主机 `10.17.24.100` 的随机 `/tmp` 目录用临时 `HOME`（不写目标用户缓存或 receipt 状态）运行 Hello、会话 List 和一条 Magpie `ModelCatalog` typed 只读请求。Hello 报告 Linux x86_64/版本 `0.1.0`；List 返回 100 条，100 条 `model_provider=magpie`；ModelCatalog 返回 `Unavailable`，没有将 owner/socket 拒绝解释成空目录或重试。主机 `127.0.0.1:3425/v1/models` 返回 HTTP 200、22 项；远端当前没有 `cc-switch` 进程，`/root/.codex/app-server-control/app-server-control.sock` 存在，但本次结果不证明其 owner 可核验。helper、脚本、临时 `HOME` 与回执/cache 目录均在每次调用结束后移除；未停止或重启 Codex/Magpie、未读取会话正文、未发送写 RPC 或修改配置。
- 2026-12-21 Windows 本机只读探针发现 3 个 `magpie.exe` 进程，Magpie `/v1/models` 返回 HTTP 200、13 项；未发现 `cc-switch` 进程。该 endpoint 成功只证明本机 Magpie 服务可用，不证明 Tauri 已连接 Codex owner 或能读取其原生模型目录。真实 CC Switch 活动 profile 与真实 Codex owner 下的模型读取仍未验收。
- 2026-12-21 的受管 SSH helper 确认绑定与远端分页防重更新通过 Windows x64 包原位安装：ZIP SHA-256 `5f93929ed1c00df5aa8f98a4ad204001d3c5b48e38e116621c8fe47bf90ae2d3`，安装 EXE SHA-256 `bb557b99e0fda34b1cc0632ea2b402561fe0a8d7f8c7b7ef9d26a79e7cfd9e1d`，helper SHA-256 `a6d943a210aa8c050d2d7e839ced70923013bd3486efc95be3aa9336549473d4`，事务 `.local/windows-preview/20261221-054618-762/record.json`。安装前只对绝对安装路径匹配的 Bridge PID `47056` 请求退出；安装记录状态为 `installed`，6 个 payload 文件摘要全部匹配。安装后 Tauri PID `28004` 主窗口关闭后整个进程退出，再启动 PID `51804` 可见且没有 TCP listener，当前留给用户观察。WSL `cargo test` 为 Desktop 58、transport 26、CLI 5、PTY 4 项通过；`cargo fmt` 和 Desktop/transport/CLI Clippy 通过。前端完整回归 `2537` 项中 `2528` 通过、9 项按既有条件跳过；远端 HostId UI 定向测试 5/5、Windows 安装事务隔离测试、Rust boundary 12 包和 Notes 596 篇均通过。未向 `10.17.24.100` 部署 helper，也未进行真实 Codex/CC Switch/Magpie owner 下的远端测试或读取用户会话。
- 2026-12-23 更新的 Windows Rust/Tauri 2.2.3 预览事务为 `.local/windows-preview/20261223-204627-518/record.json`；完整 ZIP SHA-256 为 `48a5a83934c4fb42732d0ca75e52476124d53b9c17535fce890ac66d1cc94e67`，安装 EXE SHA-256 为 `d7ebb3f052b343be0e31ee45517fa4e21bf6f6b0e8f6a3027f291a066657c736`，Linux x64 helper SHA-256 为 `a57114455b115d979ae484625013ccc037445c769d5ec92edd27208b103bb3cb`。安装前检查了上一笔 `installed` 事务中的 6 个载荷摘要，并再次确认 PID `28492` 指向目标安装路径；正常关窗等待 20 秒后仍未退出，因此只结束该精确 PID，没有终止 Codex 进程。新事务为 `installed`，逐项复算的 6 个文件均匹配。安装后 PID `37312` 指向安装目录 EXE，主窗口句柄非零且进程响应，唯一直接子进程为 WebView2，没有 Python 子进程和 TCP listener。Computer Use 原生枚举返回 `codex app-server exited before returning response 1`，所以这次没有截图或 AX 验收。Windows 和 Linux Rust workspace 分别使用现有日志确认 658/664 项通过；完整桌面前端回归为 2,473 项通过、11 项平台限定用例跳过、无失败，`tests/accounts-ui.test.cjs` 为 84 项通过；Notes 633 篇及 5 个归档封印复核通过。当前安装视觉验收、活动 Codex owner 下的 CC Switch/Magpie 联调、10.17.24.100 对应新 helper 的部署和测试仍待完成。未发送真实会话写操作、切换 provider/账号或读取凭据。

## Alternatives considered

只构建包而不替换安装无法验证用户入口；继续运行旧预览则仍保留嵌入式 HTTP 服务。按用户已给的范围原位替换，并用事务保留回滚能力。

## Consequences

当前 Windows 安装可以直接观察无 Gateway 的 Tauri 桌面；窗口退出不会遗留 Bridge 服务，也不再占用桌面 HTTP 端口。手机、Web 工作台、配对和网络服务不属于此桌面包，只能由 Linux `bridge-cli` 服务入口提供。Python/Electron 迁移链尚未整体退役，不能据此声称所有旧入口都不再运行 Gateway。
