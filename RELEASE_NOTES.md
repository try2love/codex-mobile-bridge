## v2.2.5 · 修复会话漏消息，改善长对话、重连与文件操作
<a id="v225"></a>

**已安装 2.2.4 的用户建议直接升级到 2.2.5，无需卸载或降级。** 请先备份网关数据，更新电脑端，再覆盖安装同渠道手机 App（构建号 179）。从 2.2.3 或 2.2.4 Preview 5 也可直接升级。

### 会话与连接

- 修复 Codex 桌面端已经完成，手机端仍显示运行中、只显示部分回复或漏掉整轮消息的问题。连续提问、翻阅历史和多台设备同时查看时，网关会核对缺失的回复。[#360](https://github.com/try2love/codex-mobile-bridge/issues/360)
- 长对话优先显示最近的问答，按需补读较早的过程和图片。回到聊天时减少重复加载，审批和回答状态能更快刷新。
- 断网时可打开已保存在手机上的会话。网络恢复后重新检查可用连接。未保存到本机的附件仍需联网。
- 改善 Claude 桌面重连和模型切换失败后的恢复。发送结果未确认时不会自动重发。DeepSeek Harness 接入组件更新至 0.2.3，修复历史读取、项目定位和任务状态显示。

### 阅读与工作区

- 多张图片可连续浏览、放大和全屏查看。字号、列表密度和过程间距可分别调整。
- 在工作区搜索电脑文件，长按或右键可在同一目录重命名文件和文件夹。遇到重名或原文件已变化时会停止操作。
- 按接入方式显示可用的上下文、缓存和额度信息。优化额度恢复提醒、云账号有效期显示和输入建议设置。

局域网直连使用 HTTPS。若出现六位码，请在电脑端核对原手机。使用自建中继时，请同步更新中继以支持文件重命名与输入建议设置。iOS 和鸿蒙提供未签名包与源码，覆盖安装请沿用原签名。macOS 包未经公证，Windows 包未做证书签名。

### 感谢贡献

- [@sergiobuilds](https://github.com/sergiobuilds) 保留 Codex 会话归属检查的时间信息，完善手机更新版本校验。[PR #358](https://github.com/try2love/codex-mobile-bridge/pull/358) [PR #359](https://github.com/try2love/codex-mobile-bridge/pull/359)
- [@GoTop](https://github.com/GoTop) 改进 Claude 断线恢复和锁屏判定、iOS 信道恢复及桌面通知扫描。结合现有会话和重连机制适配。[PR #361](https://github.com/try2love/codex-mobile-bridge/pull/361) [PR #362](https://github.com/try2love/codex-mobile-bridge/pull/362) [PR #364](https://github.com/try2love/codex-mobile-bridge/pull/364) [PR #365](https://github.com/try2love/codex-mobile-bridge/pull/365)
- [@mc373906408](https://github.com/mc373906408) 改进云账号有效期刷新及连接状态显示，补充跨年测试。[PR #366](https://github.com/try2love/codex-mobile-bridge/pull/366)

### English · v2.2.5 · Missing replies, reconnection and file management

**If you installed 2.2.4, update directly to 2.2.5. No uninstall or downgrade is needed.** Back up the gateway, update the desktop app first, then install mobile build 179 over the existing app from the same channel. You can also upgrade directly from 2.2.3 or 2.2.4 Preview 5.

### Conversations and connections

- Fixed cases where Codex Desktop had finished a turn but Bridge still showed it as running, displayed only part of the answer or skipped the entire turn. The gateway checks for missing replies when turns overlap, history loads or multiple devices follow the same chat. [#360](https://github.com/try2love/codex-mobile-bridge/issues/360)
- Long chats show recent questions and answers first. Earlier steps and images load on demand. Returning to a chat requires fewer repeat reads, and decisions and answers refresh sooner.
- Open saved conversations while offline. Bridge checks available routes when connectivity returns. Attachments that have not been saved locally still need a connection.
- Improved Claude Desktop reconnection and recovery after rejected model changes. Unconfirmed sends are never retried automatically. The DeepSeek Harness 0.2.3 connector fixes history reads, project paths and task status.

### Reading and workspace

- Swipe between images, zoom in or view them full screen. Adjust font size, list density and step spacing independently.
- Search files on the host computer. Long-press or right-click a file or folder to rename it in place. Bridge stops if the name is taken or the selection has changed.
- See context, cache and quota information where supported. Quota alerts, cloud subscription status and input suggestion preferences have been updated.

LAN connections use HTTPS. If a six-digit code appears, confirm the original phone on your computer. Update self-hosted relays to support renaming and suggestion preferences. Unsigned iOS and HarmonyOS packages include separate source downloads. Keep your existing signing identity. macOS builds are not notarized. Windows builds do not carry a signing certificate.

### Contributors

- [@sergiobuilds](https://github.com/sergiobuilds) preserved Codex owner discovery timing and tightened mobile version checks. [PR #358](https://github.com/try2love/codex-mobile-bridge/pull/358) [PR #359](https://github.com/try2love/codex-mobile-bridge/pull/359)
- [@GoTop](https://github.com/GoTop) contributed Claude reconnection and lock-screen handling, iOS route recovery and batched desktop notifications. These changes were adapted to the existing session and recovery logic. [PR #361](https://github.com/try2love/codex-mobile-bridge/pull/361) [PR #362](https://github.com/try2love/codex-mobile-bridge/pull/362) [PR #364](https://github.com/try2love/codex-mobile-bridge/pull/364) [PR #365](https://github.com/try2love/codex-mobile-bridge/pull/365)
- [@mc373906408](https://github.com/mc373906408) contributed cloud subscription refresh, connection status and year-boundary tests. [PR #366](https://github.com/try2love/codex-mobile-bridge/pull/366)

---

## v2.2.4 · 多客户端协同、聊天体验与远程连接全面升级
<a id="v224"></a>

在手机上接着电脑里的对话，长回复可以边生成边读，改过的文件可以逐个查看。局域网直连升级到 HTTPS。**请先备份网关数据，更新电脑端，再覆盖安装同渠道手机 App。**

### 聊天与文件

- 长回复只同步新增部分，重新打开聊天时按需补齐正文。修复超长回复末尾显示不全、Claude 本地和 SSH 会话翻页遗漏消息的问题。可为各客户端分别保存会话来源和分组。[#336](https://github.com/try2love/codex-mobile-bridge/issues/336) [PR #349](https://github.com/try2love/codex-mobile-bridge/pull/349)
- 在 Codex、Claude、DeepSeek、ZCode 和 Antigravity 中按文件查看修改，展开可核实的上下文。修复 Codex 大型历史记录中新增或删除文件时内容截断、行数偏少的问题。手机离线也能读到已保存的片段。工具明确给出等待时间时，聊天里会显示倒计时。
- 在本机重新打开同一会话时，可继续使用当前轮次尚未采纳或忽略的建议。输入框为空时，按空格或在电脑网页上按 Tab 填入草稿，编辑后自行发送。手动生成可能消耗模型额度，恢复已有建议不会重新生成。[#93](https://github.com/try2love/codex-mobile-bridge/issues/93) [PR #352](https://github.com/try2love/codex-mobile-bridge/pull/352)
- 任务运行时，刷新已显示的执行步骤不再让前面的文字上下跳动。
- 点按朗读按钮，用手机的系统声音听模型的进度说明或最终回复，可暂停、跳转和调速。自动朗读默认关闭，开启后只读新完成的最终回复。切换聊天或退到后台会停止播放。通过「＋」或 `/skills` 选择技能。
- 在支持的本地会话中可选择电脑上的文件或文件夹。Cowork 限于已授权目录，ZCode 仅支持文件，确认后才发送文件内容。

### 客户端与连接

- 先添加账号或预览批量导入的 API 配置，等任务结束再切换。可为本机客户端单独指定程序路径，保留原账号和配置。Codex SSH 会话优先接续原运行环境。[PR #321](https://github.com/try2love/codex-mobile-bridge/pull/321)
- Antigravity 支持 `/btw` 侧聊、撤销前查看影响范围、按会话设置权限，以及查看子任务进度、两组额度和重置时间。[#325](https://github.com/try2love/codex-mobile-bridge/issues/325) [#326](https://github.com/try2love/codex-mobile-bridge/issues/326) [#327](https://github.com/try2love/codex-mobile-bridge/issues/327) [#350](https://github.com/try2love/codex-mobile-bridge/issues/350)
- 网关优先通过中继建立云连接，再尝试直连。改善 iOS 切网恢复、远程消息同步、图片和附件下载。同一手机的已验证登录会合并显示，解绑前可查看范围。[PR #322](https://github.com/try2love/codex-mobile-bridge/pull/322)
- 修复 Windows 上检查 Codex 账号后，网关启动和原生会话连接可能一直无响应的问题。[#355](https://github.com/try2love/codex-mobile-bridge/issues/355)
- 修复部分 macOS 15 设备更新后无法启动、鸿蒙未连接网关时闪退的问题。改善 Windows 跨盘联接目录下的 Claude 识别，适配新版 DeepSeek Harness 模型目录。[#320](https://github.com/try2love/codex-mobile-bridge/issues/320) [#319](https://github.com/try2love/codex-mobile-bridge/issues/319) [#354](https://github.com/try2love/codex-mobile-bridge/issues/354) [#353](https://github.com/try2love/codex-mobile-bridge/issues/353)

### 升级前请留意

- 手机构建号 **178**。Android 请覆盖安装，保留原数据。iOS 和鸿蒙提供未签名包与源码，覆盖时需沿用自己的原签名身份。
- 局域网扫码会核对电脑证书。Preview 4 和 5 已验证的手机可继续使用原绑定。更早版本若显示六位码，请在电脑的「登录与设备 → 登录设备」确认原手机。浏览器请使用受信任的 HTTPS 地址，可能需要重新登录。
- 自建反向代理请保留原始 Host、`X-CMB-Device` 和 WebSocket 子协议，在网关配置可信代理。使用输入建议请同步更新自建共享中继。源码用户请更新 `requirements-relay.txt` 中的依赖。
- Codex、使用私有管道的 ZCode 和网关管理的 DeepSeek Harness 在接入组件待更新时，默认会在连续确认空闲后重启。可在应用管理选择「改为下次启动时更新」。**强制重启可能中断任务。** 第三方 Harness 请在原档案更新 [DSH 插件 0.2.2](https://github.com/try2love/dsh-codex-mobile-bridge)，任务结束后重新加载。
- 保存会话筛选或分组后，v2.2.3 可能无法打开同一数据目录。网关会阻止不兼容的版本切换。手动降级前请保留当前资料，并使用与旧版本匹配的备份。

### 贡献者

感谢以下贡献者。我们结合各端的实际使用方式采纳和调整了这些改动。

- [@mc373906408](https://github.com/mc373906408) 贡献 SSH 接续、iOS 云连接和宿主机文件引用能力。[PR #321](https://github.com/try2love/codex-mobile-bridge/pull/321) [PR #322](https://github.com/try2love/codex-mobile-bridge/pull/322) [PR #334](https://github.com/try2love/codex-mobile-bridge/pull/334)
- [@windowmmk](https://github.com/windowmmk) 改进 Antigravity 的历史读取、进度与额度、长会话滚动及 Linux 识别。[PR #324](https://github.com/try2love/codex-mobile-bridge/pull/324) [PR #328](https://github.com/try2love/codex-mobile-bridge/pull/328) [PR #329](https://github.com/try2love/codex-mobile-bridge/pull/329) [PR #330](https://github.com/try2love/codex-mobile-bridge/pull/330) [PR #331](https://github.com/try2love/codex-mobile-bridge/pull/331) [PR #332](https://github.com/try2love/codex-mobile-bridge/pull/332) [PR #351](https://github.com/try2love/codex-mobile-bridge/pull/351)
- [@heiqiu47](https://github.com/heiqiu47) 改进网关设置与设备管理。[PR #333](https://github.com/try2love/codex-mobile-bridge/pull/333) [@dzrdzrdzr](https://github.com/dzrdzrdzr) 优化 Windows 进程查询。[PR #337](https://github.com/try2love/codex-mobile-bridge/pull/337)
- [@GoTop](https://github.com/GoTop) 改进离线上下文保存、会话列表读取及 Claude 模型识别、错误提示和翻页。[PR #340](https://github.com/try2love/codex-mobile-bridge/pull/340) [PR #345](https://github.com/try2love/codex-mobile-bridge/pull/345) [PR #346](https://github.com/try2love/codex-mobile-bridge/pull/346) [PR #347](https://github.com/try2love/codex-mobile-bridge/pull/347) [PR #349](https://github.com/try2love/codex-mobile-bridge/pull/349)
- [@pcj1997](https://github.com/pcj1997) 贡献 Codex 输入建议、空格采用、输入法保护和共享中继支持。[PR #352](https://github.com/try2love/codex-mobile-bridge/pull/352)

### English · v2.2.4 · Remote connections, chat and multi-client workflows

Pick up a desktop conversation on your phone, follow a long reply as it streams and review changes file by file. LAN connections now use HTTPS. **Back up gateway data first, update the desktop gateway, then install the mobile app over your existing copy on the same channel.**

### Chat and files

- Long replies sync incrementally and load missing text on demand. This fixes truncated replies and gaps in local and SSH Claude history. Save source filters and grouping separately for each client. [#336](https://github.com/try2love/codex-mobile-bridge/issues/336) [PR #349](https://github.com/try2love/codex-mobile-bridge/pull/349)
- Review changes by file in Codex, Claude, DeepSeek, ZCode and Antigravity. Large Codex histories now show the full patch and accurate line counts for added and deleted files. Expand verified context and read saved excerpts offline on mobile. Timed tool waits show a countdown.
- Reopen a chat on the same device to see the current turn’s suggestion unless you accepted or dismissed it. In an empty composer, press Space or, on desktop web, Tab to fill the draft. You decide when to send it. Manual generation may use model credits. Restoring a suggestion never generates another one. [#93](https://github.com/try2love/codex-mobile-bridge/issues/93) [PR #352](https://github.com/try2love/codex-mobile-bridge/pull/352)
- Fixed a jump in the text above a running task when already visible steps refreshed.
- Tap to hear progress messages or final replies in the phone’s system voice. Pause, seek or change speed. Automatic playback is off by default and reads only new final replies. Switching chats or leaving the app stops playback. Pick skills from **+** or `/skills`.
- Choose computer files and folders in supported local sessions. Cowork stays within authorized mounts. ZCode accepts files only and sends their contents after confirmation.

### Clients and connections

- Add accounts or preview API imports before switching. Choose a local application path without changing the account or profile. Codex SSH chats reconnect to the original runtime when available. [PR #321](https://github.com/try2love/codex-mobile-bridge/pull/321)
- Antigravity adds `/btw` side chats, undo previews, per-chat permissions, subtask progress, two quota pools and reset times. [#325](https://github.com/try2love/codex-mobile-bridge/issues/325) [#326](https://github.com/try2love/codex-mobile-bridge/issues/326) [#327](https://github.com/try2love/codex-mobile-bridge/issues/327) [#350](https://github.com/try2love/codex-mobile-bridge/issues/350)
- Cloud connections start through the relay before trying a direct path. This improves iOS network recovery, remote message updates and image and attachment downloads. Review all verified logins for a phone before unlinking it. [PR #322](https://github.com/try2love/codex-mobile-bridge/pull/322)
- Fixes a Windows hang that could prevent the gateway from starting or native sessions from connecting after a Codex account check. [#355](https://github.com/try2love/codex-mobile-bridge/issues/355)
- Fixes startup failures after updates on some macOS 15 systems and a HarmonyOS crash before connecting. Improves Claude detection across Windows junctions and supports the newer DeepSeek Harness model service. [#320](https://github.com/try2love/codex-mobile-bridge/issues/320) [#319](https://github.com/try2love/codex-mobile-bridge/issues/319) [#354](https://github.com/try2love/codex-mobile-bridge/issues/354) [#353](https://github.com/try2love/codex-mobile-bridge/issues/353)

### Upgrade notes

- Mobile build **178**. Install Android in place to keep data. iOS and HarmonyOS include unsigned packages and source. Use your original signing identity for in-place updates.
- LAN pairing verifies the computer certificate. Phones verified on Preview 4 or 5 keep their binding. If an older phone shows a six-digit code, confirm the original phone under the desktop gateway’s login devices. Use a trusted HTTPS address in browsers and sign in again if prompted.
- Reverse proxies must preserve the original Host, `X-CMB-Device` and WebSocket subprotocols. Configure trusted proxies on the gateway. Update self-hosted shared relays for suggestions and refresh `requirements-relay.txt` for source installs.
- When a connector update is pending, Codex, private-pipe ZCode and gateway-managed DeepSeek Harness restart by default after repeated idle checks. Choose to update on next launch in app management to defer it. **A forced restart may interrupt tasks.** For third-party Harness clients, update [DSH plugin 0.2.2](https://github.com/try2love/dsh-codex-mobile-bridge) in the existing profile and reload it after tasks finish.
- Once you save session filters or grouping, v2.2.3 may fail to open that data directory. The gateway blocks incompatible switches. Before a manual downgrade, keep a copy of current data and use a backup compatible with the older version.

### Contributors

Thanks to everyone whose work we incorporated and adapted across clients.

- [@mc373906408](https://github.com/mc373906408) contributed SSH reconnection, iOS cloud connectivity and host file references. [PR #321](https://github.com/try2love/codex-mobile-bridge/pull/321) [PR #322](https://github.com/try2love/codex-mobile-bridge/pull/322) [PR #334](https://github.com/try2love/codex-mobile-bridge/pull/334)
- [@windowmmk](https://github.com/windowmmk) improved Antigravity history, progress and quotas, long-chat scrolling and Linux detection. [PR #324](https://github.com/try2love/codex-mobile-bridge/pull/324) [PR #328](https://github.com/try2love/codex-mobile-bridge/pull/328) [PR #329](https://github.com/try2love/codex-mobile-bridge/pull/329) [PR #330](https://github.com/try2love/codex-mobile-bridge/pull/330) [PR #331](https://github.com/try2love/codex-mobile-bridge/pull/331) [PR #332](https://github.com/try2love/codex-mobile-bridge/pull/332) [PR #351](https://github.com/try2love/codex-mobile-bridge/pull/351)
- [@heiqiu47](https://github.com/heiqiu47) improved gateway settings and device management. [PR #333](https://github.com/try2love/codex-mobile-bridge/pull/333) [@dzrdzrdzr](https://github.com/dzrdzrdzr) optimized Windows process discovery. [PR #337](https://github.com/try2love/codex-mobile-bridge/pull/337)
- [@GoTop](https://github.com/GoTop) improved offline context storage, session list reads, Claude model matching, error messages and paging. [PR #340](https://github.com/try2love/codex-mobile-bridge/pull/340) [PR #345](https://github.com/try2love/codex-mobile-bridge/pull/345) [PR #346](https://github.com/try2love/codex-mobile-bridge/pull/346) [PR #347](https://github.com/try2love/codex-mobile-bridge/pull/347) [PR #349](https://github.com/try2love/codex-mobile-bridge/pull/349)
- [@pcj1997](https://github.com/pcj1997) contributed Codex suggestions, Space to accept, IME handling and shared relay support. [PR #352](https://github.com/try2love/codex-mobile-bridge/pull/352)

---

## v2.2.4-preview.5 · 输入建议、回复朗读与远程连接体验升级
<a id="v224-preview5"></a>

### 接着写，也可以听回复

- 输入框为空时，优先显示当前会话已有的输入建议。看到建议后按空格即可填入，编辑后再自行发送。输入法正在组词、已有草稿、附件、引用或技能时，建议会让开。
- 在工具面板点「生成输入建议」可按需生成一次，可能消耗模型额度。可用模型和选项因接入方式而异，提示词可按应用或账号设置。感谢 [@pcj1997](https://github.com/pcj1997) 在 [#352](https://github.com/try2love/codex-mobile-bridge/pull/352) 中贡献 Codex 消息预测、输入法处理和共享中继支持。
- 点回复旁的「朗读」，用本机系统声音听正文，支持暂停、跳转和调速。自动朗读默认关闭，开启后只读当前可见会话中新完成的回复。切换会话或退到后台就会停止。

### 电脑连接与文件

- 同一台手机经验证的登录记录会合并显示，解除绑定前可查看影响范围。手机显示实际连接的网关地址，临时隧道中断后可查看下次重试时间。
- 修复部分云连接收不到新消息、回复图片无法加载和附件下载失败的问题。更新接入组件时保留正在运行的客户端，等下次正常启动再启用新版。
- 在支持的本地 Antigravity、Claude Code 和 DeepSeek Harness 会话中，即使没有打开项目，也可选择电脑上的文件和文件夹。Cowork 限于已授权的挂载目录。ZCode 只支持文件，确认后才会发送文件内容，最多 10 个文件、合计 20 MiB。
- 发送进度直接显示在聊天中。改进任务完成状态和用时显示，减少切换聊天时重复查询额度，已启用的 Fast 模式显示在模型名前。

### 升级提示

请先备份网关数据，再更新电脑端并覆盖安装同渠道手机 App。Preview 4 已验证的手机可继续使用原绑定。从更早版本升级时，若手机显示六位码，请在电脑「登录与设备 → 登录设备」选择「确认原手机」。自建共享中继如需使用输入建议，请一并更新中继。

手机构建号 **177**，iOS 显示版本 **2.2.4**。iOS 和鸿蒙提供未签名安装包与源码，覆盖安装请沿用原签名。

**v2.2.3 仍为最新稳定版。** 预览版保存会话筛选或分组后，用 v2.2.3 打开同一数据目录可能导致网关启动失败。需要随时退回稳定版的用户，建议暂留 v2.2.3。

### English

#### Input suggestions and read-aloud

- An empty composer shows an existing suggestion from the current conversation when available. Press Space to insert it, then edit and send it yourself. Suggestions stay out of the way during IME composition or when a draft, attachment, reference or skill is present.
- Choose **Generate input suggestion** in the tools panel to request one suggestion. This may use model credits. Options vary by client, and you can customize prompts by app or account. Thanks to [@pcj1997](https://github.com/pcj1997) for Codex message prediction, IME handling and shared relay support in [#352](https://github.com/try2love/codex-mobile-bridge/pull/352).
- Use **Read aloud** beside a reply to listen with a local system voice. Pause, seek or adjust the speed. Automatic reading is off by default. When enabled, it reads only newly completed replies in the visible conversation. Switching chats or leaving the app stops playback.

#### Connections and files

- Verified sign-ins from the same phone are grouped together. Review which connections will be affected before unlinking. The phone shows the connected gateway address, and temporary tunnels show when they will retry.
- Fixed missing live updates on some cloud connections, inline images that would not load and failed attachment downloads. Connector updates take effect on the next normal launch so active clients can keep working.
- Supported local Antigravity, Claude Code and DeepSeek Harness sessions can reference files and folders on the computer without an open project. Cowork is limited to authorized mounts. ZCode accepts files only and asks for confirmation before sending their contents, up to 10 files and 20 MiB total.
- Track pending sends in the conversation. Completion status and elapsed time are more accurate, switching chats reuses recent quota readings, and the model name now shows when Fast mode is active.

#### Upgrading

Back up your gateway data, update the computer, then install the phone app over the same channel. Phones verified on Preview 4 keep their pairing. If a phone upgrading from an earlier version shows a six-digit code, confirm the original phone under signed-in devices on the computer. Update self-hosted shared relays to use input suggestions.

Mobile build **177**. iOS displays **2.2.4**. iOS and HarmonyOS packages are unsigned and include separate source archives. Use your existing signing identity for in-place upgrades.

**v2.2.3 remains the latest stable release.** After you save conversation filters or groups in Preview, opening the same data directory in v2.2.3 may prevent the gateway from starting. Stay on v2.2.3 if you need immediate rollback.

## v2.2.4-preview.4 · 长回复按需同步，局域网直连升级为 HTTPS
<a id="v224-preview4"></a>

**请同时更新电脑端和手机 App。** 先备份网关数据，更新电脑端，再覆盖安装手机 App。打开原来的电脑时，如果手机显示六位确认码，请在电脑「登录与设备 → 登录设备」选择原手机，点击「确认原手机」，输入手中这台手机显示的数字。绑定已撤销、已过期或设备密钥丢失时，请重新配对。

### 长会话阅读与离线使用

- Codex、Claude、DeepSeek、ZCode 和 Antigravity 会复用已核对的正文。长回复仍在输出时，手机可以只接收新增部分。重新打开聊天时，缺少的内容按需补读。
- 修复超长回复末尾显示不全、上翻历史遇到大记录时无法继续，以及部分 Claude 本地和 SSH 会话翻页遗漏消息的问题。
- 修复 Windows 上翻阅 Antigravity 大型会话时误报“历史读取期间发生变化”的问题。
- 修复离线上下文反复保存和 Android 离线聊天截屏全黑的问题。跳过提问时保留草稿，任务用时从原始提问开始估算。

### 连接与设备验证

- 局域网直连使用 HTTPS，手机 App 扫码时核对电脑证书。远程登录增加设备密钥验证，支持在同一台电脑的已验证入口之间切换。局域网监听异常时，网关会尝试自动恢复。
- 浏览器请使用受信任的 HTTPS 入口，原登录可能需要重新验证。自建反向代理请保留原始 Host、`X-CMB-Device` 和 WebSocket 子协议，并在网关配置可信代理。源码用户请更新 `requirements-relay.txt` 中的依赖。

### 模型与客户端

- 思考强度跟随当前账号和模型的可用选项。修复部分模型开关 Fast 时保存失败的问题。桌面设置稍后返回时，已手动修改的选项会保留。
- 改进 Claude 1M 模型识别、API 报错显示和会话列表读取。Antigravity App 的审批跟随原生会话，改进新版 Linux AppImage、Windows 免安装版和 macOS 应用链接的识别。
- 可在「外观与显示」开启 Gemini 重置动态。展开公告即可查看原帖，来源提供中文译文时可切换原文。

感谢 [@GoTop](https://github.com/GoTop) 贡献离线保存、Claude 历史、会话列表与模型相关改进（#340、#345、#346、#347、#349），感谢 [@windowmmk](https://github.com/windowmmk) 补充新版 Antigravity Linux AppImage 识别（#351）。

### 安装与回退

手机构建号 **176**，iOS 显示版本 **2.2.4**。iOS 和鸿蒙提供未签名安装包及源码，覆盖安装请沿用原签名。Android 旧测试包如未提示更新，请下载本页同渠道 APK 覆盖安装，保留应用数据。

**v2.2.3 仍为最新稳定版。** 预览版保存会话筛选或分组后，用 v2.2.3 直接打开同一数据目录可能导致网关启动失败。需要随时退回稳定版的用户，建议暂留 v2.2.3。

### English

**Update both the gateway and the mobile app.** Back up your gateway data, update the computer first, then install the mobile update in place. If your phone shows a six-digit code, select the original phone under the gateway’s signed-in devices, choose the option to confirm it and enter the code shown on your own phone. Pair again if the binding expired, was revoked or lost its device key.

#### Long conversations and offline reading

- Codex, Claude, DeepSeek, ZCode and Antigravity reuse verified text. While a long reply grows, the phone can fetch just the new text. Reopening a chat retrieves missing sections as needed.
- Fixed clipped endings, stalled history loading on large records and missing messages when paging through local or SSH Claude sessions.
- Fixed a false “history changed while reading” error when paging through large Antigravity sessions on Windows.
- Fixed repeated offline saves and black screenshots in offline Android chats. Skipping a question preserves the draft. Elapsed time is estimated from the original prompt.

#### Connections and device verification

- Direct LAN connections use HTTPS. The mobile app verifies the computer’s certificate when you scan the pairing code. Remote sign-in now verifies a device key. Switch between verified routes to the same computer. The gateway attempts to restore a stalled LAN listener automatically.
- Use a trusted HTTPS address in browsers. You may need to sign in again. Reverse proxies must forward the original Host, `X-CMB-Device` and WebSocket subprotocols. Configure trusted proxies in the gateway. For source installations, update dependencies from `requirements-relay.txt`.

#### Models and clients

- Reasoning effort follows the options available for your account and model. Fixed failures when toggling Fast on some models. Late desktop settings preserve your edits.
- Improved Claude 1M model matching, API error display and session list loading. Antigravity App approvals stay with the native session. Improved detection of renamed Linux AppImages, portable Windows installs and linked macOS apps.
- Enable Gemini reset announcements in display settings. Expand a post to visit the source or switch between the original and a Chinese translation when available.

Thanks to [@GoTop](https://github.com/GoTop) for offline saving, Claude history, session list and model improvements (#340, #345, #346, #347, #349), and [@windowmmk](https://github.com/windowmmk) for Antigravity Linux AppImage detection (#351).

#### Installation and rollback

Mobile build **176**. iOS displays **2.2.4**. iOS and HarmonyOS downloads include unsigned packages and source code. Keep your signing identity for in-place updates. If an older Android test build does not offer the update, install the matching APK from this page over your existing app.

**v2.2.3 remains the latest stable release.** After a preview saves session filters or grouping, v2.2.3 may fail to start with the same data directory. Stay on v2.2.3 if you need to switch back immediately.

## v2.2.4-preview.3 · 文件修改审阅、离线查看与工具等待倒计时
<a id="v224-preview3"></a>

在手机上点开一轮对话里改过的文件，就能对照新增和删除的内容。想知道一行代码为什么改，可以向上或向下展开当时的上下文。工具还在等待时，收起执行过程也能看到剩余时间。

### 在对话中逐个查看文件修改

- **从文件列表打开修改详情。** Codex、Claude、DeepSeek、ZCode 和 Antigravity 都支持按文件查看有记录的修改。修复长对话翻页后部分修改详情为空或显示不全的问题。
- **展开修改前后的代码。** 能确认文件当时的版本时，可以继续展开上下文，或查看当时的完整文件。历史记录只有片段时，只显示能核实的内容，避免混入后来写入的代码。
- **离线继续阅读。** 新版 Android、iOS 和鸿蒙 App 会保存在线打开过的修改片段。断网后仍可查看已保存的部分，尚未加载的内容需要联网后再打开。读完整份修改后可以复制。

### 工具等待倒计时

- 工具明确给出等待时长和开始时间时，聊天中会显示剩余时间。展开执行过程仍可查看原始命令。
- 手机短暂断网时，最近一次运行的任务会继续估算用时和剩余等待时间。回到前台时重新计算，恢复连接后同步实际进度。倒计时归零只表示预定等待时间已到，任务是否完成以工具返回的状态为准。

### 精简斜杠菜单

- 输入 `/` 时，Codex、Claude、DeepSeek、ZCode 和 Antigravity 不再逐项列出技能。点左下角的「＋」或输入 `/skills`，都能打开同一个技能选择器。Antigravity 的系统指令和工作流仍在菜单里。
- 记得技能名时，仍可直接输入支持的完整名称。如果查询期间改了草稿或切换了会话，稍后返回的结果不会覆盖新输入或触发发送。

### 桌面连接

- 修复关闭 Claude Desktop 连接时，较晚返回的消息确认可能干扰断开连接的问题。
- 修复 macOS 上解除 Codex 接管时，网关可能误报登录启动配置已更改、无法完成清理的问题。

### 升级提示

建议先更新网关，再覆盖安装手机 App。离线查看文件修改需要新版 App。如果仍显示旧页面，请选择「更多 → 刷新页面」。手机构建号 **174**，iOS 显示版本 **2.2.4**。iOS 和鸿蒙提供未签名安装包及源码，覆盖安装请沿用原签名。

如果安装了 Android Test 172（`2.2.4-preview.2026122103`），应用内检查更新不会提示本版。请下载本页的 Android APK 直接覆盖安装，无需卸载或清除数据。

**v2.2.3 仍为最新稳定版。** 试用前请备份网关数据。预览版保存会话筛选或分组后，直接用 v2.2.3 打开同一数据目录可能导致网关启动失败。需要随时退回稳定版的用户，建议暂留 v2.2.3。

### English

Tap a file in a conversation to compare additions and deletions. Expand the surrounding lines to see what the code looked like at the time. When a tool pauses, you can see how much time is left even with the steps collapsed.

#### Review changes file by file

- **Open a file from the list of changes.** Review recorded edits from Codex, Claude, DeepSeek, ZCode and Antigravity. This fixes missing or incomplete changes when loading older pages in long conversations.
- **Read the surrounding code.** When the historical version can be verified, expand the lines above and below an edit or view the entire file as it was then. If only a fragment is available, the viewer shows the verified portion and leaves out later edits.
- **Keep reading offline.** The updated Android, iOS and HarmonyOS apps save the parts of a change you open online. You can revisit those parts offline and load the rest after reconnecting. Copy the full change once it has finished loading.

#### Tool countdowns

- When a tool provides a clear wait duration and start time, the chat shows the time remaining. Expand the steps to see the original command.
- If your phone loses its connection, elapsed time and the countdown for the latest active task continue as estimates. The app recalculates them when you return and syncs progress after reconnecting. At zero, the planned wait has elapsed. The tool still reports when the task actually finishes.

#### A shorter slash menu

- Typing `/` in Codex, Claude, DeepSeek, ZCode or Antigravity no longer lists every skill. Tap **+** or type `/skills` to open the same skill picker. Antigravity system commands and workflows stay in the menu.
- You can still type a supported skill’s full name. If you edit the draft or switch conversations while the app looks it up, a late result won’t replace your text or send a message.

#### Desktop connections

- Fixed a race where a late message acknowledgement could interfere with disconnecting from Claude Desktop.
- Fixed an issue on macOS where disabling Codex integration could leave its login item in place because the gateway mistook a read for a configuration change.

#### Upgrading

Update the gateway first, then install the mobile update in place. Offline file review requires the updated app. If you still see the old interface, choose More → Reload page. Mobile build **174**. iOS displays **2.2.4**. The iOS and HarmonyOS downloads include unsigned packages and source code. Keep your existing signing identity.

If you installed Android Test 172 (`2.2.4-preview.2026122103`), the in-app updater will not offer this release. Download the Android APK from this page and install it over the existing app. Keep your app data in place.

**v2.2.3 remains the latest stable release.** Back up your gateway data before trying this preview. After the preview saves session filters or grouping, v2.2.3 may fail to start with the same data directory. Stay on v2.2.3 if you need an immediate return to stable.

## v2.2.4-preview.2 · Antigravity 原生交互增强、Codex 连接恢复与聊天体验优化
<a id="v224-preview2"></a>

在手机上用 Antigravity 时，可以先开侧聊追问，也可以在撤销前看清哪些文件会受影响。切回正在生成的对话时，网关会补读最新内容，长回复也能保持在刚才读到的位置。

### Antigravity

- **在主对话旁追问。** 用 `/btw` 发起侧聊，之后还能回来继续提问。主对话里的草稿会保留，也可以从已有对话创建分支。
- **撤销前先看范围。** 查看受影响的消息和文件，选择只撤销对话，或同时回退文件。范围不完整时，页面会提示你到原客户端核实。
- **查看计划和回复详情。** 打开实施计划、任务清单和完成说明，把反馈加入草稿。每条回复按原生记录显示模型和思考强度。
- **单独设置当前会话的权限。** 主会话可切换本地权限或恢复继承，与网关审批分开显示。侧聊中的权限仅供查看。

### Codex 接入与快捷指令

- Codex 在外部重启后，网关会重新核对连接。若本次启动未加载接入组件，页面会提示你检查桌面任务后再初始化。桌面端可以分开保存官方登录和 API 接入，保存官方登录时保留正在使用的 API。
- 快捷指令新增中文说明，按当前会话列出可用指令与技能。Claude 支持每条消息调用一个原生技能。

### 聊天加载与阅读

- **回到聊天后继续接收回复。** 修复切换网络或从后台返回时，会话列表正常更新、正文却留在旧内容或空白页的问题。读取超时后可以点「重试」，草稿会保留，已发送的消息不会因此重发。
- **长回复保持阅读位置。** 在底部阅读时继续跟随输出。上翻后再从列表返回，或加载更早的执行步骤时，尽量保持在你正在读的段落。
- **新增「设置 → 会话读取诊断」。** 如果正文再次卡住，请先保留当前页面，重试一次后复制摘要。最近 64 条状态和计时仅保存在当前页面内存中，不含聊天原文、地址、账号或会话标识，不会自动上传。刷新页面会清空记录。

### Windows 与 WSL

- **改善 Codex 原生接入。** 修复 Microsoft Store 更新后，多个启动入口指向同一程序时网关可能无法重新连接的问题。改进运行时识别和退出确认，避免重复发出结果未明的退出请求。
- **减少后台 PowerShell 启动。** 网关查找桌面客户端和 Antigravity 时，仅需进程路径的查询优先使用 Windows 原生接口。感谢 [@dzrdzrdzr](https://github.com/dzrdzrdzr) 的 [PR #337](https://github.com/try2love/codex-mobile-bridge/pull/337)。
- **按需启动 WSL。** 已停止的发行版也会出现在列表中。设置网关密码后，可在电脑端「客户端与接入」或手机端「应用管理」选择发行版，点击「启动并扫描」查找 Codex 和 Claude Code。普通刷新不会启动发行版。

### 升级提示

建议先更新网关，再覆盖安装手机 App。如果仍显示旧页面，请在手机上选择「更多 → 刷新页面」。iOS 和鸿蒙提供未签名安装包及源码，覆盖安装请沿用原签名。手机构建号 **173**，iOS 显示版本 **2.2.4**。

如果安装了 Android Test 172（`2.2.4-preview.2026122103`），应用内检查更新不会提示本版。请下载本页的 Android APK 直接覆盖安装，无需卸载或清除数据。

**v2.2.3 仍为最新稳定版。** 试用前请备份网关数据。预览版保存会话筛选或分组后，直接用 v2.2.3 打开同一数据目录可能导致网关启动失败。需要随时退回稳定版的用户，建议暂留 v2.2.3。

### English

Ask a follow-up in an Antigravity side chat or review the files an undo would affect, right from your phone. When you return to an active conversation, the gateway catches up on new content and keeps your place in long replies.

#### Antigravity

- **Ask a side question.** Start a side chat with `/btw` and return to it later without losing your main draft. You can also branch from an existing conversation.
- **Preview an undo.** Review affected messages and files, then undo the conversation alone or include file changes. If the preview is incomplete, the app prompts you to check the original client.
- **Review plans and replies.** Open implementation plans, task lists and completion summaries. Add feedback to your draft and see the model and reasoning effort recorded for each reply.
- **Set permissions per conversation.** Change local permissions on the main chat or restore inherited settings. Gateway approvals appear separately. Side chat permissions are read-only.

#### Codex connections and commands

- The gateway rechecks its connection when Codex restarts externally. If the app started without the integration, you can review desktop tasks before initializing it. The desktop panel lets you save an official sign-in separately while keeping the active API connection.
- Slash commands now have Chinese descriptions. The menu shows commands and skills available in the current session. Claude supports one native skill per message.

#### Chat loading and reading

- **Catch up when you return.** Fixed cases where the conversation list refreshed but the chat stayed blank or out of date after a network change or a switch back to the app. Retry a stalled read without losing your draft or resending a message.
- **Keep your place in long replies.** Text already on screen stays visible as new chunks arrive. The view follows the latest output at the bottom and preserves your reading position when you scroll up, reopen a chat or load earlier steps.
- **Diagnose a stalled chat.** Before reloading the page, retry once and copy the summary from Settings → Chat loading diagnostics. The page keeps the latest 64 status and timing events in memory. The summary excludes chat text, addresses, accounts and session IDs. Nothing is uploaded automatically. Reloading clears the report.

#### Windows and WSL

- **Reconnect to Codex after Microsoft Store updates.** The gateway identifies the default app when several launch entries share one executable. It also checks the active runtime and avoids repeating a quit request while its outcome is unknown.
- **Fewer background PowerShell launches.** Desktop client and Antigravity scans use native Windows APIs when only process paths are needed. Thanks to [@dzrdzrdzr](https://github.com/dzrdzrdzr) for [PR #337](https://github.com/try2love/codex-mobile-bridge/pull/337).
- **Start WSL on demand.** Stopped distributions appear in the list. With password protection enabled, select a distribution and choose Start and scan to find Codex and Claude Code. Refreshing the list leaves stopped distributions alone.

#### Upgrade notes

Update the gateway first, then install the mobile update in place. If you still see the old interface, choose More → Reload page. The iOS and HarmonyOS downloads include unsigned packages and source code. Keep your existing signing identity. Mobile build **173**. iOS displays **2.2.4**.

If you installed Android Test 172 (`2.2.4-preview.2026122103`), the in-app updater will not offer this release. Download the Android APK from this page and install it over the existing app. Keep your app data in place.

**v2.2.3 remains the latest stable release.** Back up your gateway data before trying this preview. After the preview saves session filters or grouping, v2.2.3 may fail to start with the same data directory. Stay on v2.2.3 if you need an immediate return to stable.

## v2.2.4-preview.1 · 多账号接入、远程会话与网关体验升级
<a id="v224-preview1"></a>

现在可以先在网关里添加账号，等手头的任务结束后再切换。用手机接续电脑上的 Codex SSH 聊天、查看 Antigravity 任务和翻阅长对话也更方便了。**建议网关与手机 App 配套更新。**

### 客户端与账号

- **添加账号时保留当前接入**。Codex 支持浏览器登录、设备码登录和导入已有登录文件。Claude Code 支持订阅账号、企业 SSO 和 Console 登录。完善 Claude Desktop、DeepSeek、ZCode 和 Antigravity 的官方账号添加流程。
- **批量导入 API 配置**。先在本机预览服务地址、认证方式和模型，再勾选要保存的账号。ZCode 的桌面账号与官方远控账号可以分别选择。
- **更容易找到常用设置**。客户端列表直接显示可用接入方式。登录与设备、消息通知、应用与维护页面支持分项设置，设备列表可查看手机型号、系统和 App 版本。[PR #333](https://github.com/try2love/codex-mobile-bridge/pull/333)
- **分别设置登录有效期**。普通网页登录、记住登录和手机 App 可使用不同的有效期。扫码时可查看手机登录时长，网关重启后新设置对新登录和新绑定生效。

### SSH 与云连接

- **接续原来的 Codex SSH 聊天**。重新打开会话时，优先连接原运行环境中仍已加载的会话。可按主机关闭网关的 SSH 探测和重试，保留 Codex 原有的主机配置。[PR #321](https://github.com/try2love/codex-mobile-bridge/pull/321)
- **减少云连接首次进入时的等待**。先通过中继完成工作台认证，再尝试 P2P 直连。改善 iOS 网络变化后的连接恢复，支持为云设备设置本地别名。[PR #322](https://github.com/try2love/codex-mobile-bridge/pull/322)

### Antigravity

- **查看两组额度和重置时间**。账号面板分别显示 Gemini 和 Claude/GPT 的额度，可开启低额度与恢复提醒。[#327](https://github.com/try2love/codex-mobile-bridge/issues/327) · [PR #330](https://github.com/try2love/codex-mobile-bridge/pull/330)
- **在手机上跟进电脑端任务**。查看桌面会话的模型、计划模式、子任务和实时进度。工具卡片更易读，本轮文件变更集中展示。[#325](https://github.com/try2love/codex-mobile-bridge/issues/325) · [PR #328](https://github.com/try2love/codex-mobile-bridge/pull/328) · [#326](https://github.com/try2love/codex-mobile-bridge/issues/326) · [PR #329](https://github.com/try2love/codex-mobile-bridge/pull/329)
- **加快旧会话和长对话的读取**。减少对缺失记录的反复请求，复用已读取的历史内容。[#323](https://github.com/try2love/codex-mobile-bridge/issues/323) · [PR #324](https://github.com/try2love/codex-mobile-bridge/pull/324) · [PR #332](https://github.com/try2love/codex-mobile-bridge/pull/332)

### 聊天与移动端

- **记住常用筛选和分组**。各客户端分别保存会话来源和列表显示方式，同一网关的不同入口可同步使用。还可以调整项目顺序，或将当前客户端的会话标为全部已读。[#336](https://github.com/try2love/codex-mobile-bridge/issues/336)
- **按任务状态展开过程**。运行中可只展开正在执行的步骤，完成后自动收起。翻阅历史、展开工具输出和补全长回答时，减少卡顿与阅读位置跳动。[PR #331](https://github.com/try2love/codex-mobile-bridge/pull/331)
- **按电脑管理离线记录**。Android、iOS 和鸿蒙可查看本地消息与附件的存储占用。改善离线阅读、后台通知恢复和小屏更新弹窗，完善 iOS 实时活动的计时与状态显示。
- **修复启动问题**。调整 macOS 辅助程序的系统兼容性，解决部分 macOS 15 设备更新后启动失败的问题。修复鸿蒙在尚未连接网关时可能出现的闪退。[#320](https://github.com/try2love/codex-mobile-bridge/issues/320) · [#319](https://github.com/try2love/codex-mobile-bridge/issues/319)

### 升级提示

**v2.2.3 仍为最新稳定版。** 试用前请备份网关数据。新版保存会话筛选或分组后，直接用 v2.2.3 打开同一数据目录可能导致网关启动失败。需要随时退回稳定版的用户，建议暂留 v2.2.3。

稳定版用户可在「应用与维护 → 应用更新」选择预览版渠道。请覆盖安装，保留原有数据。iOS 和鸿蒙提供未签名安装包与源码，覆盖安装请沿用原签名身份。桌面、Android 和鸿蒙版本为 **2.2.4-preview.1**，iOS 显示版本为 **2.2.4**，手机构建号为 **170**。

感谢 [@mc373906408](https://github.com/mc373906408) 对 SSH 接续、云连接和[宿主机文件引用](https://github.com/try2love/codex-mobile-bridge/pull/334)的贡献，[@windowmmk](https://github.com/windowmmk) 对 Antigravity 和长会话阅读的改进，以及 [@heiqiu47](https://github.com/heiqiu47) 对网关设置与设备管理的改进。

### English

Add accounts to the gateway now and switch when your current task is finished. This preview also makes it easier to resume Codex SSH chats, follow Antigravity tasks and read long conversations on your phone. **Update the gateway and mobile app together.**

#### Clients and accounts

- **Add accounts without switching.** Sign in to Codex in a browser, with a device code or by importing an existing sign-in file. Claude Code supports subscriptions, enterprise SSO and Console accounts. Official sign-in flows are also improved for Claude Desktop, DeepSeek, ZCode and Antigravity.
- **Import multiple API configurations.** Preview endpoints, authentication methods and models locally, then select the accounts to save. ZCode lets you choose separate accounts for desktop and official remote access.
- **Find settings faster.** See available connection methods in the client list. Manage devices, notifications and maintenance by section, and check phone models, operating systems and app versions. [PR #333](https://github.com/try2love/codex-mobile-bridge/pull/333)
- **Set separate session lifetimes** for regular browser sessions, remembered sign-ins and mobile apps. Check the mobile session duration when pairing. New settings apply to new sign-ins and pairings after the gateway restarts.

#### SSH and cloud connections

- **Resume Codex SSH chats** in their original environment when the session is still loaded. Disable discovery and retries per SSH host without changing the host settings in Codex. [PR #321](https://github.com/try2love/codex-mobile-bridge/pull/321)
- **Open the cloud workspace sooner.** Authentication runs over the relay before a direct P2P connection is attempted. This preview also improves iOS connection recovery after network changes and adds local aliases for cloud devices. [PR #322](https://github.com/try2love/codex-mobile-bridge/pull/322)

#### Antigravity

- **Track both quota pools.** Check Gemini and Claude/GPT balances and reset times, with optional low-quota and recovery alerts. [#327](https://github.com/try2love/codex-mobile-bridge/issues/327) · [PR #330](https://github.com/try2love/codex-mobile-bridge/pull/330)
- **Follow desktop tasks on your phone.** See the model, plan mode, subtasks and live progress, with clearer tool cards and a summary of file changes for each turn. [#325](https://github.com/try2love/codex-mobile-bridge/issues/325) · [PR #328](https://github.com/try2love/codex-mobile-bridge/pull/328) · [#326](https://github.com/try2love/codex-mobile-bridge/issues/326) · [PR #329](https://github.com/try2love/codex-mobile-bridge/pull/329)
- **Load older and longer chats faster** by reusing previously read history and reducing repeated requests for missing records. [#323](https://github.com/try2love/codex-mobile-bridge/issues/323) · [PR #324](https://github.com/try2love/codex-mobile-bridge/pull/324) · [PR #332](https://github.com/try2love/codex-mobile-bridge/pull/332)

#### Chats and mobile apps

- **Keep your filters and grouping** for each client across different connections to the same gateway. Reorder projects or mark all chats in the selected client as read. [#336](https://github.com/try2love/codex-mobile-bridge/issues/336)
- **Choose which steps to expand** while a task runs and which to collapse when it finishes. Reading stays smoother when loading earlier messages, expanding tool output or completing long replies. [PR #331](https://github.com/try2love/codex-mobile-bridge/pull/331)
- **Check offline storage by computer** on Android, iOS and HarmonyOS. Improvements cover offline reading, background notifications, update dialogs on small screens and task timing in iOS Live Activities.
- **Startup fixes** address update failures on some macOS 15 systems and a HarmonyOS crash before connecting to a gateway. [#320](https://github.com/try2love/codex-mobile-bridge/issues/320) · [#319](https://github.com/try2love/codex-mobile-bridge/issues/319)

#### Upgrade notes

**v2.2.3 remains the latest stable release.** Back up your gateway data before trying this preview. After the preview saves session filters or grouping, v2.2.3 may fail to start with the same data directory. Stay on v2.2.3 if you need an immediate return to stable.

Select the Preview channel in the gateway update settings. Install in place without clearing your data. iOS and HarmonyOS include unsigned packages and source code. Use your existing signing identity for upgrades. Desktop, Android and HarmonyOS use **2.2.4-preview.1**. iOS displays **2.2.4**. All mobile builds are **170**.

Thanks to [@mc373906408](https://github.com/mc373906408) for SSH reconnection, cloud connectivity and [host file references](https://github.com/try2love/codex-mobile-bridge/pull/334), [@windowmmk](https://github.com/windowmmk) for Antigravity and long conversations, and [@heiqiu47](https://github.com/heiqiu47) for gateway settings and device management.

## v2.2.3 · 云接入、聊天阅读与跨平台体验升级
<a id="v223"></a>

相较 v2.2.2，本次新增云接入与鸿蒙安装包，重新整理网关界面和聊天布局，完善完整回答阅读、实时同步及原生客户端适配。**建议网关与手机 App 配套更新，以适配新版 Codex App 原生连接。**

- **新增云账号与多电脑接入**：支持官方或自部署云服务，独立管理多个账号、电脑和设备授权。手机提供加密云连接与可选 P2P，浏览器可通过独立授权访问工作台，并支持扫码配对、云电脑管理和文件下载。 [PR #132](https://github.com/try2love/codex-mobile-bridge/pull/132)
- **全新网关概览**：集中查看客户端、账号额度、设备和最近活动，各主要页面共用网关状态条；连接地址支持复制、打开和扫码，常用操作更集中。 [#268](https://github.com/try2love/codex-mobile-bridge/issues/268)、[PR #301](https://github.com/try2love/codex-mobile-bridge/pull/301)
- **更清晰的网络设置**：按使用场景组织连接方式，支持独立保存和连接引导；同端口入口调整无需重启整个网关。完善网络自动恢复，修复 Mac Tailscale 状态检测，并新增文件访问授权引导。 [#45](https://github.com/try2love/codex-mobile-bridge/issues/45)、[#279](https://github.com/try2love/codex-mobile-bridge/issues/279)、[#291](https://github.com/try2love/codex-mobile-bridge/issues/291)、[PR #285](https://github.com/try2love/codex-mobile-bridge/pull/285)
- **优化聊天缓存与完整回答阅读**：改善最近内容预取和缓存复用，进入会话优先展示已有内容，后台补充最新消息。普通模型回答自动读取完整正文，复用已保存的全文，并保留阅读位置和展开状态。
- **统一过程展示与自定义布局**：改善 Codex、Claude、DeepSeek、ZCode 和 Antigravity 的回答、工具和过程卡片，支持整轮及内层过程折叠。分别调整宽窄屏字号、间距、消息操作按钮和工作区标签，提供交互预览、拖动调整及恢复默认设置。同一网关的不同连接入口共享显示偏好。 [#143](https://github.com/try2love/codex-mobile-bridge/issues/143)、[#144](https://github.com/try2love/codex-mobile-bridge/issues/144)、[#253](https://github.com/try2love/codex-mobile-bridge/issues/253)、[#269](https://github.com/try2love/codex-mobile-bridge/issues/269)
- **完善文件变更阅读与宿主机引用**：在聊天中按文件查看增删行数、原生补丁和语法高亮，支持折叠、换行及按需读取。可直接选择宿主机上的文件或文件夹添加引用；原项目目录失效时，可选择在同一电脑的用户目录打开终端。
- **完善 Codex 原生连接**：适配新版 Codex 的启动调用和运行时选择，改善普通启动后的接入恢复。修复 Mac 原生工具启动链的签名兼容问题及 Windows 辅助 CLI 调用失败，并提供明确的“解除桌面 App 接管”操作。 [#280](https://github.com/try2love/codex-mobile-bridge/issues/280)、[#284](https://github.com/try2love/codex-mobile-bridge/issues/284)、[PR #289](https://github.com/try2love/codex-mobile-bridge/pull/289)
- **补齐 Codex 原生交互**：显示 Codex 原生生成图片，完善过程图片的按需读取与显示设置；支持通过原生“继续”恢复中断任务，完善权限切换和状态读取。释放单条 CLI 聊天时只处理所选连接，保留其他会话，并明确显示原生连接仍待释放的状态。 [#281](https://github.com/try2love/codex-mobile-bridge/issues/281)、[#282](https://github.com/try2love/codex-mobile-bridge/issues/282)、[#286](https://github.com/try2love/codex-mobile-bridge/issues/286)、[PR #283](https://github.com/try2love/codex-mobile-bridge/pull/283)
- **适配 Antigravity 2.38 模型与工具**：支持 Orchestrator 分组、规划与执行模型配置及思考强度，后台刷新模型目录并保留正在编辑的选择。完善批量文件编辑、计划、Swarm 概览和子代理日志。 [#308](https://github.com/try2love/codex-mobile-bridge/issues/308)、[#303](https://github.com/try2love/codex-mobile-bridge/issues/303)、[PR #310](https://github.com/try2love/codex-mobile-bridge/pull/310)、[PR #311](https://github.com/try2love/codex-mobile-bridge/pull/311)、[PR #305](https://github.com/try2love/codex-mobile-bridge/pull/305)、[PR #306](https://github.com/try2love/codex-mobile-bridge/pull/306)
- **降低读取开销，完善跨平台操作**：减少重复进程扫描、目录读取和后台详查，改善聊天、模型列表及任务面板响应。完善 Windows / Linux Antigravity 发现、账号切换和生命周期处理，改善分支设置继承，以及数据库短暂不可读后的操作恢复。 [#302](https://github.com/try2love/codex-mobile-bridge/issues/302)、[#307](https://github.com/try2love/codex-mobile-bridge/issues/307)、[#295](https://github.com/try2love/codex-mobile-bridge/issues/295)、[PR #304](https://github.com/try2love/codex-mobile-bridge/pull/304)、[PR #309](https://github.com/try2love/codex-mobile-bridge/pull/309)、[PR #296](https://github.com/try2love/codex-mobile-bridge/pull/296)、[PR #297](https://github.com/try2love/codex-mobile-bridge/pull/297)、[PR #278](https://github.com/try2love/codex-mobile-bridge/pull/278)、[PR #290](https://github.com/try2love/codex-mobile-bridge/pull/290)
- **订阅式实时同步与手机连接恢复**：聊天列表、客户端状态、消息增量、终端和通知共用更新订阅，减少空闲时的重复查询。改善网络切换、返回前台及通知直达聊天后的恢复，保留当前页面、草稿和阅读位置；取消离开页面后可继续同步。 [PR #287](https://github.com/try2love/codex-mobile-bridge/pull/287)
- **更可靠的任务通知与客户端更新提醒**：完善长会话、任务异常和恢复后的完成通知，优化活跃聊天的通知读取。Android、iOS 和鸿蒙新增客户端版本提醒，支持独立开关和跳过指定版本。 [#312](https://github.com/try2love/codex-mobile-bridge/issues/312)、[PR #313](https://github.com/try2love/codex-mobile-bridge/pull/313)、[PR #276](https://github.com/try2love/codex-mobile-bridge/pull/276)
- **新增鸿蒙安装包交付**：提供未签名 HAP、客户端源码和签名安装说明，支持多电脑连接、云接入、原生复制、文件上传下载、离线历史及更新检查，完善文件选择、网页下载和原生弹窗处理。 [PR #248](https://github.com/try2love/codex-mobile-bridge/pull/248)、[PR #273](https://github.com/try2love/codex-mobile-bridge/pull/273)、[PR #274](https://github.com/try2love/codex-mobile-bridge/pull/274)、[PR #294](https://github.com/try2love/codex-mobile-bridge/pull/294)

请直接覆盖安装，不要先卸载或清除数据，以保留账号、配置、手机绑定和草稿。云接入需使用兼容的配套服务；鸿蒙安装需自行签名，iOS 覆盖安装请沿用原签名身份。桌面与手机版本 **2.2.3**，手机构建号 **144**。

感谢 [@mc373906408](https://github.com/mc373906408)、[@heiqiu47](https://github.com/heiqiu47)、[@windowmmk](https://github.com/windowmmk)、[@ufomaker](https://github.com/ufomaker)、[@TheRealKamisama](https://github.com/TheRealKamisama) 的贡献，以及参与测试与反馈的用户。原作者贡献与后续整合修订分别保留。

### English

Compared with v2.2.2, this release adds cloud access and HarmonyOS packages, refreshes the gateway and chat layouts, and improves full-answer reading, live synchronization and native-client compatibility. **Update the gateway and mobile app together for compatibility with the latest native Codex App connection.**

- **Cloud accounts and multiple computers:** Use the official or a self-hosted service with independent accounts, computers and device authorization. Mobile connections support encryption and optional P2P; browsers use separate authorization. Includes QR pairing, cloud computer management and file downloads. [PR #132](https://github.com/try2love/codex-mobile-bridge/pull/132)
- **New gateway overview:** View clients, account quotas, devices and recent activity together. Major pages share a gateway status bar, with copy, open and QR actions for connection addresses. [#268](https://github.com/try2love/codex-mobile-bridge/issues/268), [PR #301](https://github.com/try2love/codex-mobile-bridge/pull/301)
- **Clearer network settings:** Organize connections by use case with independent saving and setup guidance. Change entries on the same port without restarting the entire gateway. Improve automatic recovery and Mac Tailscale detection, and add file-access authorization guidance. [#45](https://github.com/try2love/codex-mobile-bridge/issues/45), [#279](https://github.com/try2love/codex-mobile-bridge/issues/279), [#291](https://github.com/try2love/codex-mobile-bridge/issues/291), [PR #285](https://github.com/try2love/codex-mobile-bridge/pull/285)
- **Chat caching and complete answers:** Improve recent-content prefetch and cache reuse, showing saved content first while synchronizing in the background. Automatically load complete model answers and reuse saved full text while preserving reading position and expansion state.
- **Consistent activity and custom layouts:** Improve answers, tools and activity cards across Codex, Claude, DeepSeek, ZCode and Antigravity, with turn and nested-group folding. Configure wide and narrow layouts independently, including text size, spacing, message actions and workspace tabs. Preview changes, drag to resize and restore defaults. Connection entries for the same gateway share display preferences. [#143](https://github.com/try2love/codex-mobile-bridge/issues/143), [#144](https://github.com/try2love/codex-mobile-bridge/issues/144), [#253](https://github.com/try2love/codex-mobile-bridge/issues/253), [#269](https://github.com/try2love/codex-mobile-bridge/issues/269)
- **File changes and host references:** Read added/deleted line counts, native patches and syntax highlighting per file, with folding, wrapping and on-demand loading. Reference host files and folders directly. If a project directory is unavailable, choose to open a terminal in the user directory on the same computer.
- **Native Codex connections:** Adapt to newer startup actions and runtime selection, and improve recovery after normal launches. Fix Mac native-tool signing compatibility and Windows auxiliary CLI invocation, with an explicit action to release desktop App integration. [#280](https://github.com/try2love/codex-mobile-bridge/issues/280), [#284](https://github.com/try2love/codex-mobile-bridge/issues/284), [PR #289](https://github.com/try2love/codex-mobile-bridge/pull/289)
- **Native Codex interactions:** Display natively generated images with improved lazy loading and display settings. Resume interrupted tasks through the native Continue action and improve permission controls and state reads. Releasing a CLI chat affects only the selected connection and clearly reports native connections still awaiting release. [#281](https://github.com/try2love/codex-mobile-bridge/issues/281), [#282](https://github.com/try2love/codex-mobile-bridge/issues/282), [#286](https://github.com/try2love/codex-mobile-bridge/issues/286), [PR #283](https://github.com/try2love/codex-mobile-bridge/pull/283)
- **Antigravity 2.38 models and tools:** Support Orchestrator groups, planning/execution models and thinking levels. Refresh model catalogues without replacing selections being edited. Improve batch file edits, plans, Swarm overviews and sub-agent logs. [#308](https://github.com/try2love/codex-mobile-bridge/issues/308), [#303](https://github.com/try2love/codex-mobile-bridge/issues/303), [PR #310](https://github.com/try2love/codex-mobile-bridge/pull/310), [PR #311](https://github.com/try2love/codex-mobile-bridge/pull/311), [PR #305](https://github.com/try2love/codex-mobile-bridge/pull/305), [PR #306](https://github.com/try2love/codex-mobile-bridge/pull/306)
- **Lower reading overhead and better cross-platform operation:** Reduce repeated process scans, directory reads and background detail queries. Improve Antigravity discovery, account switching and lifecycle handling on Windows/Linux, branch-setting inheritance and recovery from temporary database read failures. [#302](https://github.com/try2love/codex-mobile-bridge/issues/302), [#307](https://github.com/try2love/codex-mobile-bridge/issues/307), [#295](https://github.com/try2love/codex-mobile-bridge/issues/295), [PR #304](https://github.com/try2love/codex-mobile-bridge/pull/304), [PR #309](https://github.com/try2love/codex-mobile-bridge/pull/309), [PR #296](https://github.com/try2love/codex-mobile-bridge/pull/296), [PR #297](https://github.com/try2love/codex-mobile-bridge/pull/297), [PR #278](https://github.com/try2love/codex-mobile-bridge/pull/278), [PR #290](https://github.com/try2love/codex-mobile-bridge/pull/290)
- **Subscription-based updates and mobile recovery:** Share update subscriptions across chat lists, client state, message changes, terminals and notifications, reducing idle queries. Improve network switching, foreground recovery and notification navigation while preserving the current page, drafts and reading position. Resume synchronization after cancelled navigation. [PR #287](https://github.com/try2love/codex-mobile-bridge/pull/287)
- **Task notifications and mobile update reminders:** Improve completion and error alerts for long chats and recovered tasks, with lighter reads for active chats. Android, iOS and HarmonyOS offer version reminders with independent controls and per-version skipping. [#312](https://github.com/try2love/codex-mobile-bridge/issues/312), [PR #313](https://github.com/try2love/codex-mobile-bridge/pull/313), [PR #276](https://github.com/try2love/codex-mobile-bridge/pull/276)
- **HarmonyOS packages:** Includes an unsigned HAP, client source and signing/install instructions. Supports multiple computers, cloud connections, native copying, uploads/downloads, offline history and update checks, with improved file selection, Web downloads and native dialogs. [PR #248](https://github.com/try2love/codex-mobile-bridge/pull/248), [PR #273](https://github.com/try2love/codex-mobile-bridge/pull/273), [PR #274](https://github.com/try2love/codex-mobile-bridge/pull/274), [PR #294](https://github.com/try2love/codex-mobile-bridge/pull/294)

Install in place without uninstalling or clearing data to retain accounts, settings, phone bindings and drafts. Cloud access requires a compatible service. Sign HarmonyOS packages before installation and retain the existing signing identity for iOS upgrades. Desktop and mobile version: **2.2.3**; mobile build: **144**.

Thanks to [@mc373906408](https://github.com/mc373906408), [@heiqiu47](https://github.com/heiqiu47), [@windowmmk](https://github.com/windowmmk), [@ufomaker](https://github.com/ufomaker), [@TheRealKamisama](https://github.com/TheRealKamisama), and everyone who tested and reported feedback. Original contributions and subsequent integration changes are retained separately.

<a id="v223-preview4"></a>
## v2.2.3-preview.4 · 聊天阅读升级、布局自定义与连接恢复优化

**2026-12-10 同版本补丁**：改善缓存首屏、完整回答自动补全与重试，减少重复读取，保留运行计时和阅读状态；修复返回前台后的预览刷新。新增内层过程组展开设置，支持拖动调整聊天布局设置中的预览与控制区大小。手机构建号更新为 **141**。

已安装 Preview 4 的用户，请在网关的“应用与维护 → 应用更新 → 历史版本与安装包”中刷新列表，重新选择 **2.2.3-preview.4**，点击“切换版本并重启”；Linux 按提示打开安装包覆盖安装。手机 App 请重新下载并覆盖安装。普通“检查更新”不会将同版本补丁显示为更高版本。[本次补丁源码](https://github.com/try2love/codex-mobile-bridge/tree/a34bb2419023950e095b40c0c672f4e6e06a7ecd)，版本标签保持不变。

本次预览版重点改善手机和 Web 的聊天阅读与操作体验，统一多 Agent 的过程呈现，并完善云连接、Codex 原生接入与客户端更新提醒。建议网关与手机 App 配套更新。

- **统一聊天过程展示**：改善 Codex、Claude、DeepSeek、ZCode 和 Antigravity 的过程卡片、工具输出及回答排版。窄屏优先展示回答，宽屏方便查看执行过程；更新内容和切换窗口宽度时保留阅读位置与展开状态。文件、终端、搜索、浏览器等操作采用统一图标。
- **新增聊天布局自定义**：分别设置宽屏与窄屏的字号、间距、消息操作按钮、过程折叠和工作区标签。支持调整按钮顺序与显示方式，并提供交互预览、取消修改及恢复默认设置。
- **改善文件变更阅读**：按文件查看原生补丁、增删行数和语法高亮，按需加载详细内容；可折叠文件与变更片段，并选择换行或横向滚动。
- **同一网关共享显示偏好**：主题、字体及聊天布局可在同一网关的局域网、公网和云服务入口之间保持一致，手机与 Web 共同使用；不同网关的设置独立保存。
- **修复 Windows Codex 初始化连接失败**：修复独立运行时与网关安装位置不同导致连接被拒绝的问题，优先选择匹配当前 App 的 CLI，并完善新版 Codex 的一次性启动调用。 [#317](https://github.com/try2love/codex-mobile-bridge/issues/317)
- **改善云连接与 Codex 原生接入**：云服务处理较慢的准备操作时仍可及时响应心跳；完善 macOS Codex 普通启动时的接入注册、状态识别及管道退出处理。 [PR #132](https://github.com/try2love/codex-mobile-bridge/pull/132)、[PR #289](https://github.com/try2love/codex-mobile-bridge/pull/289)
- **改善手机连接恢复与电脑管理**：优化切换信道和返回前台后的会话恢复，保留当前聊天与阅读状态。Android、iOS 支持移除本机保存的云电脑连接，保留已有缓存和草稿。
- **新增客户端版本提醒**：Android、iOS 和鸿蒙客户端可接收版本更新提醒，支持独立开关及跳过指定版本；改善长会话翻页后对新任务异常的提醒。
- **完善终端目录失效处理**：原项目目录不存在时，可选择在同一台电脑的用户目录打开普通终端，保留原聊天的项目目录设置。

请直接覆盖安装，不要先卸载或清除数据，以保留账号、配置、手机绑定和草稿。Windows 从 Preview 3 升级后，请在任务结束后重新初始化一次 Codex 原生连接；若提示无法核验任务，请确认电脑端没有任务或审批，再按提示继续。

桌面、Android 与鸿蒙版本 **2.2.3-preview.4**；iOS 显示版本 **2.2.3**；手机构建号 **141**。Android 沿用原签名；iOS 覆盖安装需使用原签名身份。鸿蒙提供未签名 HAP、源码和签名安装说明。**v2.2.2 仍为最新稳定版。**

感谢 [@mc373906408](https://github.com/mc373906408) 的云连接和 Codex 原生接入贡献，保留原作者提交。

### English

**Same-version patch, December 10, 2026:** Improve cached first screens, automatic completion of reply bodies and retries; reduce duplicate reads while preserving running timers and reading state. Restore preview refresh after returning to the foreground. Add configurable expansion of nested activity groups and a draggable divider between the chat-layout preview and settings. Mobile build is now **141**.

If Preview 4 is already installed, refresh **History versions and packages** under the gateway's update settings, select **2.2.3-preview.4** again, then choose **Switch version and restart**. On Linux, open the package when prompted and install it in place. Download and install the mobile app again without uninstalling it. The ordinary update check does not identify a same-version patch as a newer version. [Source for these patched packages](https://github.com/try2love/codex-mobile-bridge/tree/a34bb2419023950e095b40c0c672f4e6e06a7ecd); the version tag is unchanged.

This preview improves chat reading and controls on phones and the Web, unifies agent activity presentation, and refines cloud connections, native Codex access and mobile update notifications. Update the gateway and mobile app together.

- **Consistent agent activity:** Improve activity cards, tool output and answer layout across Codex, Claude, DeepSeek, ZCode and Antigravity. Narrow layouts prioritize answers; wide layouts keep activity easy to inspect. Preserve reading position and expansion state across updates and width changes, with consistent file, terminal, search and browser icons.
- **Custom chat layouts:** Configure text size, spacing, message actions, activity folding and workspace tabs independently for wide and narrow layouts. Reorder or hide actions, preview changes, cancel edits or restore defaults.
- **Better file-change reading:** View native patches, added/deleted line counts and syntax highlighting per file. Load details on demand, fold files or hunks, and choose wrapping or horizontal scrolling.
- **Shared display preferences within a gateway:** Keep themes, fonts and chat layouts consistent across the same gateway's LAN, public and cloud entries on mobile and Web. Different gateways retain independent preferences.
- **Windows Codex initialization fix:** Fix native connections being rejected when the retained runtime and gateway are installed at different paths. Prefer the CLI matching the current App and correctly pass through one-shot startup actions in newer Codex versions. [#317](https://github.com/try2love/codex-mobile-bridge/issues/317)
- **Cloud and native connection reliability:** Keep cloud heartbeats responsive during slow preparation operations. Improve macOS Codex launch registration, connection-state detection and stdio shutdown. [PR #132](https://github.com/try2love/codex-mobile-bridge/pull/132), [PR #289](https://github.com/try2love/codex-mobile-bridge/pull/289)
- **Mobile recovery and computer management:** Improve channel switching and foreground recovery while retaining the current chat and reading position. Android and iOS can remove a locally saved cloud computer connection while keeping caches and drafts.
- **Mobile version reminders:** Add Android, iOS and HarmonyOS update notifications with an independent toggle and per-version skip. Improve alerts for new task errors after paging through long chats.
- **Missing terminal directories:** When a project directory no longer exists, explicitly choose to open a normal terminal in the user directory on the same computer, preserving the chat's original project setting.

Install in place without uninstalling or clearing data to retain accounts, settings, phone bindings and drafts. After upgrading Windows from Preview 3, reinitialize the Codex native connection once tasks have finished. If task state cannot be verified, check the desktop for tasks or approvals before confirming the recovery prompt.

Desktop, Android and HarmonyOS: **2.2.3-preview.4**. iOS display version: **2.2.3**. Mobile build: **141**. Android retains the existing signing identity; iOS upgrades require the same signing identity. HarmonyOS includes an unsigned HAP, source and signing instructions. **v2.2.2 remains the latest stable release.**

Thanks to [@mc373906408](https://github.com/mc373906408) for cloud and native Codex contributions. Original author commits are retained.

<a id="v223-preview3"></a>
## v2.2.3-preview.3 · 网关新概览、Antigravity 适配与连接体验优化

本次预览版更新桌面网关界面，完善 Antigravity 2.38 适配，并改善云连接、后台通知和聊天加载体验。建议网关与手机 App 配套更新。

- **全新网关概览**：集中查看客户端、账号额度、设备和最近活动；各主要页面共用网关状态条，连接地址支持复制、打开和扫码。 [PR #301](https://github.com/try2love/codex-mobile-bridge/pull/301)
- **网络设置更方便**：支持在不重启整个网关的情况下调整同端口连接入口，减少对其他连接的影响；改善临时 HTTPS 恢复策略。网络自动恢复默认开启，已明确关闭的设置继续保留。
- **Antigravity 模型选择更完善**：适配原生 Orchestrator 分组、模型名称和思考强度；模型目录可在后台刷新，保留正在编辑的选择，兼容旧版原生模型。 [#308](https://github.com/try2love/codex-mobile-bridge/issues/308)、[PR #310](https://github.com/try2love/codex-mobile-bridge/pull/310)、[PR #311](https://github.com/try2love/codex-mobile-bridge/pull/311)
- **工具与多代理信息更清晰**：完善文件编辑、计划和工具执行记录，修复 Swarm 概览缺失、子代理日志不完整及任务状态残留。 [#303](https://github.com/try2love/codex-mobile-bridge/issues/303)、[PR #305](https://github.com/try2love/codex-mobile-bridge/pull/305)、[PR #306](https://github.com/try2love/codex-mobile-bridge/pull/306)
- **降低读取与后台扫描开销**：减少重复进程探测和目录读取，改善聊天、模型列表及任务面板响应；后台通知使用轻量读取，保留账号隔离和操作前校验。 [PR #304](https://github.com/try2love/codex-mobile-bridge/pull/304)、[PR #309](https://github.com/try2love/codex-mobile-bridge/pull/309)
- **改善异常与完成通知**：修复长会话中部分异常漏提醒、恢复后完成通知漏发，以及历史翻页导致的通知状态异常。 [#312](https://github.com/try2love/codex-mobile-bridge/issues/312)、[PR #313](https://github.com/try2love/codex-mobile-bridge/pull/313)
- **云连接与离线恢复更顺畅**：优先展示缓存，改善通知直达聊天、网络切换、连接复用和重复探测；修复恢复在线后附件入口仍被锁定的问题。 [PR #132](https://github.com/try2love/codex-mobile-bridge/pull/132)
- **新增宿主机文件引用**：可在聊天中明确选择宿主机上的文件或文件夹，包括项目外路径；直接添加引用，减少下载后重新上传的操作。
- **完善跨平台原生连接**：改善 Windows、Linux 的 Antigravity 发现和账号切换；Mac、Windows、Linux 保留独立版本的 Codex 原生连接运行时，减少网关更新时的安装目录占用冲突。 [PR #296](https://github.com/try2love/codex-mobile-bridge/pull/296)、[PR #297](https://github.com/try2love/codex-mobile-bridge/pull/297)
- **移动端与聊天体验更新**：继续完善消息队列、终端及离线使用；更新 Android、iOS 和鸿蒙的云接入、下载与缓存体验。鸿蒙提供未签名 HAP、源码和签名安装说明。 [PR #294](https://github.com/try2love/codex-mobile-bridge/pull/294)、[PR #298](https://github.com/try2love/codex-mobile-bridge/pull/298)、[PR #299](https://github.com/try2love/codex-mobile-bridge/pull/299)

请直接覆盖安装，不要先卸载或清除数据，以保留账号、配置、手机绑定和草稿。本次为预览版，不替换最新稳定版。

感谢 [@heiqiu47](https://github.com/heiqiu47), [@windowmmk](https://github.com/windowmmk), [@mc373906408](https://github.com/mc373906408), [@ufomaker](https://github.com/ufomaker) 的贡献，保留原作者提交。

### English

This preview introduces a new desktop gateway overview, improves Antigravity 2.38 compatibility, and refines cloud connections, background notifications and chat loading. Update the gateway and mobile app together.

- **New gateway overview:** View clients, account quotas, devices and recent activity in one place. Major pages share a gateway status bar, with copy, open and QR-code actions for connection addresses. [PR #301](https://github.com/try2love/codex-mobile-bridge/pull/301)
- **Easier network settings:** Change connection entries on the same port without restarting the entire gateway, reducing disruption to other connections. Improve temporary HTTPS recovery. Automatic network recovery is enabled by default; explicitly disabled settings remain disabled.
- **Improved Antigravity model selection:** Support native Orchestrator grouping, model names and thinking levels. Refresh the model catalogue in the background while preserving selections being edited and compatibility with older native models. [#308](https://github.com/try2love/codex-mobile-bridge/issues/308), [PR #310](https://github.com/try2love/codex-mobile-bridge/pull/310), [PR #311](https://github.com/try2love/codex-mobile-bridge/pull/311)
- **Clearer tools and multi-agent activity:** Improve file-edit, plan and tool-execution records; fix missing Swarm overviews, incomplete sub-agent logs and stale task states. [#303](https://github.com/try2love/codex-mobile-bridge/issues/303), [PR #305](https://github.com/try2love/codex-mobile-bridge/pull/305), [PR #306](https://github.com/try2love/codex-mobile-bridge/pull/306)
- **Less repeated reading and background scanning:** Reduce repeated process discovery and directory reads, improving chat, model-list and task-panel responsiveness. Use lightweight reads for background notifications while retaining account isolation and fresh checks before operations. [PR #304](https://github.com/try2love/codex-mobile-bridge/pull/304), [PR #309](https://github.com/try2love/codex-mobile-bridge/pull/309)
- **More reliable error and completion notifications:** Fix missing alerts for some errors in long chats, completion notifications after recovery, and notification-state errors caused by history pagination. [#312](https://github.com/try2love/codex-mobile-bridge/issues/312), [PR #313](https://github.com/try2love/codex-mobile-bridge/pull/313)
- **Smoother cloud and offline recovery:** Show cached content first and improve notification-to-chat navigation, network switching, connection reuse and repeated probes. Restore attachment controls when connectivity returns. [PR #132](https://github.com/try2love/codex-mobile-bridge/pull/132)
- **Host file references:** Explicitly select files or folders on the host, including paths outside the project, and add references directly without downloading and uploading them again.
- **Native connections across platforms:** Improve Antigravity discovery and account switching on Windows and Linux. Retain versioned Codex native-connection runtimes on Mac, Windows and Linux to reduce installation-directory conflicts during gateway updates. [PR #296](https://github.com/try2love/codex-mobile-bridge/pull/296), [PR #297](https://github.com/try2love/codex-mobile-bridge/pull/297)
- **Mobile and chat updates:** Improve message queues, terminals and offline use, with cloud, download and cache updates for Android, iOS and HarmonyOS. HarmonyOS includes an unsigned HAP, source and signing instructions. [PR #294](https://github.com/try2love/codex-mobile-bridge/pull/294), [PR #298](https://github.com/try2love/codex-mobile-bridge/pull/298), [PR #299](https://github.com/try2love/codex-mobile-bridge/pull/299)

Install in place without uninstalling or clearing data to retain accounts, configuration, phone bindings and drafts. This is a preview and does not replace the latest stable release.

Thanks to [@heiqiu47](https://github.com/heiqiu47), [@windowmmk](https://github.com/windowmmk), [@mc373906408](https://github.com/mc373906408), [@ufomaker](https://github.com/ufomaker). Original contributor commits are preserved.

<a id="v223-preview2"></a>
## v2.2.3-preview.2 · 云连接协议修复

修复云服务升级协议后，Preview 1 网关与手机 App 无法建立云连接的问题。请同时更新网关和 Android／iOS App。关联 [PR #132](https://github.com/try2love/codex-mobile-bridge/pull/132)。

- **云连接恢复**：网关、原生手机与账号网页统一适配 VNT 传输，保留手机加密校验、独立设备授权和网页访问控制。
- **连接与通知稳定性**：修复 Python 3.9／3.10 的后台等待超时及初始化兼容问题，持续检查连接授权、清理过期网页连接并处理通知变化；缓解云网页快速打开管理面板时的临时容量限制。
- **资源与终端更新**：同步共享图标资源，完善终端输出变化的订阅唤醒。

可从 Preview 1 检查更新并覆盖安装。请勿先卸载或清除数据，以保留账号、配置、电脑绑定和草稿。自部署云服务需使用支持 `vnt-v1` 的配套版本；局域网和原有直连入口继续可用。**v2.2.2 仍为最新稳定版。**

桌面、Android 与鸿蒙版本 **2.2.3-preview.2**；iOS 显示版本 **2.2.3**；手机构建号 **112**。鸿蒙继续提供未签名 HAP、源码和签名安装说明。

感谢 [@mc373906408](https://github.com/mc373906408) 提供云协议与配套客户端改动。

### English

Fix cloud connections failing in Preview 1 after the cloud service protocol upgrade. Update both the gateway and the Android/iOS app. [PR #132](https://github.com/try2love/codex-mobile-bridge/pull/132)

- **Cloud connectivity:** Align the gateway, native mobile clients and account web access with VNT transport, preserving mobile encryption, device authorization and web access controls.
- **Connection and notification stability:** Fix background-worker idle timeouts and initialization compatibility on Python 3.9/3.10, keeping authority checks, expired web-session cleanup and notification checks running; recover read requests rejected by temporary cloud-web capacity limits.
- **Shared assets and terminal updates:** Synchronize shared icons and improve terminal-output subscription wakeups.

Check for updates from Preview 1 and install in place. Do not uninstall or clear data, so accounts, settings, computer bindings and drafts are retained. Self-hosted cloud services need a matching `vnt-v1` server; LAN and existing direct connections remain available. **v2.2.2 remains the latest stable release.**

Desktop, Android and HarmonyOS: **2.2.3-preview.2**. iOS display version: **2.2.3**. Mobile build: **112**. HarmonyOS continues to include an unsigned HAP, source and signing instructions.

Thanks to [@mc373906408](https://github.com/mc373906408) for the cloud protocol and companion-client changes.

<a id="v223-preview1"></a>
## v2.2.3-preview.1 · 云接入、实时更新与鸿蒙客户端

本次预览版在 v2.2.2 基础上加入可选云接入，改进网络设置、状态同步和原生客户端连接，并首次提供鸿蒙 HAP 下载。建议同时更新网关和手机 App。

- **云账号与多电脑接入**：可连接官方或自部署云服务，分别管理多个账号、电脑及设备授权。手机支持加密云通道与可选 P2P；账号网页提供独立授权的浏览器访问入口。关联 [PR #132](https://github.com/try2love/codex-mobile-bridge/pull/132)。
- **云电脑与文件下载**：手机按云服务组织电脑卡片，保留最近成功连接；完善扫码配对、设备移除和网页访问设置。修复 Android/iOS 经云网页下载文件的问题，并补齐配对云通道的分块完整性校验与中文文件名传递。关联 [PR #132](https://github.com/try2love/codex-mobile-bridge/pull/132)。
- **更清晰的网络设置**：本机、局域网和远程连接分别展示，支持复制地址、扫码配对和按连接保存；新增连接时说明适用场景，改进 Tailscale 配置与授权提示。需要重启时先确认，启动失败可恢复原配置。关联 [PR #285](https://github.com/try2love/codex-mobile-bridge/pull/285)、[#45](https://github.com/try2love/codex-mobile-bridge/issues/45)、[#268](https://github.com/try2love/codex-mobile-bridge/issues/268)。
- **订阅式状态同步**：聊天列表、客户端状态、聊天增量、终端和通知共用更新订阅，减少空闲时的重复查询；桌面窗口与托盘共享状态。后台返回后恢复同步，兼容旧网关，并修复同时打开较多终端或页面时停止自动更新的问题。关联 [PR #287](https://github.com/try2love/codex-mobile-bridge/pull/287)。
- **Codex 原生连接与聊天**：适配新版原生运行时，修复普通启动登记丢失后反复要求初始化的问题；完善连接状态展示、权限读取与中断任务继续。恢复原生生成图片及按需过程图片，保留已回答问题和原生完成时间。普通启动恢复关联 [PR #289](https://github.com/try2love/codex-mobile-bridge/pull/289)。
- **Antigravity 操作恢复**：数据库短暂不可读时显示可恢复的阻塞提示；明确未发送的操作解除旧请求占用，保留正文和附件，便于重新提交。改进分支会话设置继承、原生服务发现与上下文读取，发送结果未知时继续核对，避免重复发送。恢复修复关联 [PR #290](https://github.com/try2love/codex-mobile-bridge/pull/290)。
- **聊天与文件体验**：聊天列表密度可独立调整，优化项目导航；目录上传沿用文件传输限额，改进通知读取调度和跨页缓存复用。
- **鸿蒙客户端交付**：提供未签名 HAP、完整客户端源码与签名安装说明，包含多电脑连接、共享聊天工作台、原生复制、文件上传下载和离线历史。真机安装需要使用自己的开发者签名。关联 [PR #248](https://github.com/try2love/codex-mobile-bridge/pull/248)。

桌面、Android 与鸿蒙版本为 **2.2.3-preview.1**；iOS 显示版本 **2.2.3**，手机构建号 **111**。Android 沿用 v2.2.1/v2.2.2 的应用标识和签名；iOS 覆盖安装需使用原签名身份。请勿先卸载或清除数据，以保留账号、配置、电脑绑定和草稿。云功能需要配套云服务；局域网及原有连接方式继续可用。**v2.2.2 仍为最新稳定版。**

感谢 [@mc373906408](https://github.com/mc373906408)、[@heiqiu47](https://github.com/heiqiu47)、[@ufomaker](https://github.com/ufomaker)，以及参与测试和反馈的用户。

### English

This preview adds optional cloud access on top of v2.2.2, improves network settings, state synchronization and native client connections, and introduces a downloadable HarmonyOS HAP. Update the gateway and mobile app together.

- **Cloud accounts and computers:** Connect to official or self-hosted cloud services and manage multiple accounts, computers and device grants independently. Mobile clients support encrypted cloud transport and optional P2P; account web access uses a separate browser authorization path. [PR #132](https://github.com/try2love/codex-mobile-bridge/pull/132)
- **Cloud computers and downloads:** Group computers by cloud service, retain successful connections and improve QR pairing, device removal and web-access controls. Fix Android/iOS downloads from cloud web sessions and preserve chunk checksums and international filenames through paired cloud connections. [PR #132](https://github.com/try2love/codex-mobile-bridge/pull/132)
- **Clearer network settings:** Separate local, LAN and remote connections, with address copying, pairing codes and independent saves. Explain connection choices, improve Tailscale setup, confirm required restarts and restore the previous configuration when startup fails. [PR #285](https://github.com/try2love/codex-mobile-bridge/pull/285), [#45](https://github.com/try2love/codex-mobile-bridge/issues/45), [#268](https://github.com/try2love/codex-mobile-bridge/issues/268)
- **Subscription-based updates:** Share updates across chat lists, client status, chat changes, terminals and notifications, reducing repeated idle queries. Desktop windows and the tray share state. Resume synchronization after returning from the background, retain older-gateway compatibility and fix updates stopping with many active subscriptions. [PR #287](https://github.com/try2love/codex-mobile-bridge/pull/287)
- **Codex native connections and chats:** Support newer native runtimes and recover missing ordinary-launch registration without repeatedly requiring initialization. Improve status displays, permission readback and interrupted-task continuation. Restore generated and on-demand process images, retaining answered questions and native completion times. Ordinary-launch recovery: [PR #289](https://github.com/try2love/codex-mobile-bridge/pull/289)
- **Antigravity recovery:** Handle temporarily unreadable databases as recoverable blocked operations. Release confirmed-unsent request records while preserving text and attachments for retry. Improve fork-setting inheritance, native service discovery and context reads; continue checking uncertain sends without replaying them. [PR #290](https://github.com/try2love/codex-mobile-bridge/pull/290)
- **Chat and file usability:** Adjust chat-list density independently, refine project navigation, apply file-transfer limits to directory uploads, and improve notification scheduling and cache reuse across navigation.
- **HarmonyOS delivery:** Download an unsigned HAP, complete client source and signing/install instructions for multi-computer access, the shared workbench, native copy, file transfers and offline history. Physical-device installation requires your own developer signature. [PR #248](https://github.com/try2love/codex-mobile-bridge/pull/248)

Desktop, Android and HarmonyOS version: **2.2.3-preview.1**. iOS marketing version: **2.2.3**. Mobile build: **111**. Android retains the application and signing identities from v2.2.1/v2.2.2; use your existing signing identity for iOS upgrades. Install in place without clearing data to retain accounts, settings, bindings and drafts. Cloud features require a compatible cloud service; LAN and existing connection methods remain available. **v2.2.2 remains the latest stable release.**

Thanks to [@mc373906408](https://github.com/mc373906408), [@heiqiu47](https://github.com/heiqiu47), [@ufomaker](https://github.com/ufomaker), and everyone who tested and shared feedback.

## v2.2.2 · 原生连接、离线使用与网关体验升级

**建议更新网关和手机 App，以适配最新版 Codex App 原生连接，并获得完整的历史下载、离线阅读和交互改进。**

本次正式版汇总 v2.2.1 以来各轮预览版的更新，重点完善 Codex 原生连接、长会话与离线使用、Antigravity 操作、网关版本管理及跨平台稳定性。

- **新版 Codex 原生连接。** 适配新版 Codex App 的原生连接方式，兼容旧版接入；改善正常启动、客户端更新及重开后的连接恢复，继续使用原会话、账号和执行环境。修复第三方 API 执行报错后聊天错误退为只读的问题。[#252](https://github.com/try2love/codex-mobile-bridge/issues/252)、[#254](https://github.com/try2love/codex-mobile-bridge/issues/254)、[#205](https://github.com/try2love/codex-mobile-bridge/issues/205)
- **长会话加载与过程阅读。** 优先展示缓存和最近内容，正文与执行过程分别按需加载；改善中间输出、过程展开、运行耗时及历史图片展示，保留上翻阅读位置。修复新一轮输入后旧内容消失、空快照覆盖流式正文等问题。[#212](https://github.com/try2love/codex-mobile-bridge/issues/212)、[#258](https://github.com/try2love/codex-mobile-bridge/issues/258)
- **完整历史下载与离线阅读。** 支持下载会话正文、执行过程和附件，复用已有内容、断点续传并恢复未完成的下载；离线记录可按日期清理，回收存储空间。
- **离线草稿与待发消息。** 断网后继续输入、保存待发消息，并保留下一条草稿；重连后核对原网关、账号和会话，再按顺序发送。明确未发送的失败项可原位编辑或移除；发送结果未确认时提供消息管理入口，避免重复发送。[PR #247](https://github.com/try2love/codex-mobile-bridge/pull/247)
- **可定制聊天输入区。** 支持单栏、双栏布局，工具拖动排序、面板收纳及图标／文字显示；统一发送与停止控件，切换布局保留草稿，并改善窄屏、触控与输入焦点体验。[#175](https://github.com/try2love/codex-mobile-bridge/issues/175)、[PR #201](https://github.com/try2love/codex-mobile-bridge/pull/201)
- **分屏与原生待发消息。** 宽屏聊天可直接打开右侧文件或工具分屏，改善图片缩略图刷新；消息管理可查看 Codex App 中“完成后发送”的原生队列，并与网关队列区分。[PR #178](https://github.com/try2love/codex-mobile-bridge/pull/178)
- **额度展示与可选自动继续。** 新增可调整位置的“剩余额度”工具，统一额度圆环、时间窗口及可展开额度池。提供默认关闭的额度恢复后自动继续功能，支持默认配置下本机 Codex Desktop 官方账号的额度中断任务。[#255](https://github.com/try2love/codex-mobile-bridge/issues/255)、[PR #256](https://github.com/try2love/codex-mobile-bridge/pull/256)、[PR #257](https://github.com/try2love/codex-mobile-bridge/pull/257)
- **网关版本自由选择与下载缓存。** 在 App 内浏览正式版和预览版，下载适合本机系统与架构的历史安装包；通过兼容性检查后，可升级、降级或重新安装当前版本。安装包保留为下载缓存，标注版本、格式和大小，支持复用与勾选清理。
- **升级恢复与一键迁移凭据。** 改善 Mac 更新后启动超时回滚、Windows 安装目录占用检查及配置备份。Mac 仅在存在待迁移旧凭据时显示“一键迁移凭据”，成功后自动隐藏；迁移保留旧凭据，失败项可重试，无需重新配对。[#268](https://github.com/try2love/codex-mobile-bridge/issues/268)
- **Windows Codex 初始化与退出。** 改善原生菜单按需展开时的正常退出兼容性，完善初始化中的退出、配置、重启及连接核验流程，保留任务和审批检查。[#206](https://github.com/try2love/codex-mobile-bridge/issues/206)
- **Antigravity 指令、模式与模型选择。** 支持原生斜杠指令、Skill 多选、上下文压缩及原生支持的计划／目标模式；模型与思考强度分开选择，指令和模型目录随当前账号、模型刷新。[PR #173](https://github.com/try2love/codex-mobile-bridge/pull/173)、[PR #180](https://github.com/try2love/codex-mobile-bridge/pull/180)
- **Antigravity 会话管理与分支。** 支持改名、归档与恢复、新建聊天自定义标题，以及从已完成回复创建原生分支；支持撤回到指定原生步骤，是否同时回退文件由用户选择。[#231](https://github.com/try2love/codex-mobile-bridge/issues/231)、[PR #232](https://github.com/try2love/codex-mobile-bridge/pull/232)、[#233](https://github.com/try2love/codex-mobile-bridge/issues/233)、[PR #234](https://github.com/try2love/codex-mobile-bridge/pull/234)、[PR #246](https://github.com/try2love/codex-mobile-bridge/pull/246)
- **Antigravity 后台任务与停止。** 查看后台任务和子代理，单独停止对应任务；发送尚未返回时仍可停止当前聊天。修复停止后状态缓存残留及桌面新一轮任务无法恢复的问题。[PR #179](https://github.com/try2love/codex-mobile-bridge/pull/179)、[#235](https://github.com/try2love/codex-mobile-bridge/issues/235)、[PR #236](https://github.com/try2love/codex-mobile-bridge/pull/236)、[#223](https://github.com/try2love/codex-mobile-bridge/issues/223)、[PR #224](https://github.com/try2love/codex-mobile-bridge/pull/224)、[#241](https://github.com/try2love/codex-mobile-bridge/issues/241)、[PR #242](https://github.com/try2love/codex-mobile-bridge/pull/242)
- **Antigravity 图片、引用与上下文。** 图片附件通过原生接口发送，工作区文件引用保留原生语义；补充上下文容量、系统消息和有可靠原生时间依据的回合耗时展示。[#237](https://github.com/try2love/codex-mobile-bridge/issues/237)、[PR #238](https://github.com/try2love/codex-mobile-bridge/pull/238)、[#239](https://github.com/try2love/codex-mobile-bridge/issues/239)、[PR #240](https://github.com/try2love/codex-mobile-bridge/pull/240)
- **Antigravity 版本与平台兼容。** 改善 Linux AppImage、解压版和自动发现；修复新建聊天项目绑定、模型目录缓存滞后及旧版思考强度识别。补充 macOS/Linux 新版原生服务的环境令牌发现。[#210](https://github.com/try2love/codex-mobile-bridge/issues/210)、[PR #209](https://github.com/try2love/codex-mobile-bridge/pull/209)、[#213](https://github.com/try2love/codex-mobile-bridge/issues/213)、[PR #215](https://github.com/try2love/codex-mobile-bridge/pull/215)、[#214](https://github.com/try2love/codex-mobile-bridge/issues/214)、[PR #216](https://github.com/try2love/codex-mobile-bridge/pull/216)、[#249](https://github.com/try2love/codex-mobile-bridge/issues/249)、[PR #250](https://github.com/try2love/codex-mobile-bridge/pull/250)
- **Antigravity 历史与异常恢复。** 改善较早会话读取、历史缓存刷新和数据库暂时不可读时的处理；修复账号索引缺字段或格式异常导致的错误。[PR #245](https://github.com/try2love/codex-mobile-bridge/pull/245)、[PR #196](https://github.com/try2love/codex-mobile-bridge/pull/196)、[#225](https://github.com/try2love/codex-mobile-bridge/issues/225)、[PR #226](https://github.com/try2love/codex-mobile-bridge/pull/226)
- **文件与 Git 管理。** 文件目录支持按名称、修改时间和大小排序，上传目标跟随当前浏览目录。Git 页面优先展示最近提交，大型仓库变更列表完整分页，并共享差异阅读的字号与换行设置。[#262](https://github.com/try2love/codex-mobile-bridge/issues/262)、[#263](https://github.com/try2love/codex-mobile-bridge/issues/263)、[#264](https://github.com/try2love/codex-mobile-bridge/issues/264)
- **聊天列表与设备管理。** 列表显示最后一次用户输入时间，改进项目分组及不同系统的路径识别；已连接设备显示更易读的浏览器、机型和 App 版本信息，并支持重命名。[#265](https://github.com/try2love/codex-mobile-bridge/issues/265)
- **任务完成通知。** 可选择在通知中附带最终回答摘要，默认关闭；修复 Android 深色模式下通知面板的外观不一致。[#163](https://github.com/try2love/codex-mobile-bridge/issues/163)、[#176](https://github.com/try2love/codex-mobile-bridge/issues/176)
- **手机连接与刷新。** 改善蜂窝网络、Tailscale 等慢响应场景的可达性判断，减少过早显示离线；修复 iOS“刷新页面”未实际重新加载，并复用同一电脑连接的外观与工具栏设置。[#218](https://github.com/try2love/codex-mobile-bridge/issues/218)
- **ZCode 登录与本地连接。** 修复官方远控浏览器授权衔接，改善工作目录被删除和新聊天的连接处理；获取上游模型后可一次添加全部模型，并完善未知任务状态及原生问答校验。[#174](https://github.com/try2love/codex-mobile-bridge/issues/174)、[#204](https://github.com/try2love/codex-mobile-bridge/issues/204)、[#203](https://github.com/try2love/codex-mobile-bridge/issues/203)、[PR #191](https://github.com/try2love/codex-mobile-bridge/pull/191)
- **Claude、Codex 与 DSH 兼容修复。** 修正 Claude 上下文用量读取及原生问题回答校验；改善 Codex 模型目录空值和 Fast 模式策略处理；兼容 DSH 凭据中的空配置段，改善传输错误提示及打开会话后的连接恢复。[PR #189](https://github.com/try2love/codex-mobile-bridge/pull/189)、[PR #192](https://github.com/try2love/codex-mobile-bridge/pull/192)、[PR #190](https://github.com/try2love/codex-mobile-bridge/pull/190)、[#217](https://github.com/try2love/codex-mobile-bridge/issues/217)、[PR #193](https://github.com/try2love/codex-mobile-bridge/pull/193)
- **启动、配置保存与后台稳定性。** 修复可重建状态文件损坏、残留临时文件及数据目录保存异常导致的启动或写入失败；隔离单个会话的维护错误，避免影响其他会话和通知线程。[#184](https://github.com/try2love/codex-mobile-bridge/issues/184)、[#188](https://github.com/try2love/codex-mobile-bridge/issues/188)、[PR #194](https://github.com/try2love/codex-mobile-bridge/pull/194)、[PR #195](https://github.com/try2love/codex-mobile-bridge/pull/195)、[PR #198](https://github.com/try2love/codex-mobile-bridge/pull/198)
- **客户端扫描与协议处理。** 修复 Windows 受保护安装目录导致的客户端扫描失败，改善应用更新后的路径识别；完善 WebSocket 控制帧、分片和二进制消息处理。[#211](https://github.com/try2love/codex-mobile-bridge/issues/211)、[PR #200](https://github.com/try2love/codex-mobile-bridge/pull/200)、[PR #197](https://github.com/try2love/codex-mobile-bridge/pull/197)
- **网络与文件保护。** 支持显式 IPv6 监听，修复公网 IPv6 地址处理；兼容 SSH 登录输出噪音，保留上传完整性校验，并统一拦截 `.git` 大小写变体路径。[#208](https://github.com/try2love/codex-mobile-bridge/issues/208)、[#219](https://github.com/try2love/codex-mobile-bridge/issues/219)、[PR #220](https://github.com/try2love/codex-mobile-bridge/pull/220)、[#221](https://github.com/try2love/codex-mobile-bridge/issues/221)、[PR #222](https://github.com/try2love/codex-mobile-bridge/pull/222)
- **消息管理兼容性。** 修复旧浏览器点击消息管理无反应、新建聊天保留已归档筛选及异常队列文本渲染的问题。[#227](https://github.com/try2love/codex-mobile-bridge/issues/227)、[PR #228](https://github.com/try2love/codex-mobile-bridge/pull/228)、[#229](https://github.com/try2love/codex-mobile-bridge/issues/229)、[PR #230](https://github.com/try2love/codex-mobile-bridge/pull/230)
- **应用外观。** 更新桌面、Android、iOS 和网页应用图标，完善明暗主题适配；网关 App 本体支持跟随系统深色模式。[#181](https://github.com/try2love/codex-mobile-bridge/issues/181)、[PR #182](https://github.com/try2love/codex-mobile-bridge/pull/182)、[#261](https://github.com/try2love/codex-mobile-bridge/issues/261)

更新请覆盖安装，不要先卸载或清除数据。Android 可覆盖 v2.2.1 及本系列预览版；iOS 请沿用原签名身份安装。Mac 首次迁移旧连接凭据时可能需要一次系统授权。切换历史版本时会检查凭据与配置兼容性，不兼容的版本仍可单独下载安装包。

感谢 [@windowmmk](https://github.com/windowmmk)、[@heiqiu47](https://github.com/heiqiu47)、[@mc373906408](https://github.com/mc373906408)、[@hmho000](https://github.com/hmho000)、[@a32556376](https://github.com/a32556376)、[@ufomaker](https://github.com/ufomaker)，以及参与各轮预览测试、提交问题和建议的用户。

### English · Native connections, offline use and gateway improvements

**Update both the gateway and mobile App for compatibility with the latest Codex App native connection and the complete history-download, offline-reading and interaction improvements.**

This stable release brings together the previews since v2.2.1, focusing on Codex native connections, long chats and offline use, Antigravity controls, gateway version management and cross-platform reliability.

- **Newer Codex native connections.** Support the latest Codex App native connection while retaining older clients. Improve recovery after normal launches, client updates and reopening, preserving the original chat, account and execution environment. Fix chats incorrectly becoming read-only after a third-party API execution error. [#252](https://github.com/try2love/codex-mobile-bridge/issues/252) · [#254](https://github.com/try2love/codex-mobile-bridge/issues/254) · [#205](https://github.com/try2love/codex-mobile-bridge/issues/205)
- **Long chats and execution details.** Show cached and recent content first, and load message bodies and execution details separately on demand. Improve intermediate output, expandable processes, elapsed times and historical images while preserving the reading position. Fix older content disappearing after a new input and empty snapshots overwriting streamed text. [#212](https://github.com/try2love/codex-mobile-bridge/issues/212) · [#258](https://github.com/try2love/codex-mobile-bridge/issues/258)
- **Full-history downloads and offline reading.** Download messages, execution details and attachments, reuse existing content, resume interrupted transfers and recover unfinished downloads. Remove offline records by date to reclaim storage.
- **Offline drafts and queued messages.** Keep typing and queue messages while disconnected, retaining a separate next-message draft. On reconnection, verify the original gateway, account and chat before sending in order. Edit explicitly unsent failures in place or remove them; manage unconfirmed sends without duplicating messages. [PR #247](https://github.com/try2love/codex-mobile-bridge/pull/247)
- **Customizable composer.** Choose single- or dual-column layouts, reorder tools by dragging, organize panels and select icon or text labels. Unified send/stop controls and layout changes preserve drafts, with improved narrow-screen, touch and input-focus behavior. [#175](https://github.com/try2love/codex-mobile-bridge/issues/175) · [PR #201](https://github.com/try2love/codex-mobile-bridge/pull/201)
- **Split views and native queued messages.** Open files or tools beside a wide-screen chat and refresh image thumbnails more reliably. Message management displays Codex App's native send-after-completion queue separately from the gateway queue. [PR #178](https://github.com/try2love/codex-mobile-bridge/pull/178)
- **Quota display and optional continuation.** Add a movable Remaining quota tool with consistent rings, time windows and expandable quota pools. Quota-recovery continuation is off by default and supports quota-interrupted tasks for official accounts in the default local Codex Desktop profile. [#255](https://github.com/try2love/codex-mobile-bridge/issues/255) · [PR #256](https://github.com/try2love/codex-mobile-bridge/pull/256) · [PR #257](https://github.com/try2love/codex-mobile-bridge/pull/257)
- **Gateway version selection and download cache.** Browse stable and preview releases and download historical packages for the current OS and architecture. After compatibility checks, upgrade, downgrade or reinstall the current version. Keep installers in a cache labeled by version, format and size, reuse verified downloads and select entries to delete.
- **Update recovery and one-click credential migration.** Improve macOS startup-timeout rollback, Windows installation-directory occupancy checks and configuration backups. On macOS, Migrate credentials appears only when legacy credentials need migration and disappears after success. Keep the old credentials, retry failures and retain existing phone pairings. [#268](https://github.com/try2love/codex-mobile-bridge/issues/268)
- **Windows Codex initialization and shutdown.** Improve normal shutdown when native menus are expanded on demand, and complete the quit, configure, restart and connection-verification sequence during initialization while retaining task and approval checks. [#206](https://github.com/try2love/codex-mobile-bridge/issues/206)
- **Antigravity commands, modes and models.** Support native slash commands, multiple Skills, context compaction and supported native Plan/Goal modes. Select models and reasoning effort separately, refreshing command and model catalogs for the current account and model. [PR #173](https://github.com/try2love/codex-mobile-bridge/pull/173) · [PR #180](https://github.com/try2love/codex-mobile-bridge/pull/180)
- **Antigravity chat management and branching.** Rename, archive and restore chats, set titles for new chats and create native branches from completed replies. Revert to a selected native step, with file rollback left to the user's choice. [#231](https://github.com/try2love/codex-mobile-bridge/issues/231) · [PR #232](https://github.com/try2love/codex-mobile-bridge/pull/232) · [#233](https://github.com/try2love/codex-mobile-bridge/issues/233) · [PR #234](https://github.com/try2love/codex-mobile-bridge/pull/234) · [PR #246](https://github.com/try2love/codex-mobile-bridge/pull/246)
- **Antigravity background tasks and stopping.** View background tasks and subagents and stop individual tasks. Stop the current chat even while a send request is pending. Fix stale state after stopping and recovery when a new task starts on the desktop. [PR #179](https://github.com/try2love/codex-mobile-bridge/pull/179) · [#235](https://github.com/try2love/codex-mobile-bridge/issues/235) · [PR #236](https://github.com/try2love/codex-mobile-bridge/pull/236) · [#223](https://github.com/try2love/codex-mobile-bridge/issues/223) · [PR #224](https://github.com/try2love/codex-mobile-bridge/pull/224) · [#241](https://github.com/try2love/codex-mobile-bridge/issues/241) · [PR #242](https://github.com/try2love/codex-mobile-bridge/pull/242)
- **Antigravity images, references and context.** Send image attachments through the native API and preserve native workspace-file references. Show context capacity, system messages and turn durations when reliable native timestamps are available. [#237](https://github.com/try2love/codex-mobile-bridge/issues/237) · [PR #238](https://github.com/try2love/codex-mobile-bridge/pull/238) · [#239](https://github.com/try2love/codex-mobile-bridge/issues/239) · [PR #240](https://github.com/try2love/codex-mobile-bridge/pull/240)
- **Antigravity version and platform compatibility.** Improve Linux AppImage, extracted-installation and automatic discovery support. Fix project binding for new chats, stale model catalogs and reasoning-effort detection in older versions. Discover environment tokens for newer native services on macOS and Linux. [#210](https://github.com/try2love/codex-mobile-bridge/issues/210) · [PR #209](https://github.com/try2love/codex-mobile-bridge/pull/209) · [#213](https://github.com/try2love/codex-mobile-bridge/issues/213) · [PR #215](https://github.com/try2love/codex-mobile-bridge/pull/215) · [#214](https://github.com/try2love/codex-mobile-bridge/issues/214) · [PR #216](https://github.com/try2love/codex-mobile-bridge/pull/216) · [#249](https://github.com/try2love/codex-mobile-bridge/issues/249) · [PR #250](https://github.com/try2love/codex-mobile-bridge/pull/250)
- **Antigravity history and error recovery.** Improve older-chat reading, history-cache refresh and handling of temporarily unreadable databases. Fix errors caused by missing or malformed account-index fields. [PR #245](https://github.com/try2love/codex-mobile-bridge/pull/245) · [PR #196](https://github.com/try2love/codex-mobile-bridge/pull/196) · [#225](https://github.com/try2love/codex-mobile-bridge/issues/225) · [PR #226](https://github.com/try2love/codex-mobile-bridge/pull/226)
- **Files and Git.** Sort directories by name, modification time or size and upload into the currently browsed directory. Show recent Git commits first, fully page large change lists and share font-size and wrapping settings with diff views. [#262](https://github.com/try2love/codex-mobile-bridge/issues/262) · [#263](https://github.com/try2love/codex-mobile-bridge/issues/263) · [#264](https://github.com/try2love/codex-mobile-bridge/issues/264)
- **Chat lists and device management.** Show the last user-input time, improve project grouping and platform-specific path handling. Display readable browser, device-model and app-version information for connected devices and allow renaming. [#265](https://github.com/try2love/codex-mobile-bridge/issues/265)
- **Task-completion notifications.** Optionally include a final-answer excerpt; this is off by default. Fix inconsistent Android notification-panel styling in dark mode. [#163](https://github.com/try2love/codex-mobile-bridge/issues/163) · [#176](https://github.com/try2love/codex-mobile-bridge/issues/176)
- **Mobile connections and refresh.** Improve reachability checks for slow responses over cellular, Tailscale and similar connections, avoiding premature offline reports. Fix iOS Refresh page not actually reloading, and reuse appearance and toolbar preferences for the same computer connection. [#218](https://github.com/try2love/codex-mobile-bridge/issues/218)
- **ZCode login and local connections.** Fix browser authorization handoff for official remote access and improve handling of deleted working directories and new chats. Add all upstream models at once after fetching them, with stronger checks for unknown task state and native questions. [#174](https://github.com/try2love/codex-mobile-bridge/issues/174) · [#204](https://github.com/try2love/codex-mobile-bridge/issues/204) · [#203](https://github.com/try2love/codex-mobile-bridge/issues/203) · [PR #191](https://github.com/try2love/codex-mobile-bridge/pull/191)
- **Claude, Codex and DSH compatibility.** Correct Claude context-usage reads and native-question validation. Handle nullable Codex model catalogs and Fast-mode policies. Support empty configuration sections in DSH credentials, improve transport errors and restore connections after opening a chat. [PR #189](https://github.com/try2love/codex-mobile-bridge/pull/189) · [PR #192](https://github.com/try2love/codex-mobile-bridge/pull/192) · [PR #190](https://github.com/try2love/codex-mobile-bridge/pull/190) · [#217](https://github.com/try2love/codex-mobile-bridge/issues/217) · [PR #193](https://github.com/try2love/codex-mobile-bridge/pull/193)
- **Startup, configuration saves and background stability.** Fix startup and write failures caused by corrupt rebuildable state, leftover temporary files and data-directory save errors. Isolate maintenance failures in one chat so other chats and notification workers keep working. [#184](https://github.com/try2love/codex-mobile-bridge/issues/184) · [#188](https://github.com/try2love/codex-mobile-bridge/issues/188) · [PR #194](https://github.com/try2love/codex-mobile-bridge/pull/194) · [PR #195](https://github.com/try2love/codex-mobile-bridge/pull/195) · [PR #198](https://github.com/try2love/codex-mobile-bridge/pull/198)
- **Client discovery and protocol handling.** Fix client scans blocked by protected Windows installation directories and improve path discovery after application updates. Correct WebSocket control-frame, fragmentation and binary-message handling. [#211](https://github.com/try2love/codex-mobile-bridge/issues/211) · [PR #200](https://github.com/try2love/codex-mobile-bridge/pull/200) · [PR #197](https://github.com/try2love/codex-mobile-bridge/pull/197)
- **Networking and file protection.** Support explicit IPv6 listeners and fix public IPv6 address handling. Tolerate SSH login-output noise while retaining upload-integrity verification, and consistently block case variants of .git paths. [#208](https://github.com/try2love/codex-mobile-bridge/issues/208) · [#219](https://github.com/try2love/codex-mobile-bridge/issues/219) · [PR #220](https://github.com/try2love/codex-mobile-bridge/pull/220) · [#221](https://github.com/try2love/codex-mobile-bridge/issues/221) · [PR #222](https://github.com/try2love/codex-mobile-bridge/pull/222)
- **Message-management compatibility.** Fix message management failing to open in older browsers, archived filters persisting into new chats and malformed queue-text rendering. [#227](https://github.com/try2love/codex-mobile-bridge/issues/227) · [PR #228](https://github.com/try2love/codex-mobile-bridge/pull/228) · [#229](https://github.com/try2love/codex-mobile-bridge/issues/229) · [PR #230](https://github.com/try2love/codex-mobile-bridge/pull/230)
- **Application appearance.** Update desktop, Android, iOS and web icons with light/dark variants, and let the gateway App follow the system dark theme. [#181](https://github.com/try2love/codex-mobile-bridge/issues/181) · [PR #182](https://github.com/try2love/codex-mobile-bridge/pull/182) · [#261](https://github.com/try2love/codex-mobile-bridge/issues/261)

Install over the existing App without uninstalling or clearing data. Android supports in-place upgrades from v2.2.1 and this preview series; use your existing signing identity for iOS. Initial migration of legacy macOS connection credentials may require one system authorization. Switching to a historical version checks credential and configuration compatibility; incompatible installers remain available for separate download.

Thanks to [@windowmmk](https://github.com/windowmmk), [@heiqiu47](https://github.com/heiqiu47), [@mc373906408](https://github.com/mc373906408), [@hmho000](https://github.com/hmho000), [@a32556376](https://github.com/a32556376), [@ufomaker](https://github.com/ufomaker), and everyone who tested previews and shared issues and suggestions.

### 安装 / Installation

桌面、Android 与 iOS 版本 **2.2.2**；Android/iOS build **93**。

Desktop, Android and iOS version **2.2.2**; Android/iOS build **93**.

## v2.2.2-preview.4 · 完整历史、离线消息与原生连接改进

本次预览版重点改进长会话阅读、完整历史传输与离线使用，并继续完善 Codex 原生连接、额度展示和文件管理。建议同时更新网关和手机 App，以使用完整的离线功能。

**2026-11-26 桌面更新补丁**：同一 Preview 4 Release 更新桌面安装包。修复 Mac 旧连接凭据待迁移时的更新超时回滚，并为 Windows 补充 Codex 运行时占用预检。从 Preview 3 升级的 Windows 用户仍需先结束任务、正常退出 Codex，以及使用本地连接的 ZCode。Mac 更新后若提示旧凭据待迁移，请在电脑端连接设置中显式迁移并重启网关。

此前下载或安装过 Preview 4 的用户，请在“历史版本与安装包”中点击“刷新”，重新选择 Preview 4 并安装；普通“检查更新”不会提示同版本补丁。请勿先卸载或清除数据。桌面产品源码为 [660defca](https://github.com/try2love/codex-mobile-bridge/commit/660defca47657ed2215765c0e825dc029e84b84b)，Mac ARM64 使用产品代码相同、只补充测试与验收工具的 [91e6730a](https://github.com/try2love/codex-mobile-bridge/commit/91e6730a839e91fd20013157ac3310ce559827aa)。保留原 tag，GitHub 自动源码归档仍对应首次发布；手机安装包不变。

- **完整历史传输与离线阅读**：支持将已保存的会话正文、中间过程和附件下载到手机，复用已有内容、断点续传并恢复未完成任务。离线记录支持按日期清理并回收存储空间。
- **离线草稿与待发消息**：断网后仍可继续输入，将消息存入待发队列，同时保留下一条草稿。重连后核对原网关、账号和会话，按顺序投递；明确未发送的失败消息可原位编辑或移除，发送结果未知时继续核对，避免重复发送。
- **长会话加载与展示**：优先展示已有内容，减少缓存读写对前台阅读的影响；完善旧历史补全、过程分页和附件链接，修复部分回复的模型、时间信息缺失，以及新一轮开始后历史显示不完整的问题。关联 [#258](https://github.com/try2love/codex-mobile-bridge/issues/258)。
- **Codex 原生连接**：改进 macOS、Windows 和 Linux 上正常启动 Codex App 后的原生接入与连接恢复，继续保留原会话和执行上下文。
- **额度展示与可选自动继续**：新增可自定义位置的“剩余额度”工具，统一额度圆环、窗口和可展开额度池；提供默认关闭的额度恢复后自动继续功能，目前限默认配置下的本机 Codex Desktop 官方账号。关联 [PR #256](https://github.com/try2love/codex-mobile-bridge/pull/256)、[PR #257](https://github.com/try2love/codex-mobile-bridge/pull/257)。
- **文件与 Git 管理**：目录支持按名称、修改时间和大小排序；允许向当前浏览的宿主目录上传；大型仓库的 Git 变更列表支持完整分页。关联 [#262](https://github.com/try2love/codex-mobile-bridge/issues/262)、[#263](https://github.com/try2love/codex-mobile-bridge/issues/263)、[#264](https://github.com/try2love/codex-mobile-bridge/issues/264)。
- **聊天列表与交互**：列表显示最后一次用户输入的时间；改进按已登记项目根目录归类，正确区分 Windows 与 Mac/Linux 的路径规则；修复打开 DSH 会话后的连接问题，支持关闭聊天状态提示，并优化触控焦点和输入区按钮。时间显示关联 [#265](https://github.com/try2love/codex-mobile-bridge/issues/265)。
- **设备与通知**：已连接设备显示更易读的浏览器、机型与 App 版本信息，支持重命名；任务完成通知可选择包含最终回答摘要，默认关闭。通知关联 [#163](https://github.com/try2love/codex-mobile-bridge/issues/163)。
- **Antigravity 适配**：改进新版接入发现、较早会话读取与未知发送提示；支持经原生状态核验后撤回消息，文件回退由用户单独选择。关联 [PR #245](https://github.com/try2love/codex-mobile-bridge/pull/245)、[PR #246](https://github.com/try2love/codex-mobile-bridge/pull/246)、[PR #247](https://github.com/try2love/codex-mobile-bridge/pull/247)、[PR #250](https://github.com/try2love/codex-mobile-bridge/pull/250)。
- **接入识别与网络**：修复已切回原配置后仍被识别为 Magpie 接管的问题；增加显式 IPv6 监听支持。关联 [#259](https://github.com/try2love/codex-mobile-bridge/issues/259)、[#208](https://github.com/try2love/codex-mobile-bridge/issues/208)。
- **macOS 凭据与更新备份**：改进网关凭据保存，升级备份包含完整的凭据资料，并在切换旧版本前检查可读性。
- **HarmonyOS 实验客户端**：在共享工作台基础上补充原生复制、文件上传下载、绑定保存和分页离线归档的源码实现。当前仍为实验源码，尚未完成 HAP 构建与真机验收。关联 [PR #248](https://github.com/try2love/codex-mobile-bridge/pull/248)。

使用新版凭据格式的 macOS 配置暂不能直接切换回 Preview 3 或更早版本；历史安装包仍可单独下载，手动回退需先备份并恢复兼容凭据。

感谢 [a32556376](https://github.com/a32556376)、[windowmmk](https://github.com/windowmmk)、[Aplier](https://github.com/Aplier) 的贡献，以及参与测试和反馈的用户。

### English

This preview focuses on long-chat reading, full-history transfers and offline use, with further improvements to Codex native connections, quota displays and file management. Update both the gateway and mobile app for the complete offline feature set.

**Desktop hotfix — November 26, 2026:** the same Preview 4 release receives replacement desktop packages. The hotfix prevents macOS update rollback when legacy connection credentials await migration and adds Windows checks for Codex runtimes holding the installation open. Windows users upgrading from Preview 3 must still finish tasks and quit Codex normally, plus ZCode if using the local connection. If macOS reports pending legacy credentials, explicitly migrate them in the computer's connection settings and restart the gateway.

If you previously downloaded or installed Preview 4, refresh History and installation packages, select Preview 4 again and install it; ordinary Check for updates does not announce same-version patches. Do not uninstall or clear data. Desktop product source: [660defca](https://github.com/try2love/codex-mobile-bridge/commit/660defca47657ed2215765c0e825dc029e84b84b). Mac ARM64 uses [91e6730a](https://github.com/try2love/codex-mobile-bridge/commit/91e6730a839e91fd20013157ac3310ce559827aa), with identical product code and changes only to tests and acceptance tools. The original tag and automatic GitHub source archives remain at the initial release; mobile packages are unchanged.

- **Full-history transfers and offline reading:** download saved messages, intermediate processes and attachments to your phone, reuse existing content, resume interrupted transfers and recover unfinished tasks. Remove offline records by date and reclaim their storage.
- **Offline drafts and outbox:** keep typing while disconnected, queue a message and retain a separate draft for the next one. After reconnection, verify the original gateway, account and chat before delivering in order. Edit explicitly unsent failures in place or remove them; continue checking unknown results to avoid duplicate sends.
- **Long-chat loading and display:** show existing content first and reduce cache work that interrupts reading. Improve older-history completion, process paging and attachment links; restore missing model/time metadata and retain history when a new turn starts. [#258](https://github.com/try2love/codex-mobile-bridge/issues/258)
- **Codex native connections:** improve native access and recovery after ordinary Codex App launches on macOS, Windows and Linux, retaining the original chat and execution context.
- **Quotas and optional continuation:** add a movable Remaining quota tool, shared quota rings/windows and expandable pools. Quota-recovery continuation is off by default and currently limited to the default local Codex Desktop profile with an official account. [PR #256](https://github.com/try2love/codex-mobile-bridge/pull/256) · [PR #257](https://github.com/try2love/codex-mobile-bridge/pull/257)
- **Files and Git:** sort directories by name, modification time or size; upload into the currently browsed host directory; page through the full Git change list in large repositories. [#262](https://github.com/try2love/codex-mobile-bridge/issues/262) · [#263](https://github.com/try2love/codex-mobile-bridge/issues/263) · [#264](https://github.com/try2love/codex-mobile-bridge/issues/264)
- **Chat lists and interaction:** show the last user-input time, group chats by registered project roots using the correct Windows or Mac/Linux path rules, fix connections when opening DSH chats, allow status notices to be dismissed and refine touch focus and composer buttons. Time display: [#265](https://github.com/try2love/codex-mobile-bridge/issues/265)
- **Devices and notifications:** show readable browser, device-model and app-version details and allow devices to be renamed. Task-completion notifications can include a final-answer excerpt; this is off by default. [#163](https://github.com/try2love/codex-mobile-bridge/issues/163)
- **Antigravity:** improve discovery of newer native connections, older-chat reading and unknown-send notices. Revert messages after verifying native state; file rollback remains a separate user choice. [PR #245](https://github.com/try2love/codex-mobile-bridge/pull/245) · [PR #246](https://github.com/try2love/codex-mobile-bridge/pull/246) · [PR #247](https://github.com/try2love/codex-mobile-bridge/pull/247) · [PR #250](https://github.com/try2love/codex-mobile-bridge/pull/250)
- **Connection detection and networking:** stop reporting Magpie ownership after the original configuration is restored; support explicit IPv6 listeners. [#259](https://github.com/try2love/codex-mobile-bridge/issues/259) · [#208](https://github.com/try2love/codex-mobile-bridge/issues/208)
- **macOS credentials and update backups:** improve gateway credential storage, include complete credential files in upgrade backups and check readability before switching to older versions.
- **Experimental HarmonyOS client:** extend the shared workbench with source implementations of native copying, file uploads/downloads, saved bindings and paged offline archives. HAP builds and physical-device acceptance have not been completed. [PR #248](https://github.com/try2love/codex-mobile-bridge/pull/248)

macOS profiles using the new credential format cannot switch directly to Preview 3 or earlier. Older installers remain available to download; manual rollback requires a backup and restoration of compatible credentials.

Thanks to [a32556376](https://github.com/a32556376), [windowmmk](https://github.com/windowmmk), [Aplier](https://github.com/Aplier), and everyone who tested and reported issues.

### 安装 / Installation

桌面与 Android 版本 **2.2.2-preview.4**；Android/iOS build **92**，iOS marketing version **2.2.2**。Android 沿用 v2.2.1 与此前 2.2.2 预览版的应用标识和持久签名，覆盖安装可保留连接及草稿。iOS 未签名 IPA 需使用自己的原签名身份安装。请勿先卸载或清除数据。本预览版不替换 v2.2.1 稳定版。

Desktop/Android version **2.2.2-preview.4**, Android/iOS build **92**, iOS marketing version **2.2.2**. Android retains the application and persistent signing identities used by v2.2.1 and earlier 2.2.2 previews for in-place upgrades. Sign the unsigned iOS IPA with your existing identity. Do not uninstall or clear data first. This prerelease does not replace stable v2.2.1.

## v2.2.2-preview.3 · 新版 Codex 原生连接适配与网关更新优化

本次预览版适配新版 Codex Desktop 原生连接，并改善网关更新重试、配置恢复与卸载数据保留。[#252](https://github.com/try2love/codex-mobile-bridge/issues/252) · [#254](https://github.com/try2love/codex-mobile-bridge/issues/254)

**建议更新网关，以适配最新版 Codex App 原生连接。**

### 新增与改进

- **新版 Codex 原生连接。** 支持新版 hosted Desktop 的原生聊天读取、发送、停止与审批，并兼容旧版连接。首次正常准备连接时，可能需要重启 Codex 一次。
- **连接恢复与长会话读取。** 改善 Codex 重开后的接入恢复，冷聊天和单聊天重建不再连带断开其他聊天；实时连接优先跟随当前回合，较早历史按需读取，编辑重发后仍可查看保留的前文。
- **运行状态展示。** 修正历史时间单位混用导致的异常超大用时；自动重试警告不再反复作为终止错误置底，真实失败和工具错误继续显示。
- **手机应用图标。** Android 和 iOS 同步新版图标，补齐此前只更新桌面与网页的遗漏。[#181](https://github.com/try2love/codex-mobile-bridge/issues/181) · [PR #182](https://github.com/try2love/codex-mobile-bridge/pull/182)
- **自由选择网关版本。** 从更新页查看全部已发布的正式版与预览版，并选择适合本机系统与架构的安装包；可单独下载，也可确认后切换到较新、较旧或当前版本。后续正式版与本预览版可双向切换，较早安装包保留明确的手动安装入口。
- **下载缓存管理。** 完整安装包在更新成功后继续保留，列表标注版本、系统、架构、格式和大小，可勾选删除；重复下载或安装前重新校验并复用缓存。
- **Windows 配置与恢复。** 改善配置文件权限处理，保留恢复副本；返回稳定版时恢复兼容配置。
- **卸载数据保留。** 默认保留数据，可选择仅清理 Bridge 自有目录。

### 更新说明

这是预览版，v2.2.1 仍为最新稳定版。v2.2.1 的既有更新器不会发现预览版，首次体验需手动安装；preview.1 的 Mac/Windows 用户及 preview.2 用户可通过检查更新升级；Linux preview.1 需手动安装。

从 Preview 3 开始，版本选择与下载缓存由用户管理；旧程序不会因此自动获得新入口。自动替换继续校验发布签名、安装包和资料格式，并在切换前备份当前网关配置。需手动安装的包会明确提示，打开安装器不代表安装已完成。

Android 版本为 **2.2.2-preview.3**，build **63**，沿用 v2.2.1、preview.1 和 preview.2 的应用标识与持久签名，可覆盖升级。iOS marketing version 为 **2.2.2**、build **63**；未签名 IPA 需要自行签名。原生操作以客户端实际能力为准。

---

### English · Newer Codex native connections and gateway update improvements

This preview supports newer Codex Desktop native connections and improves gateway update retries, configuration recovery and data retention during uninstall. [#252](https://github.com/try2love/codex-mobile-bridge/issues/252) · [#254](https://github.com/try2love/codex-mobile-bridge/issues/254)

**Updating the gateway is recommended for compatibility with the latest Codex App native connection.**

### Features and improvements

- **Newer Codex native connections.** Read native chats, send messages, stop turns and handle approvals through newer hosted Desktop connections while retaining older connection support. Initial connection setup may require one Codex restart.
- **Connection recovery and long chats.** Improve recovery after Codex reopens. Joining a cold chat or rebuilding one chat no longer disconnects other chats. Follow the current native turn first, load older history on demand, and retain readable history after editing and resending.
- **Runtime status.** Fix excessively large elapsed times caused by mixed timestamp units. Automatic retry warnings no longer recur as terminal errors; actual failures and tool errors remain visible.
- **Mobile app icons.** Update Android and iOS icons to match the new artwork previously shipped on desktop and web. [#181](https://github.com/try2love/codex-mobile-bridge/issues/181) · [PR #182](https://github.com/try2love/codex-mobile-bridge/pull/182)
- **Choose any gateway release.** Browse all published stable and preview releases and select packages for the current OS and architecture. Download without installing, or explicitly switch to a newer, older or current version. Future stable releases and this preview support switching in either direction; older packages retain an explicit manual installation path.
- **Manage download caches.** Keep complete packages after successful updates. See each version, OS, architecture, format and size, and select packages to delete. Revalidate cached files before reusing them for a download or installation.
- **Windows configuration and recovery.** Improve configuration file permissions and retain recovery copies; restore compatible settings when returning to stable.
- **Keep data during uninstall.** Preserve data by default, with an option to remove only Bridge-owned directories.

### Installation

v2.2.1 remains the latest stable release. Its existing updater filters previews, so first-time preview users must install manually. Preview.1 users on macOS/Windows and preview.2 users can check for updates. Linux preview.1 requires a manual install.

Starting with Preview 3, users control version selection and download caches; previously installed older apps do not gain the new chooser automatically. Automatic replacement still validates the signed release, package and data format, and backs up current gateway settings before switching. Manual installation is clearly labeled; opening an installer does not mean installation has completed.

Android version **2.2.2-preview.3**, build **63**, keeps the application and persistent signing identities used by v2.2.1, preview.1 and preview.2 for in-place upgrades. iOS marketing version is **2.2.2**, build **63**; the unsigned IPA requires your own signing. Native operations depend on the connected client's capabilities.

## v2.2.2-preview.2 · 可定制输入区、原生聊天控制与更新渠道选择

本次预览版重点改进聊天输入与过程阅读，补齐 Antigravity 原生会话操作，修复 preview.1 反馈中的连接、启动、模型和消息展示问题，并新增正式／预览版本选择。

### 新增与改进

- **选择预览版与返回正式版。** 网关更新页可分别查看正式版和预览版，切换选项只查询，不自动下载或重启。Mac、Windows 可在确认具体版本后安装预览版，或从本轮预览版返回已核验兼容的 v2.2.1；保留原数据目录，不自动用旧备份覆盖期间新增的配置。Linux 提供版本选择、受支持包的校验下载及系统安装入口；缺少签名包信息的旧版本通过对应官方发布页手动安装。
- **可定制聊天输入区。** 支持单栏、双栏布局，工具拖动排序、面板收纳和图标／文字显示。统一发送与停止控件，排队和引导方式随当前会话能力同步，调整布局保留草稿。[#175](https://github.com/try2love/codex-mobile-bridge/issues/175) · [PR #201](https://github.com/try2love/codex-mobile-bridge/pull/201)
- **试验性原生回合折叠。** 成功完成且具有明确最终回答的回合可收起中间思考与工具过程；用户输入、补充消息、文件结果和最终回答保持可见。运行中、失败、中断或信息不足时保持展开，手动展开在当前聊天刷新和补载时保留。有可信原生起止时间才显示耗时。[#212](https://github.com/try2love/codex-mobile-bridge/issues/212)
- **查看 Codex 桌面待发消息。** 消息管理显示本机 Codex App 中“完成后发送”的原生队列，与网关队列区分。Codex 继续负责发送，原生条目的编辑、排序和撤回仍在桌面端完成。
- **Antigravity 原生会话操作。** 支持改名、归档与恢复、新建标题，以及从已完成回复创建原生分支；操作继续核验任务、审批、队列、服务身份和项目归属。[#231](https://github.com/try2love/codex-mobile-bridge/issues/231) · [PR #232](https://github.com/try2love/codex-mobile-bridge/pull/232) · [#233](https://github.com/try2love/codex-mobile-bridge/issues/233) · [PR #234](https://github.com/try2love/codex-mobile-bridge/pull/234)
- **Antigravity 任务与内容支持。** 查看后台任务和子代理，单独停止已核验归属的任务；补充原生上下文容量、系统消息、图片输入和工作区引用，改善停止后桌面新一轮任务的恢复判断。[PR #236](https://github.com/try2love/codex-mobile-bridge/pull/236) · [PR #238](https://github.com/try2love/codex-mobile-bridge/pull/238) · [PR #240](https://github.com/try2love/codex-mobile-bridge/pull/240) · [PR #242](https://github.com/try2love/codex-mobile-bridge/pull/242)
- **Git 历史优先。** Git 子页先读取最近提交，再按需加载更早记录；大型工作区的变更扫描不再阻塞历史查看，变更列表仍可单独打开。
- **新的明暗应用图标。** 桌面运行图标和网页标识跟随对应外观，macOS 菜单栏继续使用单色图标。[#181](https://github.com/try2love/codex-mobile-bridge/issues/181) · [PR #182](https://github.com/try2love/codex-mobile-bridge/pull/182)

### 修复与优化

- 改善手机慢连接判断：快速探测超时后进行一次有截止时间的确认，减少蜂窝、Tailscale 等慢响应场景的过早离线提示；修复 iOS 原生“刷新页面”未实际重新加载。[#218](https://github.com/try2love/codex-mobile-bridge/issues/218)
- 保留 Codex 已收到的流式正文，避免后续空快照抹去内容；省略没有正文和附件的空白回答占位，同步聊天标题，修复第三方 API 执行错误后连接错误退为只读。[#205](https://github.com/try2love/codex-mobile-bridge/issues/205)
- 改善 Windows 取消 CLI 恢复时的并发文件读取，避免取消操作偶发写入失败；不重启或重发未确认任务。
- 修复 Windows Codex 正常退出，兼容原生菜单按需展开，继续核验任务和进程身份。[#206](https://github.com/try2love/codex-mobile-bridge/issues/206)
- 改善 Antigravity Linux AppImage、自定义解压目录与自动发现；修复新聊天项目绑定、旧模型缓存和变体思考强度选择。[#210](https://github.com/try2love/codex-mobile-bridge/issues/210) · [PR #209](https://github.com/try2love/codex-mobile-bridge/pull/209) · [#213](https://github.com/try2love/codex-mobile-bridge/issues/213) · [#214](https://github.com/try2love/codex-mobile-bridge/issues/214) · [PR #216](https://github.com/try2love/codex-mobile-bridge/pull/216)
- 改善损坏状态和受保护 WindowsApps 目录对启动、扫描的影响；处理 ZCode 工作目录被删除、新聊天接入状态及 API 模型批量添加，兼容 DSH 原生凭据空配置段。[PR #200](https://github.com/try2love/codex-mobile-bridge/pull/200) · [#211](https://github.com/try2love/codex-mobile-bridge/issues/211) · [#204](https://github.com/try2love/codex-mobile-bridge/issues/204) · [#203](https://github.com/try2love/codex-mobile-bridge/issues/203) · [#217](https://github.com/try2love/codex-mobile-bridge/issues/217)
- 修复公网 IPv6 地址处理、SSH 登录输出干扰和上传校验；统一阻止 `.git` 大小写变体路径。补齐旧浏览器消息管理兼容，新建聊天后取消已归档筛选，并改善异常队列文本处理。[#208](https://github.com/try2love/codex-mobile-bridge/issues/208) · [PR #220](https://github.com/try2love/codex-mobile-bridge/pull/220) · [PR #222](https://github.com/try2love/codex-mobile-bridge/pull/222) · [PR #228](https://github.com/try2love/codex-mobile-bridge/pull/228) · [PR #230](https://github.com/try2love/codex-mobile-bridge/pull/230)

### 更新说明

这是预览版，v2.2.1 仍为最新稳定版。现有 v2.2.1 更新器不会发现预览版，首次体验需手动安装；新版入口不能反向添加到已经安装的旧程序。preview.1 用户可通过检查更新升级。建议同步更新网关与手机 App，以获得手机探测和 iOS 刷新修复。

返回正式版会再次验证具体目标、包签名及数据兼容范围，未知或不兼容的旧版不会直接安装。Linux 安装器可能需要本机管理员确认；打开安装器不表示安装已经完成。

Android 沿用 v2.2.1 和 preview.1 的应用标识与持久签名，可覆盖升级；v2.2.0 旧 App 仍独立安装，绑定与草稿不会自动迁移。iOS 源码和未签名 IPA 需要自行签名。

回合折叠属于试验性功能；原生分支、任务控制、上下文和耗时以当前客户端实际提供的能力与数据为准。欢迎在 [反馈区 #199](https://github.com/try2love/codex-mobile-bridge/issues/199) 反馈输入区定制、过程展开、慢连接、Antigravity 操作和版本切换体验。

感谢 [@heiqiu47](https://github.com/heiqiu47)、[@windowmmk](https://github.com/windowmmk)、[@mc373906408](https://github.com/mc373906408) 和 [@hmho000](https://github.com/hmho000) 的功能贡献与修复建议。

---

### English · Customizable composer, native chat controls and release channels

This preview improves composing and reading chats, adds native Antigravity operations, fixes connection and presentation issues reported for preview.1, and adds explicit stable/preview selection.

### Features and improvements

- **Choose previews or return to stable.** View stable and preview releases separately without downloading or restarting on selection. On macOS and Windows, explicitly confirm a preview installation or return from this preview series to the verified compatible v2.2.1. Keep the live data directory; do not overwrite newer settings with an old backup. Linux offers release selection, verified downloads where signed package metadata is available, and system installation; older releases without signed Linux metadata use their official release page for manual installation.
- **Customize the composer.** Use one or two rows, drag tools between aligned regions and the tool panel, and choose icons, labels or both. Shared send/stop controls follow native capabilities while preserving drafts. [#175](https://github.com/try2love/codex-mobile-bridge/issues/175) · [PR #201](https://github.com/try2love/codex-mobile-bridge/pull/201)
- **Experimental native-turn folding.** Fold intermediate reasoning and tools only for successful turns with an identified final answer. Keep user inputs, supplements, file results and final answers visible. Running, failed, interrupted or unverified turns stay expanded; manual expansion survives refreshes and history loading in the current chat. Show elapsed time only when native timestamps support it. [#212](https://github.com/try2love/codex-mobile-bridge/issues/212)
- **Read Codex desktop follow-ups.** Message management shows messages queued in the local Codex App separately from gateway-owned entries. Codex retains dispatch ownership; edit, reorder and withdraw native entries in the desktop app.
- **Antigravity native operations.** Rename, archive/restore, set new-chat titles and fork completed replies while retaining task, approval, queue, service and project checks. [PR #232](https://github.com/try2love/codex-mobile-bridge/pull/232) · [PR #234](https://github.com/try2love/codex-mobile-bridge/pull/234)
- **Antigravity tasks and content.** View and individually stop verified background tasks and child agents; support native context capacity, system messages, image input and workspace references. Improve recovery when the desktop starts a new turn after stopping. [PR #236](https://github.com/try2love/codex-mobile-bridge/pull/236) · [PR #238](https://github.com/try2love/codex-mobile-bridge/pull/238) · [PR #240](https://github.com/try2love/codex-mobile-bridge/pull/240) · [PR #242](https://github.com/try2love/codex-mobile-bridge/pull/242)
- **Git history first.** Read recent commits and paginate older history without waiting for a large working-tree scan. Changes remain a separate view.
- **New themed icons.** Desktop runtime icons and web branding follow their applicable appearance; macOS retains a monochrome menu-bar icon. [#181](https://github.com/try2love/codex-mobile-bridge/issues/181) · [PR #182](https://github.com/try2love/codex-mobile-bridge/pull/182)

### Fixes

- Confirm slow mobile gateway reads within a shared deadline after the initial timeout; fix native iOS page refresh. [#218](https://github.com/try2love/codex-mobile-bridge/issues/218)
- Preserve streamed Codex content across empty snapshots, omit empty assistant placeholders, synchronize titles, and keep terminal API errors from incorrectly making the conversation read-only. [#205](https://github.com/try2love/codex-mobile-bridge/issues/205)
- Prevent concurrent recovery-record reads from intermittently blocking cancellation on Windows, without restarting or replaying uncertain tasks.
- Restore normal Windows Codex quit through its verified lazy native menu. [#206](https://github.com/try2love/codex-mobile-bridge/issues/206)
- Improve Antigravity Linux AppImage/discovery, new-chat project binding, stale model catalogs and legacy effort selection. [#210](https://github.com/try2love/codex-mobile-bridge/issues/210) · [PR #209](https://github.com/try2love/codex-mobile-bridge/pull/209) · [#213](https://github.com/try2love/codex-mobile-bridge/issues/213) · [#214](https://github.com/try2love/codex-mobile-bridge/issues/214) · [PR #216](https://github.com/try2love/codex-mobile-bridge/pull/216)
- Handle corrupt rebuildable state, protected WindowsApps enumeration, removed ZCode workspaces, new-session readiness, bulk API model additions and empty native DSH credential sections. [PR #200](https://github.com/try2love/codex-mobile-bridge/pull/200) · [#211](https://github.com/try2love/codex-mobile-bridge/issues/211) · [#204](https://github.com/try2love/codex-mobile-bridge/issues/204) · [#203](https://github.com/try2love/codex-mobile-bridge/issues/203) · [#217](https://github.com/try2love/codex-mobile-bridge/issues/217)
- Fix public IPv6 origins, noisy SSH login output and upload verification; reject case variants of `.git` paths consistently. Support message management in older browsers and correct archived filters and nullable queue text. [#208](https://github.com/try2love/codex-mobile-bridge/issues/208) · [PR #220](https://github.com/try2love/codex-mobile-bridge/pull/220) · [PR #222](https://github.com/try2love/codex-mobile-bridge/pull/222) · [PR #228](https://github.com/try2love/codex-mobile-bridge/pull/228) · [PR #230](https://github.com/try2love/codex-mobile-bridge/pull/230)

### Installation

v2.2.1 remains the latest stable release. Its existing updater filters previews, so first-time preview users must install manually. Preview.1 users can check for updates. Update the gateway and mobile app for the full mobile probing and iOS refresh fixes.

Returning to stable verifies the exact target, package signature and data compatibility. Unknown or incompatible older targets are not installed directly. Linux installation may require local administrator confirmation; opening the installer is not completion evidence.

Android retains the identity and persistent signer used by v2.2.1 and preview.1. The legacy v2.2.0 app remains separate and its bindings/drafts do not migrate automatically. iOS source and unsigned IPA require your own signing.

Turn folding is experimental; native operations and timing depend on the current client's capabilities and evidence. Share feedback in [#199](https://github.com/try2love/codex-mobile-bridge/issues/199).

Thanks to [@heiqiu47](https://github.com/heiqiu47), [@windowmmk](https://github.com/windowmmk), [@mc373906408](https://github.com/mc373906408) and [@hmho000](https://github.com/hmho000).

---

## v2.2.2-preview.1 · 长会话阅读、Antigravity 操作与稳定性改进

**预览版。** 本次更新重点改善长会话的打开、回看和过程阅读，并补齐 Antigravity 原生操作与多客户端异常处理。

### 新增与改进

- **长会话按需加载。** 对话正文与执行过程分别分页；思考、工具调用和已完成任务可折叠，展开时再读取过程详情。复用按已核验网关和会话隔离的近期历史缓存，保留上翻阅读位置与历史图片引用，避免新消息或过程展开将视图拉走。
- **Antigravity 原生指令与模式。** 支持原生 `/` 指令、Skill 多选、`/compact` 及经能力核验的计划和目标模式；指令目录随当前模型和账号刷新。结构化操作不进入仅支持文本的忙碌队列。[PR #173](https://github.com/try2love/codex-mobile-bridge/pull/173)
- **模型与思考强度分开选择。** Antigravity 将可确认的同一模型变体归组，保留原生模型标识和所选强度；无法可靠归组的模型仍独立显示。[PR #180](https://github.com/try2love/codex-mobile-bridge/pull/180)
- **停止与分屏更直接。** Antigravity 停止操作覆盖原生任务树，发送尚未返回时仍可停止当前会话。宽屏工作台可从聊天直接打开右侧文件或工具分屏，并改善分屏图片缩略图刷新。[PR #179](https://github.com/try2love/codex-mobile-bridge/pull/179) · [PR #178](https://github.com/try2love/codex-mobile-bridge/pull/178)

### 修复与优化

- **客户端更新与登录。** 改善应用升级后的路径发现、原生进程归属与 Codex 启动恢复，修复 SSH 模型目录读取；修复 ZCode 官方远控的 OAuth 弹窗和系统浏览器授权衔接。[#174](https://github.com/try2love/codex-mobile-bridge/issues/174)
- **模型目录与原生响应。** 修复 Claude 上下文用量拆包、Codex 空值目录、ZCode 未知状态及 Claude/ZCode 问答校验；改善 DeepSeek 传输与错误响应提示。保留有效模型缓存；Fast 策略、账号身份或任务状态未核验时保持明确的受限状态。[#186](https://github.com/try2love/codex-mobile-bridge/issues/186) · [#187](https://github.com/try2love/codex-mobile-bridge/issues/187) · [PR #189](https://github.com/try2love/codex-mobile-bridge/pull/189) · [PR #190](https://github.com/try2love/codex-mobile-bridge/pull/190) · [PR #191](https://github.com/try2love/codex-mobile-bridge/pull/191) · [PR #192](https://github.com/try2love/codex-mobile-bridge/pull/192) · [PR #193](https://github.com/try2love/codex-mobile-bridge/pull/193)
- **通知、重连与启动。** 可重建的通知状态损坏不再阻止网关启动或终止通知线程；配置写入不再被遗留临时文件持续阻塞。隔离单个会话维护失败，改善 Antigravity 观察数据库损坏、WebSocket 控制帧与分片处理、桌面数据目录保存及启动失败提示。已保存数据目录不可用时明确报错，避免误用空目录。[#184](https://github.com/try2love/codex-mobile-bridge/issues/184) · [#188](https://github.com/try2love/codex-mobile-bridge/issues/188) · [PR #194](https://github.com/try2love/codex-mobile-bridge/pull/194) · [PR #195](https://github.com/try2love/codex-mobile-bridge/pull/195) · [PR #196](https://github.com/try2love/codex-mobile-bridge/pull/196) · [PR #197](https://github.com/try2love/codex-mobile-bridge/pull/197) · [PR #198](https://github.com/try2love/codex-mobile-bridge/pull/198)
- **手机外观与文件阅读。** 修复 Android 深色模式通知面板，按已核验电脑绑定共享外观设置，并改善文件地址栏长路径阅读。[#176](https://github.com/try2love/codex-mobile-bridge/issues/176)

### 安装与兼容性

桌面与 Android 版本 **2.2.2-preview.1**；Android/iOS build **61**，iOS marketing version **2.2.2**。这是预发布版本，不替换稳定版 latest。

**Android：** 发布的 **Bridge** 使用与 v2.2.1、v2.2.1-preview.1 **Bridge Preview** 相同的独立应用标识，可覆盖升级并保留该 App 的连接和草稿。旧版 v2.2.0 App 与新版独立安装，不能直接覆盖：先安装新版、重新添加电脑并确认连接正常，保留旧版中需要的草稿后再卸载旧版；旧绑定和草稿不会自动迁移。

更新网关后刷新网页；Android 原生通知外观等改进需要更新手机 App。iOS 源码和未签名 IPA 仍需自行签名。原生功能以当前接入能力为准，无法核验的关键状态不会被视为空闲；结果不明的写操作不会自动重放。本次对 #186 的处理涵盖 Claude 响应和 ZCode 状态读取，不表示已解决其中所有握手兼容问题。

### 贡献

感谢 [@windowmmk](https://github.com/windowmmk) 在 PR #173、#178、#179、#180 和 #189–#198 中贡献 Antigravity 原生指令、模型强度、停止、分屏与多客户端稳定性修复，并提交相关问题报告。原作者提交完整保留，整合与后续修正单独提交。

---

### English · Long-chat reading, Antigravity controls and reliability

**Preview release.** This update improves opening and reading long chats, adds native Antigravity controls, and handles more client and background-service failures.

### Features and improvements

- **Load long chats on demand.** Conversation text and execution details use separate pages. Fold reasoning, tool calls and completed tasks, then load process details when expanded. Reuse recent-history caches scoped to verified gateways and chats, preserving reading positions and historical image references while new messages arrive or process groups expand.
- **Native Antigravity commands and modes.** Use native `/` commands, multiple Skills, `/compact`, and verified plan/goal capabilities. Refresh commands for the current model and account; keep structured operations out of text-only busy queues. [PR #173](https://github.com/try2love/codex-mobile-bridge/pull/173)
- **Separate model and thinking effort.** Group identifiable Antigravity variants while retaining native model IDs and selected effort. Models that cannot be grouped reliably remain separate. [PR #180](https://github.com/try2love/codex-mobile-bridge/pull/180)
- **Direct stop and split controls.** Stop the native Antigravity task tree, including while a send is still pending for the current chat. Open a right-hand file/tool pane directly from a wide-screen chat and refresh image thumbnails in split views. [PR #179](https://github.com/try2love/codex-mobile-bridge/pull/179) · [PR #178](https://github.com/try2love/codex-mobile-bridge/pull/178)

### Fixes

- **Client updates and sign-in:** improve installation discovery, native process ownership and Codex startup recovery, and fix SSH model-catalog reads; fix ZCode official-remote OAuth popups and system-browser authorization. [#174](https://github.com/try2love/codex-mobile-bridge/issues/174)
- **Catalogs and native responses:** fix Claude context-usage extraction, nullable Codex catalogs, unknown ZCode states and Claude/ZCode question validation; improve DeepSeek transport and malformed-response errors. Retain valid model caches and restrict controls when Fast policy, account identity or task state is unverified. [#186](https://github.com/try2love/codex-mobile-bridge/issues/186) · [#187](https://github.com/try2love/codex-mobile-bridge/issues/187) · [PR #189](https://github.com/try2love/codex-mobile-bridge/pull/189) · [PR #190](https://github.com/try2love/codex-mobile-bridge/pull/190) · [PR #191](https://github.com/try2love/codex-mobile-bridge/pull/191) · [PR #192](https://github.com/try2love/codex-mobile-bridge/pull/192) · [PR #193](https://github.com/try2love/codex-mobile-bridge/pull/193)
- **Notifications, recovery and startup:** corrupt rebuildable notification state no longer blocks startup or kills notification workers; stale temporary files no longer repeatedly block configuration saves. Isolate session-maintenance errors and improve corrupt Antigravity observation databases, WebSocket control/continuation frames, saved data-directory handling and startup errors. Report unavailable saved data directories instead of silently using an empty location. [#184](https://github.com/try2love/codex-mobile-bridge/issues/184) · [#188](https://github.com/try2love/codex-mobile-bridge/issues/188) · [PR #194](https://github.com/try2love/codex-mobile-bridge/pull/194) · [PR #195](https://github.com/try2love/codex-mobile-bridge/pull/195) · [PR #196](https://github.com/try2love/codex-mobile-bridge/pull/196) · [PR #197](https://github.com/try2love/codex-mobile-bridge/pull/197) · [PR #198](https://github.com/try2love/codex-mobile-bridge/pull/198)
- **Mobile appearance and file reading:** fix Android notification panels in dark mode, share appearance across verified routes to the same computer, and improve long file-address reading. [#176](https://github.com/try2love/codex-mobile-bridge/issues/176)

### Installation and compatibility

Desktop/Android version **2.2.2-preview.1**; Android/iOS build **61**, iOS marketing version **2.2.2**. This prerelease does not replace the stable latest release.

**Android:** the published **Bridge** app retains the separate identity used by v2.2.1 and v2.2.1-preview.1 **Bridge Preview**, allowing in-place upgrades with that app’s connections and drafts retained. The old v2.2.0 app installs separately and cannot be replaced in place. Install Bridge, add your computers and verify connections first; preserve needed old drafts before uninstalling the old app. Old bindings and drafts do not migrate automatically.

Refresh browser pages after updating the gateway; update the mobile app for native changes such as Android notification appearance. iOS sources and the unsigned IPA require your own signing. Native features depend on the current connection’s capabilities; unverified critical state is not treated as idle, and uncertain writes are not replayed automatically. The #186 changes cover Claude responses and ZCode state reads, not every handshake-compatibility issue in that report.

### Contributions

Thanks to [@windowmmk](https://github.com/windowmmk) for native Antigravity commands, model/effort selection, stopping, split views and client reliability fixes in PRs #173, #178, #179, #180 and #189–#198, and for the related issue reports. Original commits are preserved; integration and follow-up corrections are separate.

---

## v2.2.1 · Antigravity 接入、交互图表与原生会话兼容性改进

**建议更新以适配最新版 Codex APP 原生连接。**

v2.2.1 新增 Antigravity 接入与聊天内交互图表，完善 CLI 连接管理、模型缓存和文件浏览，并修复新版 Codex 连接、长会话读取及手机连接恢复中的问题。

### 新增与改进

- **Antigravity 远程工作台。** 在手机和 Web 查看 App、IDE、CLI 的本机历史，通过受支持的原生连接继续聊天、新建项目聊天、切换模型、发送附件和处理审批。补充原生问题与等待交互、子任务管理、历史图片预览及添加到草稿；展示原生服务实际提供的模型额度与上下文用量。受支持的默认本机配置可保存账号副本，并在核验空闲后切换。[PR #150](https://github.com/try2love/codex-mobile-bridge/pull/150) · [PR #170](https://github.com/try2love/codex-mobile-bridge/pull/170)
- **聊天内交互图表。** Codex 回复中的 visualize 内容可直接展示，支持滑块、按钮、主题适配与全屏查看；重新打开聊天时恢复图表已保存的交互状态。图表追问可放入输入框，编辑后由用户发送。[#166](https://github.com/try2love/codex-mobile-bridge/issues/166) · [PR #167](https://github.com/try2love/codex-mobile-bridge/pull/167)
- **CLI 连接与网络管理。** 按 Agent、运行环境和配置查看连接，支持单条或配置范围释放，并展示共享服务操作的影响范围。增加受支持本机接入的账号、代理变化核验及网络恢复入口；任务、审批或发送结果不明时保留核对流程。[#122](https://github.com/try2love/codex-mobile-bridge/issues/122)
- **侧边聊天与宽屏阅读。** 保留原生侧聊的父子关联，提供明确的临时侧聊入口，复用输入、附件、模型和审批界面。宽屏可收起聊天列表，为当前会话腾出更多阅读空间。[#149](https://github.com/try2love/codex-mobile-bridge/issues/149)
- **文件浏览与聊天操作。** 支持经授权的宿主机目录、完整路径导航和返回项目文件夹，聊天文件链接可定位到目标。增加 `/` 命令入口、可选的新建聊天名称、原生交互时间及授权音视频附件播放，精简提醒入口。[#160](https://github.com/try2love/codex-mobile-bridge/issues/160) · [#154](https://github.com/try2love/codex-mobile-bridge/issues/154) · [#161](https://github.com/try2love/codex-mobile-bridge/issues/161) · [#148](https://github.com/try2love/codex-mobile-bridge/issues/148) · [#158](https://github.com/try2love/codex-mobile-bridge/issues/158) · [#141](https://github.com/try2love/codex-mobile-bridge/issues/141)
- **网络与桌面体验。** 自有服务器＋SSH 入口支持自定义 HTTPS 端口；macOS 菜单栏使用单色图标。[#145](https://github.com/try2love/codex-mobile-bridge/issues/145) · [PR #146](https://github.com/try2love/codex-mobile-bridge/pull/146) · [#156](https://github.com/try2love/codex-mobile-bridge/issues/156) · [PR #157](https://github.com/try2love/codex-mobile-bridge/pull/157)

- **WSL 状态与启动入口。** 区分发行版停止与状态暂未确认，避免查询失败时误报停止；Codex 和 Claude 的网关及直连应用管理列表提供“启动并连接 WSL”，并修复 WSL Claude 的“查看聊天”跳转失败。

### 修复与优化

- **恢复新版 Codex 会话连接。** 适配桌面端 v13 同步协议，并对结构兼容的后续版本进行校验后继续同步。无法识别关键任务或审批结构时，保留历史与草稿，暂停控制并提示升级。[#168](https://github.com/try2love/codex-mobile-bridge/issues/168) · [PR #169](https://github.com/try2love/codex-mobile-bridge/pull/169)
- **修复 Antigravity 运行一段时间后被误判离线。** 日志较大时同时读取头尾端口信息，并限制日志读取量，继续核验端口和目标进程的归属。[PR #171](https://github.com/try2love/codex-mobile-bridge/pull/171)
- **改善长会话读取。** 限制 Antigravity 单个超长回合进入历史页的数据量；避免 Claude 已持久化的流式历史挤入最近消息页，并保留页外完成状态的关联信息。
- **模型列表更稳定。** 复用当前账号与接入的模型缓存；列表获取失败时保留明确的手动模型选择与草稿。区分账号变化和临时获取失败，避免错误清空选项或跨账号复用旧列表。
- **改善连接恢复与应用启动。** 修复 Windows 商店版 Codex 启动和就绪判断、Claude 初始化失败后的重试状态及部分原生运行时兼容问题；改善 DSH 连接器恢复与 ZCode 窗口识别。[#153](https://github.com/try2love/codex-mobile-bridge/issues/153)
- **修复手机连接与导航。** 改善 iOS 进入电脑、后台恢复和连接页安全区域；Android 在信道探测过程中可返回电脑列表，完善 Cookie 迁移和网关身份保留。[#159](https://github.com/try2love/codex-mobile-bridge/issues/159)
- **改善更新与界面细节。** macOS 更新后通过系统启动机制重新打开 App，改善辅助功能授权身份衔接；Windows 下载更新前先检查应用占用。修复登录状态提示未完整随中英文切换的问题。

### 使用说明

**Android 安装说明：** 新版 **Bridge** 与旧版 v2.2.0 App 独立安装，不能直接覆盖旧版。请先安装新版、重新添加电脑并确认连接正常，保留好旧版中需要的草稿后，再卸载旧版。旧版绑定和草稿不会自动迁移。已安装 v2.2.1-preview.1 独立 **Bridge Preview** 的用户可直接覆盖升级，保留该预览 App 的连接和草稿。

手机原生导航、交互图表与连接恢复改进需要同步更新对应手机 App。iOS 源码和未签名 IPA 仍需自行签名安装。

Antigravity 账号切换、独立客户端及 WSL 相关能力以当前平台和接入支持为准。临时侧聊仅适用于受支持的本机桌面入口，不写入原生历史，网关重启后不会恢复。项目外文件浏览为只读；发送、审批及切换结果不明时，不自动重放操作。

### 贡献

感谢 [@windowmmk](https://github.com/windowmmk) 在 [PR #150](https://github.com/try2love/codex-mobile-bridge/pull/150)、[PR #170](https://github.com/try2love/codex-mobile-bridge/pull/170) 和 [PR #171](https://github.com/try2love/codex-mobile-bridge/pull/171) 中贡献 Antigravity 接入、账号管理、原生交互与日志发现修复；感谢 [@heiqiu47](https://github.com/heiqiu47) 在 [PR #146](https://github.com/try2love/codex-mobile-bridge/pull/146)、[PR #157](https://github.com/try2love/codex-mobile-bridge/pull/157)、[PR #167](https://github.com/try2love/codex-mobile-bridge/pull/167) 和 [PR #169](https://github.com/try2love/codex-mobile-bridge/pull/169) 中贡献自定义 HTTPS 端口、菜单栏图标、交互图表和 Codex 协议兼容改进。

---

## English · Antigravity, interactive charts and native session compatibility

**Updating is recommended for native connections to the latest Codex App.**

v2.2.1 adds Antigravity integration and interactive charts in chats, improves CLI connection management, model caching and file browsing, and fixes newer Codex connections, long-history reads and mobile recovery.

### Features and improvements

- **Antigravity workbench:** browse local App, IDE and CLI history and use supported native connections for chats, project creation, models, attachments and approvals. Handle native questions and waiting interactions, manage child tasks, preview historical images and add them to drafts. Display model quotas and context usage supplied by the native service. Supported default local profiles can save account snapshots and switch after idle-state checks. [PR #150](https://github.com/try2love/codex-mobile-bridge/pull/150) · [PR #170](https://github.com/try2love/codex-mobile-bridge/pull/170)
- **Interactive charts:** render Codex visualize content with controls, themes and full-screen viewing. Restore saved widget state when reopening a chat; place chart follow-up prompts in the composer for review and manual sending. [#166](https://github.com/try2love/codex-mobile-bridge/issues/166) · [PR #167](https://github.com/try2love/codex-mobile-bridge/pull/167)
- **CLI management:** group connections by agent, runtime and profile, release individual or profile-scoped connections, and preview shared-service impact. Check supported local account and proxy changes and recover network access while retaining task, approval and uncertain-send checks. [#122](https://github.com/try2love/codex-mobile-bridge/issues/122)
- **Side chats and wide layouts:** preserve native parent-child relationships, provide explicit temporary side chats with shared controls, and collapse the chat list without leaving the conversation. [#149](https://github.com/try2love/codex-mobile-bridge/issues/149)
- **Files and chat controls:** browse authorized host directories, navigate by full path, return to the project, and locate linked files. Add a `/` command menu, optional new-chat names, native interaction timestamps, authorized media playback and simpler reminders. [#160](https://github.com/try2love/codex-mobile-bridge/issues/160) · [#154](https://github.com/try2love/codex-mobile-bridge/issues/154) · [#161](https://github.com/try2love/codex-mobile-bridge/issues/161) · [#148](https://github.com/try2love/codex-mobile-bridge/issues/148) · [#158](https://github.com/try2love/codex-mobile-bridge/issues/158) · [#141](https://github.com/try2love/codex-mobile-bridge/issues/141)
- **Desktop and network:** custom HTTPS ports for SSH server entries and a monochrome macOS menu-bar icon. [#145](https://github.com/try2love/codex-mobile-bridge/issues/145) · [PR #146](https://github.com/try2love/codex-mobile-bridge/pull/146) · [#156](https://github.com/try2love/codex-mobile-bridge/issues/156) · [PR #157](https://github.com/try2love/codex-mobile-bridge/pull/157)

- **WSL status and startup:** distinguish stopped distributions from unavailable status queries, and expose Start and connect WSL in gateway and direct-connection management lists for Codex and Claude, and fix navigation from WSL Claude entries to their chat list.

### Fixes

- Restore Codex Desktop v13 synchronization and validate structurally compatible later versions. Preserve history and drafts while pausing controls when critical task or approval state cannot be understood. [#168](https://github.com/try2love/codex-mobile-bridge/issues/168) · [PR #169](https://github.com/try2love/codex-mobile-bridge/pull/169)
- Preserve Antigravity port discovery in large logs with bounded head-and-tail reads and process ownership checks. [PR #171](https://github.com/try2love/codex-mobile-bridge/pull/171)
- Bound long Antigravity turns in history pages. Keep persisted Claude stream history out of recent pages while preserving completion anchors outside the page.
- Reuse account-scoped model caches, retain explicit manual choices and drafts during catalog failures, and distinguish account changes from temporary discovery errors.
- Improve Windows Store Codex startup, Claude initialization retries, native runtime compatibility, DSH connector recovery and ZCode window matching. [#153](https://github.com/try2love/codex-mobile-bridge/issues/153)
- Improve iOS entry, foreground recovery and safe areas. Allow Android users to return to the computer list during connection probing, and improve cookie migration and gateway identity preservation. [#159](https://github.com/try2love/codex-mobile-bridge/issues/159)
- Relaunch macOS updates through the system launcher to improve accessibility identity continuity. Check Windows update blockers before downloading, and refresh dynamic login messages when changing languages.

### Notes

**Android installation:** The new **Bridge** app installs alongside the old v2.2.0 app and cannot replace it in place. Install Bridge, add your computers and verify the connections first. Preserve any drafts you need from the old app before uninstalling it; old bindings and drafts do not migrate automatically. Users of the separate v2.2.1-preview.1 **Bridge Preview** app can upgrade in place and retain that preview app’s connections and drafts.

Update the mobile app for native chart navigation and connection recovery improvements. iOS source and unsigned IPA packages require your own signing.

Antigravity account switching, independent profiles and WSL features depend on platform and integration support. Temporary side chats are limited to supported local desktop integrations, do not enter native history and do not survive gateway restart. Browsing outside the project remains read-only. Unknown sends, approvals and switches are not automatically replayed.

Thanks to [@windowmmk](https://github.com/windowmmk) for Antigravity contributions in [#150](https://github.com/try2love/codex-mobile-bridge/pull/150), [#170](https://github.com/try2love/codex-mobile-bridge/pull/170) and [#171](https://github.com/try2love/codex-mobile-bridge/pull/171); and [@heiqiu47](https://github.com/heiqiu47) for HTTPS ports, the menu-bar icon, interactive charts and Codex compatibility in [#146](https://github.com/try2love/codex-mobile-bridge/pull/146), [#157](https://github.com/try2love/codex-mobile-bridge/pull/157), [#167](https://github.com/try2love/codex-mobile-bridge/pull/167) and [#169](https://github.com/try2love/codex-mobile-bridge/pull/169).


---

## v2.2.1-preview.1 · Antigravity 接入、CLI 连接管理与会话体验改进

本次预览版新增 Antigravity 接入，重点完善 CLI 连接释放与恢复、侧边聊天和文件浏览，并修复 Windows 客户端启动、手机连接恢复及模型列表读取中的问题。

### 新增与改进

- **Antigravity 接入。** 在手机和 Web 查看 Antigravity App、IDE、CLI 的本机历史，使用受支持的原生连接继续聊天、新建项目聊天、切换模型、发送附件和处理审批。增加按来源展示的账号信息，以及受支持默认本机 Google 登录的账号副本管理。[PR #150](https://github.com/try2love/codex-mobile-bridge/pull/150)
- **CLI 连接管理更清晰。** 按当前 Agent、本机／SSH／WSL 和配置分组，支持单条或配置范围释放。共享服务操作前展示实际影响范围，区分等待任务结束、明确强制释放和结果待核验；改善释放后接回原会话的流程。[#122](https://github.com/try2love/codex-mobile-bridge/issues/122)
- **CLI 账号与网络恢复。** 在受支持的本机接入中核验原生账号和代理变化，增加网络恢复入口；需要重建服务时先检查任务与审批，保留未发送内容。SSH 和 WSL 继续使用各自的账号、目录和运行环境。
- **原生与临时侧聊。** 原生侧聊继续保留在父会话工作台中；恢复明确的临时侧聊入口，复用常规聊天的输入、附件、模型和审批界面。修复子标签错位及 Windows 原生侧聊的运行时连接问题。[#149](https://github.com/try2love/codex-mobile-bridge/issues/149)
- **更完整的文件浏览。** 文件页支持经权限校验的宿主机目录、完整路径导航和“返回项目文件夹”；聊天中的文件链接可以定位到对应文件。项目外浏览为只读，上传和发送引用仍遵循原项目范围。[#160](https://github.com/try2love/codex-mobile-bridge/issues/160)
- **共享聊天操作。** 输入框增加 `/` 命令入口，复用当前接入支持的操作；新建聊天名称改为可选，留空时保留原生自动命名行为。[#154](https://github.com/try2love/codex-mobile-bridge/issues/154) · [#161](https://github.com/try2love/codex-mobile-bridge/issues/161)
- **消息展示与通知。** 展示可读取的原生交互日期和时间，支持授权音视频附件播放，精简会话提醒入口并保留独立通知控制。[#148](https://github.com/try2love/codex-mobile-bridge/issues/148) · [#158](https://github.com/try2love/codex-mobile-bridge/issues/158) · [#141](https://github.com/try2love/codex-mobile-bridge/issues/141)
- **连接与桌面体验。** 自有服务器＋SSH 入口支持自定义 HTTPS 端口；macOS 菜单栏采用单色图标。[#145](https://github.com/try2love/codex-mobile-bridge/issues/145) · [PR #146](https://github.com/try2love/codex-mobile-bridge/pull/146) · [#156](https://github.com/try2love/codex-mobile-bridge/issues/156) · [PR #157](https://github.com/try2love/codex-mobile-bridge/pull/157)

### 修复与优化

- 修复 Windows 商店版 Codex 的启动身份、共享运行环境和就绪判断，改善初始化及冷启动恢复。
- 改善 Windows Claude、Codex 正常退出时的窗口行为；修复 ZCode 本地连接的窗口路径匹配问题。[#153](https://github.com/try2love/codex-mobile-bridge/issues/153)
- 改善 DSH 缺失连接器的确认修复及旧连接器兼容，连接器异常时仍可独立核验应用退出。
- 修复 iOS 进入电脑时长时间停留在连接页、后台中断后不能继续，以及连接页“更多”按钮的安全区域问题；完善 Android Cookie 迁移和网关身份保留。[#159](https://github.com/try2love/codex-mobile-bridge/issues/159)
- 修复项目目录或历史文件缺失时模型列表不可用的问题；改善独立 CLI 发现、WSL 首次扫描与显式启动。
- 部分主机读取失败时保留已成功加载的聊天列表，并提供对应错误与重试入口；改善文件页连续返回和迟到响应处理。
- Windows 更新前先检查影响安装的应用占用，减少下载完成后才发现无法更新的情况。

### 使用范围与升级

这是预览版本，欢迎反馈连接恢复、CLI 释放、侧边聊天和 Antigravity 接入的实际体验。桌面和 iOS 覆盖安装时保持原应用标识、签名和数据目录，不要先卸载。Android 本次提供独立的 **Bridge Preview**，与原 App 并存；请保留原 App，并在预览 App 中重新添加电脑连接，原绑定和草稿不会自动迁移。手机原生连接恢复等改动需要更新对应手机 App。

Antigravity、独立配置及 WSL 相关能力仍以当前接入实际支持为准。临时侧聊仅适用于受支持的本机桌面入口，不写入原生历史，网关重启后不会恢复；关闭标签与结束临时会话是不同操作。恢复和释放结果不明时，不自动重发消息或重放操作。iOS 源码与未签名 IPA 仍需自行签名安装。

### 贡献


感谢 [@windowmmk](https://github.com/windowmmk) 在 [PR #150](https://github.com/try2love/codex-mobile-bridge/pull/150) 中提供的 Antigravity 接入基础，以及 [@heiqiu47](https://github.com/heiqiu47) 在 [PR #146](https://github.com/try2love/codex-mobile-bridge/pull/146) 和 [PR #157](https://github.com/try2love/codex-mobile-bridge/pull/157) 中贡献的自定义 HTTPS 端口与 macOS 菜单栏图标改进。

---

### English · Antigravity, CLI connection management and chat improvements

This preview adds Antigravity integration and improves CLI handoff and recovery, side chats, file browsing, Windows startup and mobile connection recovery.

- **Antigravity:** browse local App, IDE and CLI history and use supported native connections for chat continuation, project chats, model selection, attachments and approvals. View source-specific account information and manage snapshots for supported default local Google sign-ins. [PR #150](https://github.com/try2love/codex-mobile-bridge/pull/150)
- **CLI management:** group connections by agent, local/SSH/WSL runtime and verified configuration. Preview the impact of shared-service operations, wait for active work, explicitly force supported releases, and distinguish uncertain results from completed handoffs. [#122](https://github.com/try2love/codex-mobile-bridge/issues/122)
- **Account and network recovery:** check native account and proxy changes for supported local CLI connections. Preserve unsent input while checking tasks and approvals before service recovery. SSH and WSL retain their own accounts and environments.
- **Side chats:** keep native side chats in the parent workbench and restore an explicit temporary side-chat option using shared chat controls. Fix attached-tab layout and Windows native side-chat runtime connections. [#149](https://github.com/try2love/codex-mobile-bridge/issues/149)
- **Files:** browse authorized host directories, navigate by full path, return to the chat project and locate files referenced in messages. Browsing outside the project remains read-only; uploads and send-time references retain project boundaries. [#160](https://github.com/try2love/codex-mobile-bridge/issues/160)
- **Chat controls:** add a shared `/` command menu, optional names for new chats, available native message dates and times, authorized audio/video playback, and simpler notification controls. [#154](https://github.com/try2love/codex-mobile-bridge/issues/154) · [#161](https://github.com/try2love/codex-mobile-bridge/issues/161) · [#148](https://github.com/try2love/codex-mobile-bridge/issues/148) · [#158](https://github.com/try2love/codex-mobile-bridge/issues/158) · [#141](https://github.com/try2love/codex-mobile-bridge/issues/141)
- **Network and desktop:** support custom HTTPS ports for SSH server entries and a monochrome macOS menu-bar icon. [#145](https://github.com/try2love/codex-mobile-bridge/issues/145) · [PR #146](https://github.com/try2love/codex-mobile-bridge/pull/146) · [#156](https://github.com/try2love/codex-mobile-bridge/issues/156) · [PR #157](https://github.com/try2love/codex-mobile-bridge/pull/157)
- **Fixes:** improve Windows Store Codex launch identity and readiness, quiet native exits, ZCode window matching, DSH connector recovery, iOS entry deadlines and foreground recovery, Android cookie migration, model catalogs without saved history, and partial chat-list refreshes. Check Windows update blockers before downloading. [#153](https://github.com/try2love/codex-mobile-bridge/issues/153) · [#159](https://github.com/try2love/codex-mobile-bridge/issues/159)

For desktop and iOS upgrades, retain the existing identity, signature and data directory; do not uninstall first. Android is supplied as a separate **Bridge Preview** app that coexists with the original app. Keep the original app and add your computer connections to Preview; existing bindings and drafts are not migrated automatically. Update the corresponding mobile app for native connection changes. Antigravity, independent profiles and WSL capabilities depend on the selected native integration. Temporary side chats are limited to supported local desktop entry points, do not enter native history and do not survive gateway restart. Closing a tab does not end a temporary chat. Unknown writes are not automatically replayed. iOS source and unsigned IPA packages require your own signing.


Thanks to [@windowmmk](https://github.com/windowmmk) for the Antigravity foundation in [PR #150](https://github.com/try2love/codex-mobile-bridge/pull/150), and [@heiqiu47](https://github.com/heiqiu47) for [PR #146](https://github.com/try2love/codex-mobile-bridge/pull/146) and [PR #157](https://github.com/try2love/codex-mobile-bridge/pull/157).

---

## v2.2.0 · ZCode 接入、多信道连接与原生会话管理

v2.2.0 将 ZCode 加入远程工作台，完善手机多信道切换、原生侧边聊天和账号模型管理，并改善连接恢复、通知与后台资源占用。

## 新增与改进

- **ZCode 远程工作台。** 在手机和 Web 浏览已保存的历史，继续原生聊天，发送附件、回答问题与处理审批；支持新建项目聊天、模型与思考强度、Skill、分支和原生改名。提供本地连接及官方远控接入，具体方式以平台和安装包支持为准。保存自定义 API，查看并手动刷新官方账号按模型提供的额度。[#107](https://github.com/try2love/codex-mobile-bridge/issues/107) · [#116](https://github.com/try2love/codex-mobile-bridge/issues/116) · [#124](https://github.com/try2love/codex-mobile-bridge/issues/124) · [#128](https://github.com/try2love/codex-mobile-bridge/issues/128) · [#129](https://github.com/try2love/codex-mobile-bridge/issues/129)
- **一台电脑，多种连接入口。** 将同一网关的局域网、固定 HTTPS 和临时 HTTPS 整合到一张电脑卡片，支持延迟查看、手动选择与自动切换。改善重新登录后的可信信道恢复，减少可用地址被误判不可达的情况；换线保留聊天、草稿和阅读位置。[#125](https://github.com/try2love/codex-mobile-bridge/issues/125)
- **原生侧边聊天归回主会话。** 根据 Codex 原生父子关系显示已有侧边聊天，在主会话中以子标签打开，复用常规聊天操作。关闭标签不再等同于删除原生聊天；无法关联到可访问父会话的条目仍保留可访问入口。[#137](https://github.com/try2love/codex-mobile-bridge/issues/137)
- **Codex 永久删除。** 在支持的本机 Codex 会话中增加永久删除入口，执行前确认主会话及附属聊天范围，核验任务和未确认操作；结果不明时保留核对入口，不自动重复删除。macOS 默认 Codex 可显式初始化共享原生运行时，以支持原 App 持有会话时的创建和数据删除。[#138](https://github.com/try2love/codex-mobile-bridge/issues/138)
- **新建聊天前选择模型。** Codex、Claude、DSH、ZCode 共用模型与思考强度选择，创建后保留选择。新建入口、账号管理与聊天设置复用同一接入的模型缓存，按电脑、账号和配置隔离。[#131](https://github.com/try2love/codex-mobile-bridge/issues/131)
- **独立客户端与 CLI 管理。** 可登记独立 Codex 配置及 VS Code 扩展环境，实验性支持独立 Claude、DSH 桌面配置。增加本网关持有的 CLI 连接管理，支持等待任务结束后释放，保留原会话与历史。[#106](https://github.com/try2love/codex-mobile-bridge/issues/106) · [#122](https://github.com/try2love/codex-mobile-bridge/issues/122)
- **长会话与问题卡片。** 在受支持接入中查看上下文、手动压缩和管理后台任务；Codex 异步问题支持逐题跳过，其他问题的未提交内容保留。跳过状态在 Bridge 手机和 Web 间共享。[#118](https://github.com/try2love/codex-mobile-bridge/issues/118) · [#119](https://github.com/try2love/codex-mobile-bridge/issues/119) · [#121](https://github.com/try2love/codex-mobile-bridge/issues/121)
- **手机通知与远控入口。** Android 按事件保留通知，同一聊天的待确认与完成提醒不再互相覆盖；重复事件继续去重。增加按电脑配置的 UU 远程入口，可调用已安装的 UU 客户端，实际能力取决于系统及 UU 支持。[#113](https://github.com/try2love/codex-mobile-bridge/issues/113)

## 修复与优化

- 修复第三方 Codex 接入只返回思考正文时无法展示的问题；支持含中文等正常 Unicode 字符的供应商模型 ID。[#110](https://github.com/try2love/codex-mobile-bridge/issues/110) · [PR #130](https://github.com/try2love/codex-mobile-bridge/pull/130) · [PR #139](https://github.com/try2love/codex-mobile-bridge/pull/139)
- 修复 Tailscale 遗留入口无法正确接管、规则丢失后不能恢复的问题。核验入口归属后恢复，稳定时降低检测频率，异常时退避重试，不覆盖其他服务的配置。[PR #135](https://github.com/try2love/codex-mobile-bridge/pull/135)
- 改善 Claude 初始化、Windows 商店版识别、DSH 连接器升级与跨客户端原生改名；修复 Codex 原连接被替换后的恢复。[#120](https://github.com/try2love/codex-mobile-bridge/issues/120) · [#127](https://github.com/try2love/codex-mobile-bridge/issues/127)
- 保留长段思考及工具输出的阅读位置，改善首次复制和图片保存；修复手机冷启动样式加载及四客户端导航布局。[#112](https://github.com/try2love/codex-mobile-bridge/issues/112) · [#114](https://github.com/try2love/codex-mobile-bridge/issues/114) · [#115](https://github.com/try2love/codex-mobile-bridge/issues/115)
- 停用未启用客户端的后台观察，按需启动可选服务，复用已核验状态与模型缓存；隐藏或收起二维码后停止无意义的配对刷新，减少空闲开销。

## 使用范围与升级

覆盖安装对应平台 App，无需先卸载。保留原应用标识、签名身份及数据目录，以继续使用账号、配置、手机绑定和草稿。完整使用手机信道、通知和原生菜单改进，需同步更新手机 App；iOS 源码与未签名 IPA 仍需自行签名安装。

独立客户端配置和 WSL 账号管理仍为实验性。原生操作取决于客户端版本及接入能力：共享 Codex 运行时当前仅在 macOS 默认配置开放；永久删除不保证同步关闭原 App 已打开的标签；逐题跳过不代表原生 Codex App 的局部跳过状态双向同步；Codex CLI 释放仍可能受上游延迟卸载限制。

macOS、Windows 和 Linux 正式包提供 ZCode 本地连接；macOS 本地启动器随安装包提供，无需开启 TCP 调试端口。也可使用已配置的官方远控方式。

## 贡献

感谢 [@tiancai123123](https://github.com/tiancai123123) 的第三方思考内容修复（PR #130）、[@laozuzhen](https://github.com/laozuzhen) 的 Tailscale 恢复方案（PR #135），以及 [@qybgh](https://github.com/qybgh) 的 Unicode 模型 ID 支持（PR #139）。感谢所有预览版体验者提供连接、模型、会话管理与跨平台反馈。

---

### English · ZCode, connection recovery and native conversation management

v2.2.0 adds ZCode to the remote workspace and improves mobile channel switching, native side chats, model selection and background resource usage.

- **ZCode workspace:** browse saved history, continue native chats, send attachments, answer questions and handle approvals. Create project chats, select models and reasoning levels, use Skills, fork and rename chats. Production packages on macOS, Windows and Linux include local connections; configured official remote access remains available. macOS ships a verified local launcher without requiring a TCP debugging port. [#107](https://github.com/try2love/codex-mobile-bridge/issues/107) · [#116](https://github.com/try2love/codex-mobile-bridge/issues/116) · [#124](https://github.com/try2love/codex-mobile-bridge/issues/124) · [#128](https://github.com/try2love/codex-mobile-bridge/issues/128) · [#129](https://github.com/try2love/codex-mobile-bridge/issues/129)
- **Multiple routes, one computer:** combine LAN, fixed HTTPS and temporary HTTPS entries, inspect latency, select a route or recover automatically. Renew trusted routes after login and preserve drafts and reading position when switching. [#125](https://github.com/try2love/codex-mobile-bridge/issues/125)
- **Native side chats and deletion:** show Codex side chats under their parent, with shared chat controls. Closing a tab preserves the native chat. Supported local Codex sessions offer explicit permanent deletion with scope confirmation and pending-operation checks. Unknown outcomes are not automatically replayed. [#137](https://github.com/try2love/codex-mobile-bridge/issues/137) · [#138](https://github.com/try2love/codex-mobile-bridge/issues/138)
- **Models and independent clients:** choose a model before creating a chat and reuse catalogs scoped to the computer, account and configuration. Manage supported independent client profiles and release idle CLI connections owned by this gateway. [#106](https://github.com/try2love/codex-mobile-bridge/issues/106) · [#122](https://github.com/try2love/codex-mobile-bridge/issues/122) · [#131](https://github.com/try2love/codex-mobile-bridge/issues/131)
- **Questions and notifications:** skip individual Codex async questions without losing other answers. Android preserves separate notifications for separate events. Add a per-computer shortcut to an installed UU remote client. [#113](https://github.com/try2love/codex-mobile-bridge/issues/113) · [#118](https://github.com/try2love/codex-mobile-bridge/issues/118) · [#119](https://github.com/try2love/codex-mobile-bridge/issues/119) · [#121](https://github.com/try2love/codex-mobile-bridge/issues/121)
- **Fixes:** display reasoning-only responses from third-party Codex providers and accept Unicode model IDs; recover owned Tailscale routes with bounded retries; improve Claude initialization, Windows Store discovery, DSH connector upgrades, native renaming, copy/save actions and mobile cold starts. Reduce idle polling and reuse verified caches. [#110](https://github.com/try2love/codex-mobile-bridge/issues/110) · [#112](https://github.com/try2love/codex-mobile-bridge/issues/112) · [#114](https://github.com/try2love/codex-mobile-bridge/issues/114) · [#115](https://github.com/try2love/codex-mobile-bridge/issues/115) · [#120](https://github.com/try2love/codex-mobile-bridge/issues/120) · [#127](https://github.com/try2love/codex-mobile-bridge/issues/127)

Upgrade over the existing installation without uninstalling. Keep the same application identity, signing identity and data directory to retain accounts, settings, phone bindings and drafts. Update the mobile app for native route and notification changes. iOS source and unsigned IPA distributions still require your own signing.

Independent profiles and WSL account management remain experimental. Shared Codex runtime initialization currently applies only to the default macOS profile. Data deletion does not guarantee closing an already open native tab. Individual question skips synchronize between Bridge clients, not the native Codex app. CLI release may remain subject to upstream delayed unloading.

Thanks to [@tiancai123123](https://github.com/tiancai123123) for [PR #130](https://github.com/try2love/codex-mobile-bridge/pull/130), [@laozuzhen](https://github.com/laozuzhen) for [PR #135](https://github.com/try2love/codex-mobile-bridge/pull/135), and [@qybgh](https://github.com/qybgh) for [PR #139](https://github.com/try2love/codex-mobile-bridge/pull/139).

---

## v2.2.0-preview.3 · ZCode 双通道接入、新建模型选择与独立客户端配置

本次预览版继续完善 ZCode 接入、账号与模型管理，让新建聊天前的设置更明确，并修复会话改名、模型缓存和网关启动中的问题。

### 新增与优化

- **ZCode 支持本机连接与官方远控两种方式。** 在桌面网关完成官方账号登录和远控链接配置后，可在手机和 Web 的账号管理中选择已准备好的连接方式。官方模式可正常启动尚未运行的 ZCode，并接回原聊天；切换方式保留输入草稿、附件和阅读位置，不自动重发消息。首次配置增加分步引导，登录状态加密保存。原 TCP 兼容端口入口由这两种方式替代。[#107](https://github.com/try2love/codex-mobile-bridge/issues/107) · [#124](https://github.com/try2love/codex-mobile-bridge/issues/124) · [#128](https://github.com/try2love/codex-mobile-bridge/issues/128)
- **新建聊天时选择模型和思考强度。** Codex、Claude、DSH、ZCode 共用模型选择入口，覆盖支持的桌面、CLI、SSH 和 WSL 接入。Claude 和 ZCode 创建聊天时，首条消息直接使用所选模型；思考强度以当前接入实际支持的档位为准。[#131](https://github.com/try2love/codex-mobile-bridge/issues/131)
- **模型列表更充分地复用缓存。** 新建聊天、聊天设置和账号管理共享同一接入下已核验的模型目录；一处刷新后，其他入口同步更新。不同电脑、账号、项目和独立配置继续隔离，较晚返回的旧结果不会覆盖较新的目录，也不会改变其他聊天已选的模型。
- **账号配置界面统一，ZCode 可保存自定义 API。** 复用共同的地址、密钥和模型选择表单，支持在保存前读取上游提供的模型。ZCode 可保存原客户端支持的 Anthropic Messages、OpenAI Chat Completions 和 OpenAI Responses 接入；保存配置与实际应用分开，应用时保留现有任务检查。
- **ZCode 额度支持主动刷新。** 通过原客户端查询当前官方账号各模型的每日剩余额度，显示更新时间并复用缓存；查询失败保留同账号仍有效的旧值，同时说明未更新。额度查询不调用模型。[#129](https://github.com/try2love/codex-mobile-bridge/issues/129)
- **独立客户端配置，实验性开放。** 在已有 Codex 独立配置入口基础上，增加 Claude、DSH 的独立桌面配置，与默认接入并存。分别管理账号、会话、附件、草稿、模型缓存和通知，启动、重连及退出按当前实例执行。ZCode 可手动指定未被自动发现的安装位置，仍使用默认配置，不新增第二套独立 ZCode。

### 修复

- **会话改名同步到原客户端。** 完善 Claude Desktop、Claude Code CLI、DSH 和 ZCode 的原生改名与结果确认；不再把仅修改 Bridge 显示名称当作原 App 改名成功。未连接或原生版本不支持时给出明确提示。[#120](https://github.com/try2love/codex-mobile-bridge/issues/120)
- **第三方 Codex 思考内容能够显示。** 当兼容 Responses API 只返回思考正文、未返回摘要时，使用上游已提供的正文补充展示，并支持 CLI 思考增量；有摘要时仍优先显示摘要。[#110](https://github.com/try2love/codex-mobile-bridge/issues/110) · [PR #130](https://github.com/try2love/codex-mobile-bridge/pull/130)
- **可选登录恢复不再卡住整个网关。** 修复系统钥匙串未就绪时，ZCode 官方登录恢复阻塞主窗口的问题。未配置官方登录时不读取其钥匙串；已保存的登录在后台恢复，失败可单独重试。
- **补齐平台与升级兼容。** 改善 Linux ZCode AppImage 的发现和原安装位置识别；修复 macOS 中文路径下的进程识别，以及 Windows 打包参数过长导致的构建失败。修复 DSH 旧连接插件升级与可选服务读取问题，并完善独立 Claude 开启开发者模式、自行重启后的显式连接恢复。

感谢 [@tiancai123123](https://github.com/tiancai123123) 在 [PR #130](https://github.com/try2love/codex-mobile-bridge/pull/130) 中提供第三方 Codex 思考内容修复及 Windows、Android 验证。

---

### English · ZCode connection modes, model selection and independent client profiles

This preview improves ZCode connectivity and account management, adds model selection before starting a chat, and fixes native renaming, model cache reuse and gateway startup.

- **Choose local or official ZCode remote access.** Configure the official login and remote link in the desktop gateway, then choose a prepared connection mode in account management on mobile or the web. Official mode can start ZCode when it is closed and reconnect to the original chat. Switching modes keeps drafts, attachments and reading position without replaying messages. Setup guidance and encrypted login persistence are included. These two modes replace the previous TCP compatibility-port option. [#107](https://github.com/try2love/codex-mobile-bridge/issues/107) · [#124](https://github.com/try2love/codex-mobile-bridge/issues/124) · [#128](https://github.com/try2love/codex-mobile-bridge/issues/128)
- **Choose a model before creating a chat.** Codex, Claude, DSH and ZCode share a model picker across supported Desktop, CLI, SSH and WSL connections. Claude and ZCode use the selected model for the first message. Reasoning levels follow the capabilities of the selected connection. [#131](https://github.com/try2love/codex-mobile-bridge/issues/131)
- **Reuse model catalogs across screens.** Chat creation, conversation settings and account management share verified catalogs for the same connection. Refreshes propagate between screens while computers, accounts, projects and independent profiles stay separate. Late responses cannot replace newer catalogs or change another conversation's model selection.
- **Use a shared API account editor.** Reuse the endpoint, key and model-selection form, including upstream model discovery before saving. ZCode can save providers using its supported Anthropic Messages, OpenAI Chat Completions and OpenAI Responses protocols. Saving and applying remain separate operations, with existing task checks preserved.
- **Refresh official ZCode quotas.** Query the original client for the current account's per-model daily allowance, with timestamps and caching. A failed refresh preserves valid values for the same account and reports that they were not updated. Quota queries do not make model requests. [#129](https://github.com/try2love/codex-mobile-bridge/issues/129)
- **Try independent client profiles.** Experimental Claude and DSH Desktop profiles can coexist with the default connection, extending the existing independent Codex entry. Accounts, history, attachments, drafts, model catalogs, notifications and lifecycle operations are scoped to the selected instance. ZCode supports manually selecting an installation missed by discovery, but continues to use its default profile.

**Fixes**

- Native renames in Claude Desktop, supported Claude Code CLI connections, DSH and ZCode are verified against the original client. Changing a Bridge-only display alias is no longer reported as a successful native rename. [#120](https://github.com/try2love/codex-mobile-bridge/issues/120)
- Codex third-party Responses providers that return reasoning text without a summary can display that text, including CLI reasoning deltas. An available summary still takes precedence. [#110](https://github.com/try2love/codex-mobile-bridge/issues/110) · [PR #130](https://github.com/try2love/codex-mobile-bridge/pull/130)
- Optional ZCode login restoration no longer blocks the gateway window when the system keyring is unavailable. Unconfigured logins do not access the keyring; saved logins restore in the background and can be retried separately.
- Improved Linux ZCode AppImage discovery, macOS process identification under Unicode paths, Windows packaging with long resource argument lists, DSH connector upgrades and optional-service access, and explicit reconnection after an independent Claude instance relaunches to enable developer mode.

Thanks to [@tiancai123123](https://github.com/tiancai123123) for the reasoning-content fix and Windows/Android validation in [PR #130](https://github.com/try2love/codex-mobile-bridge/pull/130).

---

## v2.2.0-preview.2 · ZCode 历史、桌面接入与模型额度

**这次预览版把「看历史」和「操作桌面」分开了。** 手机和 Web 可以直接打开 ZCode 已保存的聊天；要继续发送或处理审批时，Bridge 再确认连接的是原来的桌面会话。

- **看历史不用切换桌面窗口。** 在 macOS、Windows 和 Linux 桌面网关上，可以直接读取已保存的 ZCode 聊天。如果 ZCode 只保留了列表条目，仍可打开空会话；原 App 已找不到的聊天不会取得发送权限。读取失败可以原地重试。打开聊天先看最新消息，向上翻阅时，后台刷新会保留阅读位置。[#128](https://github.com/try2love/codex-mobile-bridge/issues/128)
- **看清每条回复用的模型，也能找回附件。** 如果原记录提供了模型和思考强度，聊天会按回复显示当时的值。历史图片可以点缩略图看原图；来自当前项目、且来源可核实的附件可以点击文件名定位。原记录缺少信息时不会用当前模型或同名文件代替。
- **从手机管理 ZCode 或新建项目聊天。** 可以在网关、手机或 Web 启动 ZCode、正常退出，或只关闭远程接入，让电脑上的任务继续运行。Windows 支持从原生托盘正常退出。「第三方通知」可以直接从列表打开；原 App 的项目服务就绪后，即可新建项目聊天，不必先找一个可发送的旧会话。[#128](https://github.com/try2love/codex-mobile-bridge/issues/128)
- **弱网下接回原聊天。** 如果手机没有收到接续结果，恢复连接后会继续查询同一次请求，无需反复点启用，也不会重发聊天消息。接续期间不会反复加载整份历史。
- **按模型查看 ZCode 每日额度。** 账号页可分别显示 GLM-5.3、GLM-5.3-Flash 等模型的剩余额度及更新时间。数据来自 ZCode 官方账号已取得的记录；没有记录时不会估算，点击刷新也不会消耗模型额度。[#129](https://github.com/try2love/codex-mobile-bridge/issues/129)
- **继续 VS Code 里正在使用的 Codex 聊天。** 对于单独配置了 `CODEX_HOME` 的 VS Code 扩展，Bridge 优先把发送、审批和停止交给原来持有会话的扩展，减少电脑和手机争用同一聊天的问题。修复了 Windows 上同一目录因路径写法不同而未被识别的情况。可用操作取决于扩展版本。[#106](https://github.com/try2love/codex-mobile-bridge/issues/106)
- **连接与更新。** 会话连接重建失败后仍可重试；网关设置会指出尚未保存的字段。修复同一台电脑装有多份网关时，更新重启可能用错数据目录的问题。

**兼容范围：** Windows 和 Linux 桌面默认通过本机私有管道接入，不必开启 TCP 调试端口。网关按原进程身份和实际协议能力开放操作，不再只看版本号。已在 Windows x64 的 ZCode 3.17.1 和 Ubuntu 22.04 x64 已登录图形桌面验收。macOS 公开包普通启动即可看历史；要继续聊天，可在「应用管理」启用本机兼容端口。Mac Test 的锁屏无端口启动器不包含在公开包中。

**从 preview.1 更新：** macOS 和 Windows 网关可在「检查更新」中选择「更新并重启」；Android 可在 App 内检查更新、下载并确认安装。Linux 请覆盖安装对应架构的 DEB，或替换原 AppImage；iOS 可在 App 内检查更新并打开发布页，仍需使用与原安装一致的签名身份和应用标识覆盖安装。无需先卸载 preview.1。使用稳定版的用户不会收到此次预览更新。

---

### English · ZCode history, desktop access and model quotas

You can now open saved ZCode chats on mobile and the web without switching the desktop window. Before sending a message or handling an approval, Bridge verifies that it is connected to the original desktop session.

- **Read saved chats.** macOS, Windows and Linux desktop gateways read ZCode history locally. An indexed chat with no transcript opens as an empty conversation. A chat missing from the original app stays read-only. Failed reads can be retried in place. Chats open at the latest message and keep your place while you read older replies. [#128](https://github.com/try2love/codex-mobile-bridge/issues/128)
- **Inspect replies and attachments.** Replies show the model and reasoning effort recorded at the time, when available. Tap image thumbnails to see the original, or select a verified project attachment to locate its file.
- **Manage the desktop or start a project chat.** Start ZCode, quit normally (including via its native Windows tray), or turn off remote access while leaving local work running. Open third-party notifications from the list or start a project chat once ZCode’s project service is ready, without first opening a writable chat. [#128](https://github.com/try2love/codex-mobile-bridge/issues/128)
- **Resume over a slow connection.** If a phone misses the response, it can check the original request after reconnecting. It does not resend chat messages or repeatedly reload the full history.
- **See daily quota by model.** The account page shows the remaining allowance and update time for models such as GLM-5.3 and GLM-5.3-Flash when ZCode has recorded an official quota response. Refresh rereads those records; it does not make a model request or estimate missing values. [#129](https://github.com/try2love/codex-mobile-bridge/issues/129)
- **Continue the original VS Code Codex chat.** For extensions registered with a separate `CODEX_HOME`, Bridge routes sending, approvals and stop requests to the extension that owns the session when supported. Windows paths that refer to the same directory are now recognised consistently. [#106](https://github.com/try2love/codex-mobile-bridge/issues/106)
- **Connection and update fixes.** Retry a failed reconnection, identify unsaved gateway settings and keep the correct data directory when an update restarts one of several gateway installations.

**Compatibility:** Windows and Linux desktop gateways use a private local pipe by default, without a TCP debugging port. Controls are enabled according to the identity and capabilities of the running app, rather than its version alone. Verified with ZCode 3.17.1 on Windows x64 and a signed-in graphical desktop on Ubuntu 22.04 x64. The public macOS build reads saved chats without special setup; enable the local compatibility port in app management to continue a chat. The port-free locked-screen Mac Test launcher is not included.

**Upgrading from preview.1:** Use **Check for updates → Update and restart** on macOS or Windows. Android can check, download and prompt to install in the app. On Linux, install the matching DEB over the previous package or replace the AppImage. On iOS, the update check opens the release page; sign and install over the existing app using the same identity and bundle ID. Stable installations will not be offered this preview.

---

## v2.2.0-preview.1 · ZCode 原生会话与手机连接切换

这次预览版把 ZCode 原生聊天带到手机和 Web。手机 App 也开始按网关整理电脑。同一个网关的局域网、固定 HTTPS 和临时 HTTPS 地址可以放在一张卡片里，在家和外出时都能继续原来的聊天。

### ZCode 原生接入预览

- **继续桌面上的聊天。** 在已配置 ZCode 接入的 macOS 或 Windows 网关上，可以从手机和 Web 浏览历史、继续原会话、发送附件、回答问题和处理审批。ZCode 重启后，即使桌面还停在首页，也可以从 Bridge 主动恢复旧聊天。接入使用网关自带运行时，无需另装 Node.js 或 Homebrew。[#107](https://github.com/try2love/codex-mobile-bridge/issues/107) · [#123](https://github.com/try2love/codex-mobile-bridge/issues/123) · [#124](https://github.com/try2love/codex-mobile-bridge/issues/124)
- **在项目里新建和整理会话。** 可以选已有项目，也可以登记新目录，用第一条消息创建原生聊天。支持改名、从指定回复分支，以及编辑原消息后重新发送。[#116](https://github.com/try2love/codex-mobile-bridge/issues/116) · [#120](https://github.com/try2love/codex-mobile-bridge/issues/120)
- **控制下一步怎样执行。** 可切换模型和思考强度、引用 Skill、选择计划或目标模式，以及调整访问权限。任务进行中可选择「完成后发送」或「补充当前任务」。如果 ZCode 将补充内容排入队列，Bridge 会显示「已入队」。[#107](https://github.com/try2love/codex-mobile-bridge/issues/107) · [#117](https://github.com/try2love/codex-mobile-bridge/issues/117) · [#126](https://github.com/try2love/codex-mobile-bridge/issues/126)

### 手机连接与会话管理

- **一台网关，一张电脑卡片。** 进入电脑时，App 会使用最先通过网关身份验证的已启用地址。自动模式下，回到同一局域网后优先走局域网，离开后可切回可用的公网入口。也可以查看延迟、手动选线。换线时保留当前聊天、草稿和阅读位置。[#125](https://github.com/try2love/codex-mobile-bridge/issues/125)
- **接入独立的 VS Code Codex 配置。** 在桌面网关添加扩展使用的 `CODEX_HOME` 后，手机和 Web 会把它显示为独立客户端，分别管理会话、账号和草稿。[#106](https://github.com/try2love/codex-mobile-bridge/issues/106)
- **用完 CLI 后，把连接交还给电脑。** 可在会话菜单中释放单条连接，也可在设置里集中管理本网关持有的本机、SSH 和 WSL 连接。默认等任务结束再释放，原聊天和历史保留。Codex 原生服务有时会延迟释放，电脑端接手可能需要稍候。[#122](https://github.com/try2love/codex-mobile-bridge/issues/122)
- **管理长聊天与后台任务。** 支持的 Codex、Claude、DSH 和 ZCode 会话可查看原客户端提供的上下文用量，并在空闲时发起手动压缩。DSH 和 ZCode 还可查看当前聊天的后台任务，单独停止其中一项。[#118](https://github.com/try2love/codex-mobile-bridge/issues/118) · [#119](https://github.com/try2love/codex-mobile-bridge/issues/119) · [#121](https://github.com/try2love/codex-mobile-bridge/issues/121)

### 修复与阅读体验

- **Claude Desktop 连接。** 修复 Windows 商店版（MSIX）已开启开发者模式却被误判的问题。macOS 和 Windows 上的首次初始化可在已信任目录完成握手，避免空消息触发模型调用。登录数据库暂时被占用时，仍可打开原生聊天历史，待账号身份重新确认后再恢复模型设置和对应账号的草稿。[#127](https://github.com/try2love/codex-mobile-bridge/issues/127)
- **阅读、复制与图片保存。** 展开 Claude 或 DSH 的长段思考或工具输出后，后台刷新会保留阅读位置。会话菜单中的复制操作首次点击即可生效，并给出反馈。图片预览新增保存原图入口，文件保存到当前手机或电脑。[#112](https://github.com/try2love/codex-mobile-bridge/issues/112) · [#114](https://github.com/try2love/codex-mobile-bridge/issues/114) · [#115](https://github.com/try2love/codex-mobile-bridge/issues/115)
- **Ubuntu 网关启动。** 修复部分使用 Python 3.11 之前运行时的打包网关因缺少 TOML 读取组件而无法启动的问题。

**预览范围。** ZCode 接入目前面向已有接入配置的 macOS 和 Windows 网关，已验证 ZCode 3.17.1。手机多地址切换需要配套的 Android 或 iOS 预览 App。欢迎重点反馈 ZCode 冷启动后继续旧聊天、手机在 Wi-Fi 与蜂窝之间切换，以及 Claude 登录库被占用时打开历史这三个场景。

感谢 [@SOFdian](https://github.com/SOFdian) 提出独立 VS Code 配置的接入需求，感谢 [@xtayavij](https://github.com/xtayavij) 提供 Windows 商店版 Claude 的复现步骤。[#106](https://github.com/try2love/codex-mobile-bridge/issues/106) · [#127](https://github.com/try2love/codex-mobile-bridge/issues/127)

---

### English · Native ZCode chats and mobile connection switching

This preview brings native ZCode chats to mobile and the web. The mobile app can group LAN, fixed HTTPS and temporary HTTPS addresses for the same gateway under one computer entry.

- **Native ZCode chats.** On a configured macOS or Windows gateway, read history, resume a desktop chat, send attachments, answer questions and handle approvals. Chats can also be resumed after ZCode restarts at its home screen. The gateway includes the connection runtime, so no separate Node.js or Homebrew installation is required. [#107](https://github.com/try2love/codex-mobile-bridge/issues/107) · [#123](https://github.com/try2love/codex-mobile-bridge/issues/123) · [#124](https://github.com/try2love/codex-mobile-bridge/issues/124)
- **Projects and chat controls.** Choose an existing project or register a directory, then create a native chat with its first message. Rename chats, branch from a reply, or edit and resend a message. Choose the model, reasoning effort, Skills, work mode and access permissions. Follow-up input is shown as queued when ZCode accepts it into the queue. [#116](https://github.com/try2love/codex-mobile-bridge/issues/116) · [#117](https://github.com/try2love/codex-mobile-bridge/issues/117) · [#120](https://github.com/try2love/codex-mobile-bridge/issues/120) · [#126](https://github.com/try2love/codex-mobile-bridge/issues/126)
- **One computer entry per gateway.** The mobile app opens the first enabled address that proves it belongs to the paired gateway. Automatic mode prefers a verified LAN connection when it becomes available and can fall back to a public address when LAN is lost. You can also view latency and choose a route manually. Switching keeps the current chat, draft and reading position. [#125](https://github.com/try2love/codex-mobile-bridge/issues/125)
- **Independent VS Code configurations.** Add the Codex extension’s `CODEX_HOME` in the desktop gateway to manage its chats, accounts and drafts separately on mobile and the web. [#106](https://github.com/try2love/codex-mobile-bridge/issues/106)
- **Release CLI connections.** Release a single connection from the chat menu, or manage local, SSH and WSL connections held by the gateway in Settings. Release waits for the task to finish by default and preserves chat history. Codex’s native service can take additional time before another terminal can resume the chat. [#122](https://github.com/try2love/codex-mobile-bridge/issues/122)
- **Context and background tasks.** Supported Codex, Claude, DSH and ZCode chats show the context usage reported by the client and offer manual compaction when idle. In DSH and ZCode, you can inspect background tasks for the current chat and stop an individual task. [#118](https://github.com/try2love/codex-mobile-bridge/issues/118) · [#119](https://github.com/try2love/codex-mobile-bridge/issues/119) · [#121](https://github.com/try2love/codex-mobile-bridge/issues/121)
- **Claude Desktop recovery.** Fixed developer-mode detection for Windows MSIX installations. On macOS and Windows, initialization in a trusted directory completes without sending an empty model message. Native history stays readable if the sign-in database is temporarily locked. Account-specific drafts and model settings become available once account identity can be verified again. [#127](https://github.com/try2love/codex-mobile-bridge/issues/127)
- **Reading, copying and saving images.** Expanded Claude and DSH activity keeps its reading position during refresh. Copying from a chat menu works on the first tap and gives feedback. The image viewer can save the original image to the device you are using. [#112](https://github.com/try2love/codex-mobile-bridge/issues/112) · [#114](https://github.com/try2love/codex-mobile-bridge/issues/114) · [#115](https://github.com/try2love/codex-mobile-bridge/issues/115)
- **Ubuntu startup.** Fixed a missing TOML reader that prevented packaged gateways using Python runtimes older than 3.11 from starting.

**Preview coverage.** Native ZCode access has been tested with ZCode 3.17.1 on configured macOS and Windows gateways. Mobile connection switching requires the matching Android or iOS preview app. Feedback on cold-start chat recovery, Wi-Fi/cellular switching and reading history while Claude’s sign-in database is locked is especially welcome.

Thanks to [@SOFdian](https://github.com/SOFdian) for the independent VS Code configuration request and [@xtayavij](https://github.com/xtayavij) for the Windows MSIX reproduction. [#106](https://github.com/try2love/codex-mobile-bridge/issues/106) · [#127](https://github.com/try2love/codex-mobile-bridge/issues/127)

---

## v2.1.7 · 手机通知、会话整理与连接恢复

<a id="v217"></a>

本次更新完善手机通知和会话管理，增加项目文件引用与历史图片预览，并修复弱网发送、SSH 离线和部分桌面会话连接异常。桌面与手机 App 版本为 **2.1.7**，Android/iOS 构建号为 **40**。

### 新增与优化

- **Android 后台任务通知**：可手动开启后台接收，在离开 App 后继续接收任务提醒。点击通知返回聊天时复用已有页面和草稿，减少重复加载。默认关闭，可随时暂停。[Issue #47](https://github.com/try2love/codex-mobile-bridge/issues/47) · [PR #85](https://github.com/try2love/codex-mobile-bridge/pull/85)
- **通知来源与手机外观**：按保存的连接地址分别启停任务提醒，减少多个入口重复通知；Android 与 iOS 统一支持浅色、深色及跟随系统。改善 iOS 前台通知，重新整理 Android 电脑选项菜单的分组、触摸区域和返回操作。[PR #85](https://github.com/try2love/codex-mobile-bridge/pull/85) · [PR #95](https://github.com/try2love/codex-mobile-bridge/pull/95)
- **统一会话菜单与分类整理**：长按、右键或标题入口集中提供详情、改名、置顶、复制、项目和分区整理。支持原生操作时同步原客户端；Bridge 显示分类明确标注“仅在 Bridge 中生效”。菜单返回和下拉关闭保持一致；分类结果未确认时不重复提交。[PR #92](https://github.com/try2love/codex-mobile-bridge/pull/92) · [Issue #77](https://github.com/try2love/codex-mobile-bridge/issues/77)
- **引用宿主机项目文件**：附件入口可选择当前项目内的文件或文件夹，追加到草稿后发送，无需下载到手机再上传。Codex、Claude 和 DSH 使用各自的附件或引用格式；支持的文件链接可进入已有文件页面定位和预览。[Issue #102](https://github.com/try2love/codex-mobile-bridge/issues/102)
- **历史图片预览**：Claude 与 DSH 的历史图片支持按需加载、预览和缩放，避免历史刷新反复传输原图。[Issue #99](https://github.com/try2love/codex-mobile-bridge/issues/99)
- **聊天阅读与任务状态**：代码块增加语言标签和语法高亮，保留原文复制；DSH 已识别的注入上下文默认折叠。聊天统一显示运行中、等待审批及异常状态；本版不将这些状态提示描述为逐字流式输出。[Issue #104](https://github.com/try2love/codex-mobile-bridge/issues/104) · [Issue #101](https://github.com/try2love/codex-mobile-bridge/issues/101) · [Issue #98](https://github.com/try2love/codex-mobile-bridge/issues/98)
- **项目创建与信任确认**：支持的 Codex App 和 Claude Desktop Code 接入可在远端确认工作区信任，明确展示环境与完整路径；完善 Codex SSH 项目登记和列表归类。取消后保留输入，信任确认不会自动发送首条消息。[Issue #100](https://github.com/try2love/codex-mobile-bridge/issues/100)
- **DSH 双路线接入**：增加通用插件及显式实例绑定，手机 App 也可添加原生 DSH Mobile 链接。原生 Mobile 页面与 Bridge 统一聊天界面独立使用；兼容范围以客户端和插件版本核验为准。[Issue #91](https://github.com/try2love/codex-mobile-bridge/issues/91)
- **可选 Codex 重置动态**：增加第三方重置动态查询和可选提醒，默认关闭并标明数据来源；不代表官方承诺或个人账号的实际额度。[PR #86](https://github.com/try2love/codex-mobile-bridge/pull/86)

### 问题修复

- 修复 Safari 中部分无关脚本异常触发“工作台尚未加载完成”的问题，改善失败资源重试，同时保留正常请求的缓存复用。[Issue #87](https://github.com/try2love/codex-mobile-bridge/issues/87) · [PR #88](https://github.com/try2love/codex-mobile-bridge/pull/88)
- 隔离离线 SSH 主机的慢请求，避免拖慢本机会话连接、账号查询和通知；增加失败退避与手动重试。改善 SSH 模型目录与 Skill 的读取和缓存复用。[Issue #90](https://github.com/try2love/codex-mobile-bridge/issues/90)
- 为部分 Codex Desktop 异常提供“重建连接”入口；失败后可进入应用管理，在任务保护和明确确认下处理原生应用。原客户端内部路由异常仍有恢复限制，继续由 [Issue #103](https://github.com/try2love/codex-mobile-bridge/issues/103) 跟踪。
- 改善已提交消息的确认恢复：依据发送回执或匹配的原生持久记录核对，不自动重发；只清理对应已提交草稿，保留用户后续编辑。
- 修复 Windows WSL Codex 的部分时间线与写入互相等待问题，以及跨轮次回答问题卡片后其他未答卡片消失的问题。
- 修复 Claude 模型设置中部分错误的“账号已切换”提示，保留模型来源、账号隔离及思考强度信息；完善支持原生设置时的手动模型入口。
- 修复紧接正文的块公式解析和渲染，保留 TeX 原文。[Issue #94](https://github.com/try2love/codex-mobile-bridge/issues/94) · [PR #96](https://github.com/try2love/codex-mobile-bridge/pull/96)
- 改善附件选择取消后的恢复、Claude 配置目录识别、DSH 接入组件升级兼容性和回复模型信息显示。[Issue #99](https://github.com/try2love/codex-mobile-bridge/issues/99) · [Issue #102](https://github.com/try2love/codex-mobile-bridge/issues/102)
- 增加任务明确失败或阻塞时的“需要你处理”提醒，复用现有通知策略与去重机制。[Issue #47](https://github.com/try2love/codex-mobile-bridge/issues/47)

### 升级与使用范围

覆盖安装对应平台的原 App，不要先卸载或清空数据。Android 沿用原签名；iOS 沿用原应用标识，仍需使用自己的签名身份安装。建议同时更新网关与手机 App，并刷新已打开的共享页面；独立 Test 与正式版保持各自的数据目录。各平台验收范围见 [验证记录](VERIFICATION.md#v217)。

Android 后台通知需主动开启，并受通知权限及系统省电策略影响。**iOS 本次完善前台提醒，不新增 APNs 后台推送。** DSH 需要兼容的客户端与运行中插件；共享原生连接器的正式版和 Test 应使用兼容版本，更新接入前确认任务已经停止。Bridge 显示分类不会同步到原客户端。

部分原生归档限制继续由 [#77](https://github.com/try2love/codex-mobile-bridge/issues/77) 跟踪；[连接重建](https://github.com/try2love/codex-mobile-bridge/issues/103)不能保证修复 Codex 内部所有路由异常，也不等于消除公网网络故障。WSL 账号管理继续作为实验性功能提供。

### 贡献与反馈

- 感谢 [@heiqiu47](https://github.com/heiqiu47) 的 Android 后台通知与设置、可选重置动态、共享会话菜单及 Android 电脑选项菜单：[PR #85](https://github.com/try2love/codex-mobile-bridge/pull/85)、[#86](https://github.com/try2love/codex-mobile-bridge/pull/86)、[#92](https://github.com/try2love/codex-mobile-bridge/pull/92)、[#95](https://github.com/try2love/codex-mobile-bridge/pull/95)。
- 感谢 [@mc373906408（waken）](https://github.com/mc373906408) 的 Safari 启动错误识别与失败资源恢复：[PR #88](https://github.com/try2love/codex-mobile-bridge/pull/88)。
- 感谢 [@littltstream](https://github.com/littltstream) 的块公式渲染修复：[PR #96](https://github.com/try2love/codex-mobile-bridge/pull/96)。
- 原作者提交完整保留，整合调整另行记录。感谢相关 Issue 的建议和复测，以及 [@SevenPwZ](https://github.com/SevenPwZ) 对 [#103](https://github.com/try2love/codex-mobile-bridge/issues/103) 的故障反馈。

### English

**v2.1.7 improves mobile notifications, session organization and connection recovery.** Desktop/mobile version: **2.1.7**, Android/iOS build **40**.

- **Android background notifications:** optional reception while away from the app, with pause controls and improved notification navigation that preserves existing pages and drafts. Disabled by default. [#47](https://github.com/try2love/codex-mobile-bridge/issues/47), [PR #85](https://github.com/try2love/codex-mobile-bridge/pull/85).
- **Mobile preferences:** choose notification sources per saved connection; unify light, dark and system themes on Android/iOS, improve iOS foreground notifications and refine the Android gateway menu. [PR #85](https://github.com/try2love/codex-mobile-bridge/pull/85), [PR #95](https://github.com/try2love/codex-mobile-bridge/pull/95).
- **Session organization:** shared long-press, right-click and title menus for details, renaming, pinning, copying, projects and sections. Use native operations where supported and clearly label Bridge-only categories. Unknown writes are not replayed. [PR #92](https://github.com/try2love/codex-mobile-bridge/pull/92), [#77](https://github.com/try2love/codex-mobile-bridge/issues/77).
- **Project references and images:** reference files/folders within the current host project without downloading them to the phone; preserve drafts and use each client's native attachment/reference format. Preview Claude/DSH history images on demand. [#102](https://github.com/try2love/codex-mobile-bridge/issues/102), [#99](https://github.com/try2love/codex-mobile-bridge/issues/99).
- **Chat reading:** language labels and syntax highlighting with original-text copying; collapsible identified DSH context and shared running/approval/error status. Status indicators do not imply token streaming. [#104](https://github.com/try2love/codex-mobile-bridge/issues/104), [#101](https://github.com/try2love/codex-mobile-bridge/issues/101), [#98](https://github.com/try2love/codex-mobile-bridge/issues/98).
- **Projects and DSH:** remote workspace trust confirmation for supported Codex App/Claude Desktop Code connections, improved Codex SSH project registration/grouping, generic DSH plugin binding and separate native DSH Mobile links. [#100](https://github.com/try2love/codex-mobile-bridge/issues/100), [#91](https://github.com/try2love/codex-mobile-bridge/issues/91).
- **Optional reset outlook:** third-party Codex reset information and optional reminders, disabled by default; not an official guarantee or personal account quota. [PR #86](https://github.com/try2love/codex-mobile-bridge/pull/86).
- **Startup and remote recovery:** fix Safari error attribution and failed-resource retries while retaining normal caching; isolate offline SSH hosts, add backoff/manual retry, and improve SSH models and Skill loading. [#87](https://github.com/try2love/codex-mobile-bridge/issues/87), [PR #88](https://github.com/try2love/codex-mobile-bridge/pull/88), [#90](https://github.com/try2love/codex-mobile-bridge/issues/90).
- **Connection and sending:** rebuild supported Desktop connections; reconcile accepted messages using receipts or matching durable native records without resending or discarding newer draft edits. Codex internal routing limitations remain tracked in [#103](https://github.com/try2love/codex-mobile-bridge/issues/103).
- **Other fixes:** WSL Codex timeline/write deadlocks, unanswered cards disappearing across turns, incorrect Claude model-identity errors, attachment picker recovery and connector compatibility. Restore display math immediately after prose. [#94](https://github.com/try2love/codex-mobile-bridge/issues/94), [PR #96](https://github.com/try2love/codex-mobile-bridge/pull/96), [#99](https://github.com/try2love/codex-mobile-bridge/issues/99), [#102](https://github.com/try2love/codex-mobile-bridge/issues/102). Explicit task failures/blocks can now trigger existing attention notifications ([#47](https://github.com/try2love/codex-mobile-bridge/issues/47)).

Install over the matching app without clearing data. Retain Android signing and use matching iOS identifiers and your own signing identity. Update the gateway and mobile app, then refresh shared pages. Android background notifications require permission and remain subject to power management; iOS improvements cover foreground notifications, not new APNs background push. DSH compatibility depends on the client and running plugin. Bridge-only categories do not modify native clients. Archive limitations ([#77](https://github.com/try2love/codex-mobile-bridge/issues/77)), native routing limitations ([#103](https://github.com/try2love/codex-mobile-bridge/issues/103)) and experimental WSL account management remain. See [verification coverage](VERIFICATION.md#v217).

Thanks to **[@heiqiu47](https://github.com/heiqiu47)** for PRs [#85](https://github.com/try2love/codex-mobile-bridge/pull/85), [#86](https://github.com/try2love/codex-mobile-bridge/pull/86), [#92](https://github.com/try2love/codex-mobile-bridge/pull/92), [#95](https://github.com/try2love/codex-mobile-bridge/pull/95); **[@mc373906408 (waken)](https://github.com/mc373906408)** for [#88](https://github.com/try2love/codex-mobile-bridge/pull/88); and **[@littltstream](https://github.com/littltstream)** for [#96](https://github.com/try2love/codex-mobile-bridge/pull/96). Original author commits are retained. Thanks to the issue reporters and testers, including **[@SevenPwZ](https://github.com/SevenPwZ)** for [#103](https://github.com/try2love/codex-mobile-bridge/issues/103).

---

<a id="v216"></a>

## v2.1.6 · 会话整理、文件阅读与接入体验

本版完善手机 App 与 Web 的会话整理、复制和文件阅读，优化账号管理，并修复跨平台项目分组与列表更新问题。桌面与手机 App 版本为 **2.1.6**，Android/iOS 构建号为 **39**。

### 新增与改进

- **会话置顶**：Codex、Claude 和 DSH 在“按最近交互”列表中支持置顶与取消置顶。操作先在当前设备生效，再同步到网关，减轻弱网等待；这是 Bridge 手机 App 与 Web 的列表偏好，不修改原生 App 或 CLI 的置顶状态。电脑右键、手机长按可打开会话菜单。
- **断开连接并归档**：增加二次确认，左侧“确认归档”、右侧“取消”，两个按钮采用相同样式和大小。在支持的接入中停止所选会话及可核验的子任务，确认停止后再归档；聊天记录保留，可取消归档。无法确认停止或归档结果时不会自动重复提交。原生能力限制见下文，不能保证所有 App/CLI 会话均可归档。
- **复制与会话详情（#74、#75）**：支持复制 Codex 深度链接、DSH Session ID，以及文件和目录的绝对路径；修复旧版 iOS/Android App 中复制未写入剪贴板、缺少结果提示的问题。深度链接入口移至会话详情的“在电脑运行”旁；Windows 普通盘符与 UNC 路径显示不再带扩展路径前缀。
- **文件阅读（#80、#81）**：Markdown 可切换阅读与源码模式，并保留相应阅读位置。增加独立的文件字号设置，应用于文本、代码、Markdown 和 HTML 预览；图片与 PDF 继续使用各自的缩放方式。
- **账号与 API 接入（#78）**：统一 Codex 账号清单，保留桌面网关的“添加账号或 API”和具体额度展示。手机 API 表单沿用现有配色，折叠标题与相邻设置一致，去掉多余外框，补齐输入标识；支持“获取上游模型”并自动填入默认模型。官方账号登录仍在电脑完成。
- **网关与列表**：直接展示全部访问地址（#76），移除“客户端与接入”中多余的 Codex/Claude 分组标题。Mac/Linux 不初始化或展示 WSL 模块。修复 DSH/Claude 列表与置顶状态读取范围导致的更新失败，以及最近会话和项目列表之间的缓存干扰。
- **连接与项目分组（PR #73、#82）**：修复 Windows SSH/CLI 项目目录分组名称；提高 HTTP 监听队列容量，改善并发连接接入，并验证异常 GET 请求关闭连接时不会污染后续请求。

### 归档支持范围与限制

- **Codex**：支持兼容原生运行时上的 CLI/WSL 会话，以及没有活跃写入者的 App 历史。**仍由 Codex App 持有的部分会话暂时不能从 Bridge 释放并归档**，请在 Codex App 中归档；Bridge 不会为此退出整个 App、影响其他会话或直接改写原生数据库。
- **Claude**：Claude Code Desktop 通过支持的原生接口停止并归档。CLI/SSH/WSL 使用可逆文件归档，仅在原生版本、配置身份、会话文件及写入进程检查通过后启用；未验证的版本、Windows 原生 CLI，以及仍检测到其他写入者的环境可能无法归档。**Cowork 暂不支持归档与恢复。**
- **DSH**：需要支持本版归档流程的连接器。停止目标会话及其任务后重新核验，再调用原生归档；无法确认安全状态时不执行。升级运行中的旧连接器需要显式重启接入，启动网关本身不会自动重启 DSH。
- 归档不会删除聊天记录，也不会在取消归档时自动恢复未完成任务。上述未完成范围继续由 [#77](https://github.com/try2love/codex-mobile-bridge/issues/77) 跟踪。

### 升级

覆盖安装对应平台原 App，不要先卸载或清除数据。Android 沿用原签名；iOS 仍需使用相同应用标识与签名身份自行覆盖安装。独立 Test 与正式 App 保持独立安装与数据目录。

更新网关后刷新 Web 或手机共享页面；旧手机 App 可在原电脑连接的“更多 → 刷新页面”加载新版。若正式版和 Test 共用一个 DSH 原生连接器，应一并升级到兼容版本；两套网关的独立安装并不隔离同一个原生连接器。仅在确认原生任务已停止后，通过明确的重启操作完成连接器升级。

### 贡献与反馈

感谢 [@lanchengjiu](https://github.com/lanchengjiu) 的 [PR #73](https://github.com/try2love/codex-mobile-bridge/pull/73)，以及 [@mc373906408（waken）](https://github.com/mc373906408) 的 [PR #82](https://github.com/try2love/codex-mobile-bridge/pull/82)。两位作者的原始提交通过 merge 保留。感谢 #74、#75、#76、#77、#78、#80、#81 的建议与跨平台测试反馈。

### English

**v2.1.6 improves chat organization, file reading, copying and account management.** Desktop/mobile version: **2.1.6**, Android/iOS build **39**.

- Pin Codex, Claude and DSH chats in Bridge's recently active list. Apply changes locally before gateway synchronization; native clients' pin states are unchanged. Context menus support desktop right-click and mobile long-press.
- Confirm before stopping and archiving a supported chat. Confirm archive is on the left and Cancel on the right, with equal styling and size. Verify the selected chat and its descendants have stopped before archival; retain history and never replay uncertain operations.
- Copy Codex deep links, DSH session IDs and absolute file/folder paths. Restore clipboard writes and feedback in older iOS/Android apps; normalize Windows display paths.
- Switch Markdown between reading and source views and use a separate file-text size preference. Images and PDFs retain their own zoom controls.
- Unify Codex account inventory while retaining desktop quota details and the existing add-account/API entry. Improve the mobile API form and fetch upstream models to fill a default model. Official sign-in remains on desktop.
- Show all gateway addresses, remove redundant client headings and keep WSL initialization/UI on Windows. Fix DSH/Claude list refresh scope and recent/project cache interference. PR #73 corrects Windows SSH/CLI project names; PR #82 increases the HTTP listener backlog.

**Archive limitations:** Codex App-owned writers cannot always be released externally; archive those chats in Codex App. Claude Code Desktop needs compatible native support. Claude CLI/SSH/WSL reversible file archival is gated by verified versions, identity, files and writer checks; unsupported versions and Windows native CLI may be unavailable. Cowork archive/restore is unsupported. DSH needs the compatible connector and fresh stop verification. Bridge never quits a shared app or kills unrelated work to archive a chat. Restoring history does not restart unfinished tasks. Issue #77 remains open for these limitations.

Install over the matching existing app without clearing data; retain Android signing and use matching iOS identifiers/signing. Refresh shared pages after the gateway update. If Test and production share one native DSH connector, upgrade both gateways compatibly and explicitly restart the connector only after its tasks have stopped.

Thanks to [@lanchengjiu](https://github.com/lanchengjiu) for PR #73 and [@mc373906408 (waken)](https://github.com/mc373906408) for PR #82; original author commits are retained through merges.

---

<a id="v215"></a>
<a id="v215-unreleased"></a>

## v2.1.5 · WSL CLI、项目创建与聊天管理

本版扩展 Windows 网关的 WSL Codex / Claude Code CLI 接入，统一跨客户端新建项目，并完善回复阅读、消息队列和浏览器导航。桌面与手机 App 版本为 **2.1.5**，Android/iOS 构建号为 **38**。

### 新增与改进

- **WSL Codex 与 Claude Code CLI**：扫描并登记正在运行的发行版，在原 Linux 用户和配置目录中读取历史、显式继续或新建聊天；Codex 共用 APP / CLI / WSL 来源筛选，Claude 标注 CLI · WSL。按原生能力提供模型、推理、权限、Skill、审批、停止、文件、Git、附件、终端和通知；Codex 还支持原生 Goal 与持久队列。保留各环境的账号、工作目录、草稿、历史分页及操作回执；模型目录按身份缓存。被动浏览不唤醒已停止的发行版，关闭接入不退出原 CLI 任务，主题切换不重建 WSL Claude 会话。[WSL 使用说明](docs/wsl-codex.md)
- **WSL 账号与接入（实验性）**：按发行版、用户和配置目录保存、导入及切换支持的 API 接入，并恢复原始文件配置。官方登录仍在原 WSL 完成；Windows 与 WSL 不自动同步凭据。切换前检查任务、审批、队列和未确认操作，空闲执行器正常交接，无法核验或外部工具管理的配置停止切换。此能力不保证所有账号与配置可用，尚未完成真实多账号全流程验证；保存或切换成功不代表上游认证成功。[实验性账号说明](docs/wsl-accounts.md)
- **跨客户端新建项目聊天**：Codex App、本机/SSH CLI、WSL、Claude Desktop/CLI 和 DSH Desktop 共用运行环境及目录选择器，可选已有项目、浏览其他目录或在父目录中新建文件夹。沿用原生项目登记和权限；Claude 明确显示“创建并发送”，浏览目录本身不发送消息。新 SSH 目录、旧运行时及 DSH 连接器的能力边界见[使用说明](docs/project-chats.md)。
- **回复审查、引用与附件**：完整代码审查标记展示为可复制的审查卡，授权文件可打开并高亮对应代码行；后续操作按钮先追加到草稿，再由用户发送。Codex / Claude 支持消息和选中文字引用，保留原草稿并按会话恢复；图片预览可添加到当前聊天附件。文件引用和修改文件摘要提供受权限约束的位置链接，长摘要保留分页。`codex://review` 保留 Desktop 目标，识别到 GitHub PR 时提供网页入口；不承诺在手机复现 Desktop 专属审查状态。Mermaid 继续沿用已有预览能力。[操作说明](docs/output-interactions.md)
- **消息管理与多页面一致性（#71、PR #70）**：在“更多 → 消息管理”中撤回未发送消息、原位编辑并保留附件和队列位置、调整网关实际发送顺序，以及核对或显式忽略未确认记录。已交给 Claude / DSH 原生客户端的队列仍由原客户端管理。修复明确拒绝发送后的残留与旧页面记录互相干扰；不清空其他页面请求，不自动重发未知结果，编辑冲突保留内容并支持重新打开管理器。[消息管理](docs/message-management.md)
- **返回与项目分组（#67、PR #70）**：浏览器返回遵循聊天、工具与全屏层级，避免意外离开工作台；修复 Windows / UNC 项目归类，并按实际执行主机的路径规则分组。
- **按需资源与弱网**：聊天列表启动不再等待可选的文件和图表渲染器；打开对应功能时再加载，复用内容缓存并保留有限恢复。消息和配对等写入不自动重放。窄屏 WebKit 的 WSL 弹窗适配可用视区。
- **客户端与手机生命周期**：改善连接入口恢复、原生聊天输出与分页记录还原，保留客户端任务及接入身份；区分关闭 Bridge 接入、停止任务与退出桌面程序，避免误影响其他原生进程。

### 升级与边界

覆盖安装对应平台原 App，不要先卸载或清除数据。Android 沿用原签名；iOS 仍需自行签名，使用相同应用标识与签名身份覆盖安装。独立 Test 与正式版互不覆盖。更新网关后刷新 Web / 手机共享页面；旧 Android 可在原电脑连接的“更多 → 刷新页面”主动加载新版。

WSL 功能需要已安装且能力兼容的原生 CLI；扫描不安装程序，也不自动启用新入口。账号管理仍为实验性，不将模拟测试、配置写入或模型列表视为真实多账号认证与任务验证。各平台、构建和实测范围见[验证记录](VERIFICATION.md#v215)。

### 贡献与反馈

- 感谢 [@we-worker](https://github.com/we-worker) 在 [PR #64](https://github.com/try2love/codex-mobile-bridge/pull/64) 中贡献 WSL、Magpie 兼容与项目目录能力，全部 **8 个原始提交**保留。
- 感谢 [@lanchengjiu](https://github.com/lanchengjiu) 在 [PR #70](https://github.com/try2love/codex-mobile-bridge/pull/70) 中修复 Windows 项目归类和发送拒绝残留，原始提交 **d62002b** 保留在历史中。
- 感谢 [#67](https://github.com/try2love/codex-mobile-bridge/issues/67)、[#71](https://github.com/try2love/codex-mobile-bridge/issues/71) 及回复阅读相关反馈；[#46](https://github.com/try2love/codex-mobile-bridge/issues/46) 的 Desktop 审查链接按上述边界处理。

### English

**v2.1.5 expands WSL CLI access, project creation, reply interactions and message management.** Desktop/mobile version: **2.1.5**, Android/iOS build **38**.

- **WSL Codex and Claude Code:** register running distributions and use their Linux user, configuration, account and workspace. Browse history, explicitly resume or create chats, and use native-supported models, reasoning, permissions, Skills, approvals, stop, files, Git, attachments, terminals and notifications. Codex also supports native Goal controls and durable queues. Preserve environment-scoped drafts, paging, receipts and identity-bound model caches. Passive reads do not wake stopped distributions; disconnecting Bridge does not quit original CLI tasks. Theme changes keep WSL Claude sessions intact. [WSL guide](docs/wsl-codex.md)
- **Experimental WSL account management:** save, import, switch supported API connections and restore original file configuration per distribution/user/configuration directory. Official sign-in stays in WSL; Windows credentials are not synchronized automatically. Check tasks, approvals, queues and unconfirmed operations before graceful idle-runtime handoff; refuse unverifiable or externally managed configurations. Compatibility is not guaranteed, and real multi-account end-to-end validation remains incomplete. Saving or switching configuration does not establish upstream authentication. [Account guide](docs/wsl-accounts.md)
- **New project chats:** a shared environment/directory picker serves Codex App, local/SSH CLI, WSL, Claude Desktop/CLI and DSH Desktop. Browse existing directories or create a folder, retaining native registration and permissions. Claude explicitly uses **Create and send**. New SSH paths, older runtimes and DSH connector requirements retain the limits in the [project guide](docs/project-chats.md).
- **Reply interactions:** render complete code-review directives as copyable cards; open authorized code locations with line highlighting. Follow-up buttons append to the draft for explicit sending. Codex/Claude quotes preserve and restore scoped drafts, and image previews can add current-chat attachments. File citations and paged edited-file summaries link to authorized locations. Desktop review links retain their target, with a web action for recognized GitHub PRs; Desktop-only review state is not reproduced on mobile. Existing Mermaid preview remains available. [Interaction guide](docs/output-interactions.md)
- **Message management and multiple pages (#71, PR #70):** withdraw unsent messages, edit in place while retaining attachments and queue position, persist actual dispatch order, and reconcile or explicitly dismiss unconfirmed records. Claude/DSH native queues remain with their clients. Fix residual records after explicit rejection and interference from older pages. Preserve other pages' submissions, do not replay unknown outcomes, and retain conflicting edits for reopening. [Message guide](docs/message-management.md)
- **Navigation and grouping (#67, PR #70):** browser Back follows chat/tool/fullscreen navigation without unexpectedly leaving the workbench. Correct Windows/UNC project grouping using the execution host's path rules.
- **Resources and slow links:** keep optional file/diagram renderers off chat-list startup, load them when needed, reuse cached content and retain bounded recovery. Writes are not replayed automatically. Fit WSL dialogs within narrow WebKit views.
- **Client and mobile lifecycle:** improve connection-entry recovery and native-output/paged-history restoration while preserving task and connection identity. Keep Bridge disconnection, task stopping and desktop exit distinct.

Install over the matching app without clearing data. Android retains its signing identity; iOS requires your own matching signing identity and app identifiers. Test apps remain separate. Refresh shared pages after updating the gateway; older Android apps may need **More → Refresh page** in the existing computer connection. WSL needs an installed, compatible native CLI; discovery neither installs nor automatically enables it. Experimental account configuration and simulated checks are not real multi-account authentication evidence. See [verification coverage](VERIFICATION.md#v215).

Thanks to [@we-worker](https://github.com/we-worker) for [PR #64](https://github.com/try2love/codex-mobile-bridge/pull/64), with all **eight original commits** retained, and [@lanchengjiu](https://github.com/lanchengjiu) for [PR #70](https://github.com/try2love/codex-mobile-bridge/pull/70), retaining original commit **d62002b** in ancestry. Thanks to reporters of [#67](https://github.com/try2love/codex-mobile-bridge/issues/67), [#71](https://github.com/try2love/codex-mobile-bridge/issues/71) and reply-interaction issues; [#46](https://github.com/try2love/codex-mobile-bridge/issues/46) Desktop review links retain the limits above.

---

<a id="v214"></a>

## v2.1.4 · 公网启动、长会话与网络恢复

本版改善公网与弱网下的工作台启动，修复超长会话断开连接的问题，并补齐 Web 一键复制和可选的网络变化自动恢复。桌面与手机 App 版本为 **2.1.4**，Android/iOS 构建号为 **37**。

### 修复与改进

- **公网启动与缓存复用（#62）**：修复 Cloudflare 固定入口因附加统计脚本被拦截而停在错误页的问题。必需资源提前下载、按依赖顺序执行；短暂下载失败或初始登录状态读取超时有限重试，重复打开复用未变化的缓存资源。
- **长会话连接与阅读（#65）**：修复超大 Desktop 历史快照超过接收上限，导致当前及其他会话断开的问题。进入时先展示缓存和最近内容，上翻才加载更早记录，保留阅读位置；历史读取与原会话实时控制分离，发送和审批继续由原连接处理。
- **多客户端历史**：为 Codex Desktop/CLI、Claude Code Desktop/CLI 和 DeepSeek Harness 接入各自支持的历史读取方式。改善跨页工具记录、过期响应处理和 Windows Claude 历史文件变化识别，保留账号、工作目录和权限边界。
- **Web 一键复制（#66）**：回复、代码和 Mermaid 源码支持点击复制，补齐局域网 HTTP 与延迟获取长正文的兼容路径；浏览器拒绝时提供重新复制和手动入口。
- **可选网络变化恢复（PR #63）**：默认关闭，可在桌面网关或登录后的手机/Web 中即时启停。使用系统网络事件和 30 秒兜底检查，稳定后更新实际可用的局域网入口；同 IP 续期不重建。修复 Windows 网卡地址读取、多网卡旧配置迁移和失败监听地址误报；Quick Tunnel 先自行恢复，连续明确失败后才有限重建。

### 升级

覆盖安装对应平台的原应用，不要先卸载或清除数据，以保留配置、电脑列表和有效手机绑定。Android 沿用原签名；iOS 沿用正式应用标识，仍需使用自己的签名身份安装。独立 Test 与正式版互不覆盖。浏览器及现有手机 App 可在网关更新后刷新共享页面。

网络恢复不会自动改写手机中保存的旧 IP；地址变化后请使用稳定域名、其他有效入口或重新扫码。各平台与升级验收范围见[验证记录](VERIFICATION.md#v214)。

### 贡献与反馈

- [@qybgh](https://github.com/qybgh) 在 [PR #63](https://github.com/try2love/codex-mobile-bridge/pull/63) 中贡献按网卡管理入口、地址变化通知和网络恢复基础；全部 8 个原始提交保留，默认关闭、监听与恢复策略修订另行提交。
- 感谢 [@P2pfans2000](https://github.com/P2pfans2000) 在 [Issue #62](https://github.com/try2love/codex-mobile-bridge/issues/62) 中报告并复测公网启动问题，以及参与跨平台和手机实测的用户。

### English

**v2.1.4 improves public-entry startup, long-chat connections and reading, Web copying, and optional network recovery.** Desktop/mobile version: **2.1.4**, Android/iOS build **37**.

- **Startup and caching (#62):** fix Cloudflare entries remaining on the error page when an optional injected script is blocked. Preload required resources while preserving execution order, retry transient resource/auth-state reads within limits, and reuse unchanged cached assets.
- **Long chats (#65):** fix oversized Desktop snapshots closing the shared connection. Display cached/recent messages first, load older history on demand and preserve reading position. History display is separate from the original connection used for sending and approvals.
- **Client history:** use supported history sources for Codex Desktop/CLI, Claude Code Desktop/CLI and DeepSeek Harness. Improve cross-page tool records, stale-response handling and Windows Claude history-change detection without changing account, workspace or permission boundaries.
- **One-click Web copying (#66):** copy replies, code and Mermaid source, including LAN HTTP and delayed full-text retrieval. Retry and manual copying remain available if the browser refuses clipboard access.
- **Optional network recovery (PR #63):** off by default; toggle from desktop or signed-in mobile/Web. Native events and a 30-second fallback update working LAN entries after addresses stabilize. Same-address renewals do not rebuild entries. Fix Windows adapter addresses, legacy multi-adapter migration and failed-listener reporting. Quick Tunnel reconnects first and is replaced only after repeated confirmed failures.

Install over the matching existing app without uninstalling or clearing data. Android retains its signing identity; iOS retains official identifiers and requires your own signing. Independent Test apps do not replace release apps. Network recovery does not rewrite old IP addresses saved on phones; use a stable hostname, another working entry or a new pairing QR code.

Thanks to [@qybgh](https://github.com/qybgh) for [PR #63](https://github.com/try2love/codex-mobile-bridge/pull/63), with all eight original commits preserved, and [@P2pfans2000](https://github.com/P2pfans2000) for reporting and retesting [#62](https://github.com/try2love/codex-mobile-bridge/issues/62). See the [verification record](VERIFICATION.md#v214) for platform and upgrade coverage.

---

<a id="v214-preview1"></a>

## v2.1.4-preview.1 · 启动恢复与首次加载优化

这是面向体验用户的预发布版本，重点修复 Issue #62 的工作台启动问题。**v2.1.3 仍是最新正式版**，正式版更新检查不会自动安装本预览版；本轮代码保留在独立预发布分支，尚未合并 main。

### 修复与改进

- **Cloudflare 固定入口**：修复部分 Cloudflare Tunnel 页面因附加统计脚本被浏览器安全策略拦截，而一直停留在“工作台尚未加载完成”的问题。保留原有访问安全限制。
- **首次加载更快**：页面样式加载时提前下载必需脚本，减少弱网和公网入口下的多轮等待；脚本仍按依赖顺序执行。
- **缓存复用**：重复打开继续复用内容版本相同的资源；升级后仅更新发生变化的资源，首页及时读取当前版本。
- **启动自动恢复**：短暂的资源下载失败或初始登录状态读取超时会有限重试；持续失败时显示恢复状态、可展开的详情和重新加载入口，不再只有空白页面。
- **手机与无障碍显示**：改善早期原生剪贴板脚本加载失败后的恢复，以及减少动态效果设置下的启动提示。配对和消息等写入不会自动重发。

### 下载与升级

桌面及手机发布版本为 **2.1.4-preview.1**，Android/iOS 构建号为 **36**（iOS 系统版本字段为 2.1.4）。提供 macOS Apple Silicon/Intel、Windows x64、Linux x64/arm64、Android APK、iOS 未签名 IPA 与 Xcode 源码包。

选择对应安装包覆盖原安装，保留原数据目录；Android 使用原签名，iOS 沿用原应用标识并需自行签名。不要先卸载或清空数据。仅更新 Web 网关也可使用本次共享页面修复。反馈时请注明平台、浏览器或 App、访问方式，以及首次/重复打开的表现；可附启动页展开的详情，请勿包含登录链接或凭据。

感谢 [Issue #62](https://github.com/try2love/codex-mobile-bridge/issues/62) 的问题反馈与参与跨平台实测的用户。验收范围见 [验证记录](VERIFICATION.md#v214-preview1)。

### English

**v2.1.4-preview.1 is an opt-in prerelease focused on Issue #62 startup recovery and first-load performance.** v2.1.3 remains the latest stable release. Stable update checks do not install this preview automatically, and these changes remain on a separate branch pending wider feedback.

- Fix workspaces getting stuck behind “The workspace has not finished loading” when an optional script added by Cloudflare is blocked. Existing security restrictions remain in place.
- Start downloading required scripts while styles load to reduce sequential waits on slow or public connections, while preserving execution order.
- Reuse unchanged, content-versioned resources on repeat visits and after upgrades; the entry page continues to fetch the current version.
- Retry transient resource failures and the initial sign-in-state read within fixed limits. Persistent failures show recovery status, expandable details and a reload action instead of leaving an empty page.
- Improve early native clipboard recovery and startup indicators with reduced motion. Pairing, messages and other writes are not automatically replayed.

Desktop/mobile release version: **2.1.4-preview.1**, Android/iOS build **36** (iOS marketing version 2.1.4). Downloads include macOS Apple Silicon/Intel, Windows x64, Linux x64/arm64, Android APK and unsigned iOS IPA/Xcode sources. Install over the matching existing app without uninstalling or clearing data; Android retains its signing identity and iOS retains its app identifiers but requires your own signing. Updating the gateway also delivers these shared Web fixes to existing mobile apps.

Thanks to the [Issue #62](https://github.com/try2love/codex-mobile-bridge/issues/62) reporter and cross-platform testers. Please report your platform, browser/app, connection type and first/repeat-load behavior. See the [verification record](VERIFICATION.md#v214-preview1) for coverage.

---

<a id="v213"></a>
<a id="unreleased-webhook"></a>
<a id="unreleased-mermaid"></a>

## v2.1.3 · 多目标通知、图表阅读与连接恢复

本版新增多个独立 Webhook 目标和 Mermaid 图表阅读，并改善弱网加载、iOS 连接恢复及手机输入交互。桌面与手机 App 版本为 **2.1.3**，Android/iOS 构建号为 **35**。各平台验收范围以[验证记录](VERIFICATION.md)为准。

### 新增与改进

- **多个 Webhook 接收目标**：每条配置可单独命名、启停、编辑、测试和删除；旧单目标配置仍可见。支持自动识别、通用自定义、飞书、钉钉、Discord 和 Telegram 的可编辑 JSON 模板，飞书与钉钉支持可选签名。修复飞书返回 HTTP 200 但业务拒绝时误报成功的问题。测试只使用已保存配置；保存不会发送通知。普通配置读取隐藏已保存地址、请求头和签名密钥，地址仅在主动查看时返回。每个已启用目标独立投递、去重与重试，不启动会话，也不补发历史通知。详见 [Webhook 配置说明](docs/webhook-notifications.md)。
- **Mermaid 图表阅读**：在 Codex、Claude、DeepSeek Harness 聊天与 Markdown 文件中预览完整 Mermaid 代码块，可切换源码并复制原文。全屏时手机可双指缩放、放大后拖动或双击放大、还原；宽屏可用滚轮、按钮和双击缩放，再拖动图表。流式未完成内容保留源码；后续文字更新复用未变化图表。iOS App 同步修复图表预览子页面被导航策略拦截的问题，需同时更新网关与 App。
- **弱网加载与 Windows 包体**：静态资源按内容生成版本地址，重复访问可使用浏览器缓存与条件请求；带页面专属安全随机数的 HTML 仍不缓存。Windows 包仅保留支持的 Electron 语言资源，以缩减包体。
- **接入与恢复**：修复 DeepSeek Harness 自动折行的 YAML 接入配置无法识别的问题；iOS 网关不可达或遇到隧道错误时提供原生重试、返回电脑列表入口。账号查询在桌面标签可见性变化后恢复，收敛不必要的请求。
- **手机交互**：弹窗打开时隐藏原生“更多”入口；调整手机列表、弹窗与常规输入框的焦点外观。补充回答卡片输入框被键盘遮挡时做一次可见定位，输入中不反复移动。

### 升级

覆盖安装以保留原电脑列表、配对和网关数据，不要先卸载或清除配置。Android 沿用原签名；iOS 保留正式应用标识，仍需使用自己的签名身份安装。Web 页面在网关更新后刷新；iOS 的原生连接恢复和 Mermaid 子页面修复需要配套 App 更新。共享中继部署需同步更新服务。

### 贡献者

- [@wangzheuser](https://github.com/wangzheuser) 提交 [PR #51](https://github.com/try2love/codex-mobile-bridge/pull/51)，修复 Harness 折行配置解析；原提交作者 [@w154594742](https://github.com/w154594742) 的署名保留。
- [@RigerWu](https://github.com/RigerWu) 在 [PR #52](https://github.com/try2love/codex-mobile-bridge/pull/52) 中贡献 iOS 原生连接恢复入口。
- [@heiqiu47](https://github.com/heiqiu47) 在 [PR #40](https://github.com/try2love/codex-mobile-bridge/pull/40) 中提出账号查询改进；本版纳入范围仅为查询生命周期收敛。
- [@jasongzy](https://github.com/jasongzy) 通过 [Issue #60](https://github.com/try2love/codex-mobile-bridge/issues/60) 提出通用 Webhook 通知需求。
- [@tiancai123123](https://github.com/tiancai123123) 在 [Issue #54](https://github.com/try2love/codex-mobile-bridge/issues/54) 中定位静态资源重复下载，并在 [PR #56](https://github.com/try2love/codex-mobile-bridge/pull/56) 中贡献内容哈希缓存与条件请求。

### English

**v2.1.3 brings multiple Webhook destinations, Mermaid reading, faster repeat loads on slow links, iOS connection recovery and mobile interaction refinements.** Desktop and mobile apps use version **2.1.3**; Android/iOS build number **35**. See the [verification record](VERIFICATION.md) for platform-specific coverage.

- **Webhook destinations:** create multiple named endpoints and enable, edit, test or delete each independently. Editable JSON presets cover automatic detection, Custom Webhook, Feishu, DingTalk, Discord and Telegram; Feishu and DingTalk offer optional signing. Feishu responses with HTTP 200 but a rejected business code no longer report success. Tests use saved settings only, and saving does not send a notification. Ordinary settings reads mask saved URLs, headers and signing secrets; a saved URL is returned only on explicit reveal. Enabled endpoints deliver, deduplicate and retry independently, without activating chats or replaying past notifications. See the [setup guide](docs/webhook-notifications.md#english).
- **Mermaid reading:** preview complete Mermaid fences in Codex, Claude and DeepSeek Harness chats and Markdown files, switch to source and copy it. In fullscreen, pinch to zoom, drag when enlarged or double-tap to zoom and reset on mobile; use the wheel, buttons or double-click to zoom, then drag, on wider screens. Incomplete streamed diagrams remain source; unchanged diagrams are reused as text continues. iOS also fixes navigation of the diagram preview subframe, so update both the gateway and iOS app.
- **Slow-link loading and Windows size:** content-versioned static assets use browser caching and conditional requests on repeat visits. The HTML shell still avoids caching because it contains a per-page security nonce. Windows packages retain supported Electron locales only.
- **Connections:** parse DeepSeek Harness YAML settings folded across lines; show native Retry and Back to computers actions when the iOS gateway or tunnel is unreachable. Account queries resume when the desktop tab becomes visible, with narrower request scope.
- **Mobile controls:** hide the native More menu over open dialogs and refine list and dialog focus appearance. When the keyboard covers an answer-card input, bring it into view once without repeatedly moving it during typing.

Install over the existing app to retain saved computers, pairings and gateway data. Android keeps its signing identity; iOS keeps its official bundle IDs and requires your own signing. Refresh Web pages after the gateway update. iOS recovery and Mermaid subframe changes require the matching app; shared-relay deployments should update the relay.

**Contributors:** [@wangzheuser](https://github.com/wangzheuser) submitted [PR #51](https://github.com/try2love/codex-mobile-bridge/pull/51), retaining original commit credit for [@w154594742](https://github.com/w154594742); [@RigerWu](https://github.com/RigerWu) contributed iOS recovery in [PR #52](https://github.com/try2love/codex-mobile-bridge/pull/52); the integrated part of [@heiqiu47](https://github.com/heiqiu47)'s [PR #40](https://github.com/try2love/codex-mobile-bridge/pull/40) is limited to account-query lifecycle improvements; and [@tiancai123123](https://github.com/tiancai123123) reported the static-download issue in [Issue #54](https://github.com/try2love/codex-mobile-bridge/issues/54) and contributed caching in [PR #56](https://github.com/try2love/codex-mobile-bridge/pull/56).

[@jasongzy](https://github.com/jasongzy) requested general Webhook notifications in [Issue #60](https://github.com/try2love/codex-mobile-bridge/issues/60).

---

## v2.1.2 · 终端交互与跨平台兼容性

v2.1.2 重点改善手机与 Web 终端体验，让直接输入、中文输入、触摸滚动、字号调整和断线恢复更顺畅，并补齐 Windows 终端组件的安装与鼠标交互支持。

### 新增与优化

- **终端直接输入**：手机与宽屏 Web 默认直接在终端输入，保留可选的“编写后发送模式”；改善键盘唤起、输入焦点、中文组合输入和光标显示。
- **Enter 与 Tab**：新增独立 Enter 按钮，可确认终端 CLI 菜单和命令；直接模式的 Tab 交给当前 shell 或 CLI，编写模式支持公共前缀补全及候选选择，兼容中文与空格路径。
- **触摸与鼠标交互**：改善 OpenCode 类终端 CLI 的触摸滚动，保留普通终端历史滚动；支持程序启用的鼠标交互，避免用上下方向键代替翻阅。
- **更连贯的终端连接**：持续双向传输减少逐次请求与排队等待；临时断线后自动恢复仍有效的会话。高延迟网络下减少额外等待，远端回显仍受实际网络延迟影响。
- **独立终端字号**：通过加减按钮在 6–24px 调整，当前设备的终端共享该设置；shell 路径移至底部，为终端正文留出更多空间。
- **阅读设置**：主题与语言放在设置顶部，正文字号范围扩大为 10–32px，代码字号扩大为 8–28px。

### Bug 修复

- 修复手机终端调出键盘后输入无效，以及编写模式点击正文出现无效输入焦点。
- 修复中文、英文、粗体与方块字符混排时的网格错位，小字号文字重叠，以及 CLI 分栏背景边界不齐。
- 修复终端退出交互式 CLI、收放键盘或调整尺寸后，内容覆盖底部按钮及右侧滚动条。
- 修复部分环境下终端未使用 UTF-8 导致中文显示异常，以及重新进入终端需要手动重连。
- 修复 Windows 10 系统 ConPTY 丢失鼠标信号；正式 Windows 安装包和 ZIP 携带完整 ConPTY 组件，无需手动补文件或替换系统组件。
- 修复 Windows 安装器遗漏部分终端组件的解压兼容性问题。

### 升级

桌面与手机 App 统一为 **2.1.2**，Android/iOS 构建号 **34**。覆盖安装并保留原数据目录，不要先卸载或清除配置；Android 沿用原签名，iOS 保留正式应用标识，仍需使用自己的签名身份安装。浏览器在网关升级后刷新；建议手机 App 同步更新以获得完整终端体验。

发布包覆盖 macOS Apple Silicon / Intel、Windows x64、实验性 Linux x64 / ARM64、Android，以及需自行签名的 iOS IPA/源码包。Windows 的包内 ConPTY 不替换系统组件；Linux 使用安装包手动升级。使用 `SHA256SUMS.txt` 校验下载。

### English

v2.1.2 focuses on mobile and Web terminals: direct input, Chinese composition, touch scrolling, font sizing and reconnection, together with complete Windows terminal components and mouse interaction support.

#### Features and improvements

- **Direct terminal input:** enabled by default on mobile and wide-screen Web, with optional Compose & send mode. Improve keyboard activation, focus, Chinese composition and cursor visibility.
- **Enter and Tab:** a dedicated Enter button confirms commands and CLI menus. Direct mode forwards Tab to the current shell or CLI; compose mode supports common-prefix completion and candidate selection, including paths with Chinese characters or spaces.
- **Touch and mouse interaction:** improve touch scrolling in terminal CLIs such as OpenCode while retaining normal terminal scrollback. Forward supported mouse interaction without substituting history-navigation arrow keys for scrolling.
- **Smoother connections:** persistent duplex transport reduces request and queueing overhead; reconnect automatically to valid sessions after temporary disconnections. Remote echo still depends on actual network latency.
- **Independent terminal size:** use minus/plus controls from 6–24px, shared across terminals on the current device. Move the shell label to the footer to free content space.
- **Reading settings:** place theme and language first; expand text size to 10–32px and code size to 8–28px.

#### Fixes

- Fix mobile keyboards opening without delivering terminal input, and ineffective terminal focus in compose mode.
- Correct cell alignment for Chinese, Latin, bold and block characters, overlapping small fonts and uneven CLI sidebar backgrounds.
- Keep terminal output inside its viewport after exiting an interactive CLI, resizing or showing/hiding the keyboard, without covering controls or the scrollbar.
- Correct UTF-8 terminal locale selection and automatic reconnection when returning to a terminal.
- Fix lost mouse signals in Windows 10 system ConPTY. Official Windows installers and ZIPs contain all required ConPTY files, without manual copying or system-component replacement.
- Fix installer extraction compatibility that omitted some Windows terminal components.

#### Updating

Desktop and mobile version **2.1.2**, Android/iOS build **34**. Install over the existing app and retain its data directory. Android keeps the existing signing identity; iOS retains the official bundle IDs and requires your own signing. Refresh Web pages after updating the gateway, and update the mobile app for the complete terminal experience.

Packages cover Apple Silicon/Intel macOS, Windows x64, experimental Linux x64/ARM64, Android and self-signed iOS. Bundled ConPTY does not replace Windows system components. Linux uses manual package upgrades. Verify downloads with `SHA256SUMS.txt`.

---

## v2.1.1 · 模型与账号体验、草稿保存及文件定位

v2.1.1 改善 Codex、Claude 和 DeepSeek Harness 的账号与模型操作，减少重复加载，并补齐手机与 Web 的草稿保存、文件定位和导航体验。

### 新增与优化

- **统一账号与模型界面**：三个客户端采用一致的账号卡片和模型选择布局。当前账号卡片底部提供“查看可用模型”、用量更新时间及刷新；模型列表单独显示上次成功更新时间。
- **模型目录缓存**：优先显示缓存；手动刷新、切换接入或网关运行期间每 12 小时更新。按电脑、客户端、账号和有效接入配置隔离；失败保留原目录，不把失败时间当成成功更新时间。
- **API 与 CLI 模型查询**：补齐可核验的环境变量接入及 SSH CLI 上游目录，保留上游或原生运行时提供的具体模型和思考强度。Claude 账号模型查询不再要求先连接 Desktop；不支持的能力会说明原因，不编造型号或推理选项。
- **保留未发送草稿**：手机与 Web 切换聊天、客户端或电脑后，恢复对应输入草稿；按网关、账号与会话隔离，确认发送后清除。
- **更快定位文件**：从聊天链接定位文件或文件夹时平滑滚动到目标，并高亮 3 秒；用户滚动可以中止自动定位。左上角返回直接回聊天列表，文件区的上级目录与系统返回继续保留层级导航。
- **工具截图**：可查看工具返回的截图，并通过显示设置控制预览；限制预览体积及缓存占用。
- **更新与绑定选择**：网关及手机 App 可跳过当前版本的自动提醒，手动检查仍可更新；修改网关密码时可选择保留仍有效的手机绑定。

### Bug 修复

- 修复 Windows 账号切换或恢复时，配置文件被短暂占用导致操作中断；持续占用仍会报错并保留原文件。

- 修复 Codex 当前账号模型列表长时间停留在读取中、Claude 模型设置重复请求，以及账号切换后旧模型结果覆盖新接入的问题。
- 降低账号面板无必要的高频刷新，修复模型列表滚动时自动回到顶部。
- 修复快速从 Codex 滑到 DeepSeek Harness 时被拉回 Claude；Claude/DSH 重进列表优先展示缓存，再同步最新内容；统一筛选框样式。
- 修复非图片附件的显示与上下文信息、ChatGPT 登录经过自定义网关路由时的身份保留，并限制工作台启动资源并发。
- 修复 iOS 场景生命周期及通知跳转重试，避免启动或恢复期间丢失待处理跳转。
- 加强模型目录缓存身份隔离，修复网关直接查询上游模型目录时的环境凭据误用。

### 贡献者

- [@qybgh](https://github.com/qybgh) — [PR #38](https://github.com/try2love/codex-mobile-bridge/pull/38)：非图片附件显示与上下文修复。
- [@heiqiu47](https://github.com/heiqiu47) — 采纳 [PR #40](https://github.com/try2love/codex-mobile-bridge/pull/40) 中的账号卡片、模型选择和模型目录兼容改进，并适配到当前多客户端界面；不包含重置预测功能。
- [@Lovest20018](https://github.com/Lovest20018) — [PR #42](https://github.com/try2love/codex-mobile-bridge/pull/42) 的启动资源并发控制，以及 [PR #43](https://github.com/try2love/codex-mobile-bridge/pull/43) 的 ChatGPT 路由身份修复。
- [@RigerWu](https://github.com/RigerWu) — [PR #44](https://github.com/try2love/codex-mobile-bridge/pull/44)：工具截图预览、显示控制与缓存限制，以及 iOS 场景生命周期和通知跳转改进。

### 升级

网关与手机 App 均为 **2.1.1**，Android/iOS 构建号 **33**。支持 macOS Apple Silicon / Intel、Windows x64、实验性 Linux x64 / ARM64、Android，以及需自行签名的 iOS IPA/源码包。Linux 的 Claude 接入使用 Claude Code CLI；Claude Desktop 自动连接支持 macOS / Windows。

覆盖安装并保留原数据目录，避免先卸载或清除数据；Android 沿用原签名，iOS 请使用相同签名身份和 Bundle ID。浏览器在网关升级后刷新，共享中继部署同步更新服务。使用 `SHA256SUMS.txt` 校验下载。

### English

v2.1.1 improves account and model controls across Codex, Claude and DeepSeek Harness, reduces repeated loading, and preserves drafts while making files easier to locate on mobile and Web.

#### Features and improvements

- **Consistent accounts and models:** matching account cards and model pickers across clients. The current account footer contains available models, quota update time and refresh; model catalogs show their own last successful update time.
- **Cached model catalogs:** show cached results first, update on manual refresh or access changes, and refresh every 12 hours while the gateway runs. Keep computers, clients, accounts and effective access configurations separate; retain the last successful catalog after a failed refresh.
- **API and CLI discovery:** query upstream catalogs for verifiable environment-based access and SSH CLI, preserving model IDs and reasoning options supplied by the upstream or native runtime. Claude account catalogs no longer require Desktop to be connected. Unsupported capabilities are explained rather than guessed.
- **Saved drafts:** restore unsent text when switching chats, clients or computers, scoped to gateway, account and conversation. Clear drafts after confirmed sends.
- **File location and navigation:** smoothly reveal a linked file or folder and highlight it for three seconds; user scrolling can interrupt. The top-left Back button returns directly to the chat list; folder-parent controls and system Back retain hierarchical navigation.
- **Tool screenshots:** display tool-returned screenshots with preview controls and bounded preview/cache sizes.
- **Update and pairing choices:** skip automatic reminders for an exact release on desktop and mobile while retaining manual updates. Choose whether valid phone bindings survive a gateway password change.

#### Fixes

- Retry brief Windows file-sharing conflicts during account changes or recovery; persistent failures still report an error and preserve the original file.

- Fix stuck Codex account model loading, repeated Claude model requests and stale catalog responses after switching access.
- Remove unnecessary frequent account refreshes and preserve model-list scroll position.
- Prevent fast client swipes from jumping back to Claude; restore cached Claude/DSH lists before background updates and unify filter styles.
- Fix non-image attachment visibility/context and ChatGPT identity behind custom gateway routing; bound workspace startup resource concurrency.
- Handle iOS scene lifecycle and retry pending notification navigation during startup or resume.
- Strengthen model cache identity isolation and fix gateway environment credentials being used for direct upstream model-catalog HTTP requests.

#### Contributors

- [@qybgh](https://github.com/qybgh), [#38](https://github.com/try2love/codex-mobile-bridge/pull/38): non-image attachment visibility and context.
- [@heiqiu47](https://github.com/heiqiu47), selected work from [#40](https://github.com/try2love/codex-mobile-bridge/pull/40): account cards, model selection and catalog compatibility, adapted to the current multi-client UI. Reset predictions are not included.
- [@Lovest20018](https://github.com/Lovest20018), [#42](https://github.com/try2love/codex-mobile-bridge/pull/42) and [#43](https://github.com/try2love/codex-mobile-bridge/pull/43): bounded startup resource loading and ChatGPT routing identity.
- [@RigerWu](https://github.com/RigerWu), [#44](https://github.com/try2love/codex-mobile-bridge/pull/44): tool screenshots, display controls, bounded caches, iOS scenes and pending notification navigation.

#### Updating

Desktop and mobile version **2.1.1**, Android/iOS build **33**. Packages cover Apple Silicon/Intel macOS, Windows x64, experimental Linux x64/ARM64, Android and self-signed iOS. Linux uses Claude Code CLI; automatic Claude Desktop connection supports macOS and Windows.

Install over the existing app and retain its data directory. Android keeps its signing identity; iOS requires the same signing identity and Bundle ID to retain data. Reload Web pages and update shared-relay deployments. Verify downloads with `SHA256SUMS.txt`.

---

## v2.1.0 · CLI 接入、文件阅读与连接体验

v2.1.0 将 Codex CLI 与 Claude Code CLI 纳入手机和网页工作台，并改善已有 HTTPS 入口、文件阅读与多客户端连接。感谢通过 Issues 反馈使用体验。

### 新增功能

- **Codex CLI 会话**：发现并阅读本机或 SSH 上已有聊天；原终端关闭后，可显式点击“继续会话”恢复。支持从已知项目目录新建聊天、读取后续回复，并在原生运行时提供的范围内操作模型、推理强度、Skill、权限、计划模式、审批和 Goal。
- **Claude Code CLI 会话**：在本机或 SSH 上阅读历史、恢复已关闭的聊天，从已有项目新建聊天，并使用模型、权限、Skill、上传、审批和中断。各会话沿用执行端配置和工作目录，不接管其他终端中仍在运行的 Claude 进程。
- **独立 CLI 账号配置**：Codex 与 Claude 分别管理 CLI 接入、模型查询与连通性检查；桌面账号切换可选择同步本机 CLI，并分别显示结果。SSH 保留远端配置。
- **已有 HTTPS 入口**：可接入已有穿透或反向代理的 HTTPS 根地址，包括自定义端口；提供固定入口检测和配置引导。详见[配置说明](https://github.com/try2love/codex-mobile-bridge/blob/v2.1.0/docs/external-tunnel.md)。
- **文件阅读**：源码高亮、行号、复制和换行；PDF 连续滑动、缩放、文字选择与全屏；自包含 HTML 的隔离预览和源码切换。

### 体验优化

- Codex 列表按本机与各 SSH 主机逐步呈现，较慢的主机不阻塞已经读到的聊天；失败主机保留已有列表。Claude Desktop 与 CLI 混合列表按实际时间排序，来源标签持续显示在日期上方；客户端切换滑动时列表与标签布局更稳定。
- iOS Safari 保留原有页面布局，修复输入时的大面积空白及滚动抖动。弹窗可点击外部背景关闭。
- Claude 初始化在已确认提交后更早显示连接进度；Windows 与 macOS 的 Console 初始化减少多余等待。Claude 的额度改为手动查询，保留上次成功结果与时间。
- SSH 连接诊断可复制摘要或导出脱敏报告；文件目录逐级返回、全屏先退出，PDF 切换标签后保留阅读位置。所有客户端停用后，网关仍可独立启动和管理。

### Bug 修复

- 修复 Windows 连续终端子进程输出与 Ctrl+C，保留扩展路径中的项目工作目录；CMD 跨盘切换说明给出完整 `cd /d` 示例。
- 修复当前 DeepSeek Harness 主机记录在不同换行格式下的识别；修复 Claude Desktop 普通退出的会话归属判断、首次 Windows 初始化时的错误交接，以及重连与初始化期间的请求状态。
- 修复 Claude Desktop / CLI 混合日期排序，以及 Claude Code CLI 恢复时合成模型名覆盖真实模型的问题；已退出的旧版 Claude Code 写入者可在确认退出后恢复，身份不明的进程仍受保护。
- 修复固定 HTTPS 入口检测后的旧错误残留，并减少 PDF 快速翻阅、缩放时的闪烁。

### 升级说明

提供 macOS Apple Silicon / Intel、Windows x64、实验性 Linux x64 / ARM64、Android APK、iOS 未签名 IPA 和源码包。建议网关与手机 App 一起更新；浏览器用户更新网关后刷新页面，共享中继部署也需同步更新中继服务。Android 请覆盖安装以保留电脑列表和绑定，不要先卸载；iOS 需自行签名，并以相同签名身份覆盖安装以保留 App 数据。可用 `SHA256SUMS.txt` 校验下载。

CLI 需要执行端已安装并配置对应原生程序。Linux 支持 Claude Code CLI，Claude Desktop 自动连接仍只支持 macOS / Windows。PDF 在线预览上限 **20 MiB**，还受普通点击下载限额约束；源码与 HTML 预览支持 **512 KiB 以内 UTF-8 文本**。HTML 预览面向自包含文件，不访问外部网络或网关登录信息。

### English

v2.1.0 brings Codex CLI and Claude Code CLI chats to mobile and Web, together with existing HTTPS entry support, file reading, and more reliable multi-client connections.

#### Features

- **Codex CLI chats:** discover and read local or SSH history, explicitly resume after the original terminal closes, and create chats in known project folders. Supported native runtimes provide model/effort, Skills, permissions, plan mode, approvals and Goals.
- **Claude Code CLI chats:** read history, resume closed chats, create chats in known local or SSH projects, and use available models, permissions, Skills, uploads, approvals and interrupt. The execution host retains its configuration and working directory; live writers in other terminals are not taken over.
- **Separate CLI account settings:** manage Codex and Claude CLI access independently, query available models, test connectivity, and optionally sync a desktop account switch to the local CLI with separate results. SSH hosts retain their own settings.
- **Existing HTTPS tunnels and proxies:** add a managed HTTPS root URL, including a custom port, and check the fixed entry. See the [setup guide](https://github.com/try2love/codex-mobile-bridge/blob/v2.1.0/docs/external-tunnel.md).
- **File reading:** highlighted source with line numbers, copy and wrapping; continuous PDF scrolling, zoom, text selection and fullscreen; isolated preview and source mode for self-contained HTML.

#### Improvements

- Render Codex chat rows progressively as local and SSH hosts respond. Sort mixed Claude Desktop/CLI chats by actual recency and keep source labels visible above dates. Stabilize badges and the client-swipe layout.
- Preserve the original iOS Safari layout and fix large blank areas and scroll jitter while typing. Dismiss dialogs by tapping their backdrop.
- Show Claude connection progress after verified initialization submission and avoid redundant Console waits on Windows and macOS. Query Claude quota on demand while retaining the last successful result.
- Add copy/export SSH diagnostics, preserve file and PDF reading position, and keep the gateway manageable when every client integration is disabled.

#### Fixes

- Restore Windows continuous-terminal child output and Ctrl+C, preserve project cwd for extended local paths, and document a complete `cd /d` drive-switch example.
- Recognize the current DeepSeek Harness host across LF/CRLF records. Correct Claude Desktop quit ownership checks, first-time Windows initialization handoff, and request state during reconnect and initialization.
- Correct mixed Claude Desktop/CLI date sorting and prevent a synthetic model name from replacing the real Claude CLI model on resume. Resume legacy Claude writers only after their exit is confirmed.
- Clear stale fixed-HTTPS check errors and reduce flashes during rapid PDF navigation and zoom.

#### Updating

Packages cover Apple Silicon/Intel macOS, Windows x64, experimental Linux x64/ARM64, Android APK, unsigned iOS IPA and source. Update the gateway and mobile apps together; reload browser pages and update shared-relay deployments. Install Android over the existing app to retain saved computers and pairing. Sign and install iOS with the same signing identity to retain app data. Verify downloads with `SHA256SUMS.txt`.

The execution host needs its native CLI installed and configured. Linux supports Claude Code CLI; Claude Desktop automatic connection remains limited to macOS and Windows. PDF previews are capped at **20 MiB** and the ordinary-download limit; source/HTML previews accept **UTF-8 text up to 512 KiB**. HTML previews are self-contained and cannot access external networks or gateway sign-in data.

---

## v2.1.0-preview.1 · CLI 接入、已有 HTTPS 入口与阅读体验

这是 v2.1.0 的首个预览版，欢迎体验并通过 [Issues](https://github.com/try2love/codex-mobile-bridge/issues) 反馈问题和建议。稳定版继续保留 v2.0.3。

### 新增功能

- **Codex CLI 会话**：在手机与 Web 发现和阅读已有 CLI 聊天，原终端关闭后也可点击“继续会话”恢复；支持从已有本机或 SSH 项目目录新建 CLI 聊天。终端后续回复可持续同步阅读，每轮回复按原始记录显示模型。
- **CLI 完整操作**：Codex CLI 支持模型与推理强度、Skill、普通/计划模式、权限切换、审批与中断；兼容的本机和 SSH 原生 CLI 支持 Goal 的创建、暂停、修改、恢复与关闭。
- **Claude Code 本机与 SSH 接入**：支持历史阅读、已关闭会话恢复、新建聊天、发送消息、模型与权限切换、Skill、文件上传、审批及中断，沿用执行端的配置与工作目录。
- **独立 CLI 账号配置**：Codex 与 Claude 在各自账号管理中配置 CLI，支持查询上游模型和测试连通性。桌面账号切换可选“同时应用到本机 CLI”，分别显示生效结果；SSH 保留各服务器自己的配置。
- **已有穿透 / 反向代理入口**：填写已有 HTTPS 根地址即可接入，支持自定义端口；网络连接方式默认展开，并提供固定入口检测和更清晰的配置引导。详见[配置说明](https://github.com/try2love/codex-mobile-bridge/blob/v2.1.0-preview.1/docs/external-tunnel.md)。
- **文件阅读**：源码增加高亮、行号、复制与自动换行；PDF 支持连续滑动、双指缩放、文字选择和全屏，电脑保留翻页与缩放按钮；自包含 HTML 可预览内联交互、动画并切换源码。

### 体验优化

- 根据实际会话类型显示筛选与日期上方的类型标签；对齐 Codex 与 Claude 列表高度，Claude 上下文使用可点击查看详情的圆环。
- 客户端状态在后台更新，保留已有列表；CLI 短暂断线保留草稿与 Skill 选择。
- 设置中提供“SSH 连接诊断”，支持复制摘要和导出脱敏报告；顶部同一 SSH 故障可关闭。
- Claude 额度改为主动点击查询，显示上次成功查询时间，查询失败保留原结果。
- 文件描述与下载、复制、全屏操作并排；目录返回先回上一级，全屏返回先退出预览。PDF 切换标签与全屏时保留阅读位置。

### Bug 修复

- 修复 Windows Codex 保存历史与冷恢复中的长路径识别问题，以及已退出的旧版 Claude Code 会话被误判占用的问题；改善 Windows UTF-8 读取与 Linux 进程识别。
- 修复 CLI 后台读取短暂超时导致有效连接丢失的问题，改善 Goal 运行后的连接恢复。
- 修复固定 HTTPS 入口检测成功后仍显示上一次错误的问题；切换入口后清除旧结果。
- 减少 PDF 快速翻阅、缩放和邻页回看时的黑屏与闪烁，保留已渲染画面直到替换完成。

### 安装与使用

本次提供 macOS Apple Silicon / Intel、Windows x64、Linux x64 / ARM64、Android APK、iOS 未签名 IPA 和源码包。建议网关与手机 App 一起更新，浏览器用户更新网关后刷新页面；共享中继部署也需同步更新中继服务。Android 覆盖安装以保留数据，iOS 需自行签名。下载可用 `SHA256SUMS.txt` 校验。

CLI 需要执行端已安装并配置相应原生程序；不会接管其他终端仍在运行的 Claude 会话。PDF 在线预览上限为 **20 MiB**，同时受当前普通点击下载限额约束；源码与 HTML 预览支持 **512 KiB 以内 UTF-8 文本**，更大文件可下载打开。HTML 预览面向自包含文件，不开放外部网络与网关登录信息。

### English

This is the first v2.1.0 preview. Try the new features and share feedback through [Issues](https://github.com/try2love/codex-mobile-bridge/issues). v2.0.3 remains the stable release.

#### New features

- **Codex CLI chats:** discover and read saved CLI chats on mobile and Web, resume after the original terminal closes, and create chats in known local or SSH project folders. Follow later terminal-written replies and show each reply's recorded model.
- **CLI controls:** model/effort, Skills, default/plan modes, permissions, approvals and interrupt. Compatible local and SSH native Codex CLI runtimes support creating, pausing, editing, resuming and clearing Goals.
- **Local and SSH Claude Code:** read history, resume closed chats, create chats, send messages, select models and permissions, use Skills, upload files, handle approvals and interrupt, preserving the execution environment's configuration and directory.
- **Separate CLI account settings:** configure Codex and Claude independently, list upstream models and test connectivity. Desktop account changes can optionally apply to local CLI, with separate results; SSH hosts keep their own configuration.
- **Existing tunnels / reverse proxies:** enter an existing HTTPS root URL, including a custom port. Connection options open by default, with fixed-entry checks and clearer guidance. See the [setup guide](https://github.com/try2love/codex-mobile-bridge/blob/v2.1.0-preview.1/docs/external-tunnel.md).
- **File reading:** syntax highlighting, line numbers, copying and wrapping for source; continuous scrolling, pinch zoom, text selection and fullscreen for PDFs, with page/zoom buttons on desktop; inline interactions and source view for self-contained HTML.

#### Improvements

- Show chat-type filters and labels above dates when relevant; align Codex/Claude lists and use a tappable context ring for Claude.
- Refresh client status in the background while retaining the list; preserve CLI drafts and selected Skills across brief disconnects.
- Add **SSH diagnostics** with copy/export and dismissible recurring SSH errors.
- Query Claude quota on demand, displaying the last successful query time and retaining results if a refresh fails.
- Place file actions beside the description, navigate Back through parent folders, exit fullscreen first and retain PDF reading position across tabs and fullscreen.

#### Fixes

- Fix Windows Codex extended paths in saved history and cold resume, and false occupied-state detection for exited legacy Claude Code sessions; improve Windows UTF-8 reading and Linux process identification.
- Retain valid CLI connections across brief history-read timeouts, including after Goal execution.
- Replace stale fixed-HTTPS errors after successful checks and clear old results when the entry changes.
- Reduce PDF flashes during rapid navigation and zoom by retaining rendered pages until replacements are ready.

#### Installation and usage

Packages cover Apple Silicon/Intel macOS, Windows x64, Linux x64/ARM64, Android APK, unsigned iOS IPA and iOS source. Update the gateway and mobile apps together; browser users reload after updating the gateway. Update shared-relay deployments as well. Install Android over the existing app to retain data; iOS requires your own signing. Verify downloads with `SHA256SUMS.txt`.

The execution host needs its native CLI installed and configured. Live Claude chats in another terminal are not taken over. PDF previews are capped at **20 MiB** and the ordinary-download limit; source/HTML previews accept **UTF-8 text up to 512 KiB**. Download larger files to open elsewhere. HTML previews are self-contained, without external network access or access to gateway sign-in data.

---

## v2.0.3 · 手机更新、第三方通知与界面优化

- **Android 应用内更新**：检查新版、查看更新说明，在 App 内下载 APK 并交给系统安装器。安装前校验大小和 SHA-256；完成下载后，即使离开 App 授予安装权限或重新打开 App，也可继续安装或保存 APK。
- **更新下载方式自己选**：可选「手机下载」或「电脑下载」。手机无法查询 GitHub 时可通过当前已登录网关查询；选择电脑下载后，由电脑下载并校验，再传给手机安装。下载失败可重新选择方式，或通过「GitHub ↗」在浏览器下载对应 APK，不会自动替换用户选定的下载方式。
- **手机与 Web 配置第三方通知**：从设置或聊天列表进入「第三方通知」，选择 **Bark（iPhone）、ntfy（Android）或 PushPlus（微信）**，分别配置、保存和测试；与电脑网关共用配置，也可修改通知跳转地址、标题显示及网关入口通知。该配置入口用于直连网关，共享中继保留原有权限范围。
- **搜索与筛选更紧凑**：搜索框始终可见，显示「搜索 / Search」；各选择框按当前内容分配宽度，其余空间留给搜索。精简英文按钮，改善手机横屏、平板和展开折叠屏上的 Claude、Codex、DSH 列表布局。
- **聊天列表减少干扰**：Claude 与 DSH 支持手动下拉刷新，保留搜索、筛选和阅读位置；移除常驻的读取与连接成功提示，恢复成功后清除过期错误，连接失败仍提供说明和重试入口。修复刷新失败提示持续停留的问题。
- **设置与工作台更清楚**：底部 App 图标开关、应用管理与第三方通知入口并列，兼顾中英文窄屏显示；文件传输保存按钮明确说明用途，修复未打开设置时遗留「请登录」提示的问题。关闭当前工具标签时切换到可用标签，避免不必要地退出分屏。
- **手机连接恢复**：Android/iOS 安全保存仍有效的扫码绑定凭据，WebView 登录状态丢失时尝试恢复；不保存网关密码，退出、移除电脑或撤销绑定后不再恢复。改善网关登录会话隔离、Claude 已初始化连接的重连入口，以及 macOS Claude 初始化时长 Console 输入的核验与连接效率。

### 致谢

感谢 [@SevenPwZ（des1re）](https://github.com/SevenPwZ) 在 [PR #32](https://github.com/try2love/codex-mobile-bridge/pull/32) 中贡献 Android 应用内更新。本版在该贡献基础上整合电脑协助下载、下载方式选择与安装恢复优化。

### 升级说明

建议电脑网关与 Android/iOS App 一起更新至 v2.0.3，以使用完整的通知配置、绑定恢复和更新改进。网页用户更新网关后重新加载页面即可。旧 Android 版本首次升级可下载 APK 覆盖安装，不要先卸载；后续更新可使用新版应用内更新。电脑协助下载需要配套网关，电脑仍须能访问 GitHub；仅更新手机时也可继续使用手机直连下载。iOS IPA 仍需自行签名，另附 Xcode 源码包；Linux 仍为实验性支持，使用安装包手动升级。正式下载文件可用 `SHA256SUMS.txt` 校验。

### English

- **Android in-app updates:** check releases, read notes, download the APK and open the system installer. Verify size and SHA-256 before installation. Keep a completed download available for installation or export after granting install permission or reopening the app.
- **Choose the download route:** download on the phone or let the signed-in computer gateway download, verify and transfer the APK. Release lookup can use the gateway if the phone cannot reach GitHub. Failed downloads offer route selection and a browser link to the matching APK; they do not silently switch the chosen route.
- **Third-party notifications on mobile and Web:** open **Push alerts**, select **Bark for iPhone, ntfy for Android or PushPlus for WeChat**, then configure, save and test that channel. Settings are shared with the desktop gateway, including notification links, title visibility and gateway address notifications. Configuration is available through direct gateway connections; shared-relay permissions are unchanged.
- **Compact search and filters:** keep Search visible, size selectors to their selected text and give the remaining width to search. Shorter English labels and consistent list layouts improve landscape phones, tablets and unfolded devices.
- **Quieter chat lists:** add manual pull-to-refresh to Claude and DSH, retain filters and reading position, remove persistent loading/connected messages and clear stale errors after recovery. Connection failures still show actionable messages and retry controls.
- **Clearer settings and workbench behavior:** place app-icon visibility, Apps and Push alerts together with narrow-screen English support. Clarify the file-transfer save action and prevent stale sign-in messages in unopened settings. Closing the active tool tab selects an available tab without unnecessarily leaving split view.
- **Connection recovery:** securely retain valid scanned-device credentials on Android/iOS and try to restore lost WebView sign-in state without storing the gateway password. Sign-out, removal and revocation stop recovery. Improve gateway session isolation, reconnection to initialized Claude sessions and long Console input verification during macOS Claude setup.

Thanks to [@SevenPwZ (des1re)](https://github.com/SevenPwZ) for Android in-app updates in [PR #32](https://github.com/try2love/codex-mobile-bridge/pull/32). This release builds on that contribution with gateway-assisted downloads, explicit download choices and installation recovery improvements.

Update both the gateway and mobile app for all improvements; reload browser pages after the gateway update. Older Android versions can install the APK over the existing app once, then use in-app updates. Computer-assisted downloads require a compatible gateway and computer access to GitHub. The unsigned iOS IPA requires your own signing; Linux remains experimental with manual package upgrades. Verify published downloads with `SHA256SUMS.txt`.

---

## v2.0.2 · 文件兼容与聊天列表体验优化

- **聊天列表更连贯**：Codex 列表滚动接近底部时自动加载后续聊天，移除常驻“加载更多”按钮。下拉刷新提示不再挤压列表，手势跟随与回弹更顺滑，成功提示更快收起；内容未变化时保留已有列表节点和阅读位置。
- **Windows 文件链接更可靠**：兼容盘符、反斜杠、file URL 和长路径前缀；同一文件的不同引用共用下载入口。继续使用现有工作区授权与可配置下载上限。
- **手机下载后直接打开**：Android 和 iOS 可通过系统支持的应用打开已下载文件，同时保留保存入口；系统区域颜色随当前页面变化。
- **跨平台登录自启**：Windows、macOS 和已安装的 Linux 桌面包可在高级设置中启用。Windows/macOS 登录后收起控制面板，macOS 可从菜单栏或 Dock 恢复；Linux 保持窗口可见，AppImage 使用原文件路径。
- 保留 v2.0.1 的 macOS 异常应用 plist 扫描修复。

感谢 [@heiqiu47](https://github.com/heiqiu47) 在 [PR #24](https://github.com/try2love/codex-mobile-bridge/pull/24) 中贡献的文件兼容、手机文件打开、系统栏与登录自启改进。本版按现有 main 的文件与认证边界整合，并扩展跨平台适配。

**升级**：建议网关与手机 App 一起更新至 v2.0.2，以使用完整改进。聊天列表优化由网关提供，升级后重新加载页面即可。Android 覆盖安装以保留已保存电脑与登录；iOS IPA 仍需自行签名，另附 Xcode 源码包。Linux 仍为实验性支持，请保留数据目录后手动安装。下载文件可用 `SHA256SUMS.txt` 校验。

### English

- Load more Codex chats automatically near the bottom, remove the persistent load-more button, and make pull-to-refresh smoother with a shorter success notice. Keep unchanged list nodes and reading position.
- Improve Windows drive paths, backslashes, file URLs and long-path aliases while retaining workspace authorization and configurable download limits.
- Open downloaded files through supported system apps on Android and iOS, retain Save, and match system-area colors to the current page.
- Add opt-in login startup for Windows, macOS and installed Linux desktop packages. Windows/macOS hide the control panel on login; Linux keeps it visible. macOS provides a menu-bar entry, and AppImage startup uses its original file path.
- Retain the v2.0.1 macOS malformed-plist discovery fix.

Thanks to [@heiqiu47](https://github.com/heiqiu47) for [PR #24](https://github.com/try2love/codex-mobile-bridge/pull/24). Update both the gateway and mobile app for all improvements. Install Android over the existing app; the unsigned iOS IPA requires your own signing. Linux remains experimental. Verify downloads with `SHA256SUMS.txt`.

---

## v2.0.1 · 修复 macOS 客户端扫描中断

- 修复 macOS 扫描应用时，某个应用的 `Info.plist` 存在 XML 格式错误，导致整轮客户端发现中断、已启用客户端无法继续自动接入的问题。
- 遇到这类异常应用时跳过该候选，继续发现其他客户端，并在网关日志中记录具体文件路径和解析原因，便于定位。
- 受影响的 macOS 用户建议更新电脑端网关；已有账号、会话与连接配置无需重新设置。

## v2.0.0 · 从手机聊天到多客户端远程工作台

v2.0.0 将 v1.4.0 的 Codex 手机网关扩展为 **Codex、Claude Desktop、DeepSeek Harness 的统一远程入口**。这次正式版汇总整个 v2 预览周期的工作台、手机 App、多客户端、网络连接和平台适配改进。任务继续在原电脑或对应 SSH 服务器运行，已有会话的提供商、认证与工作目录保持归属。

### 三个客户端，各自的会话与配置

- **自动发现与接入**：网关扫描本机已安装的 Codex、Claude Desktop 和 DeepSeek Harness。无需先启动网关，即可检查安装与登录状态、管理接入；后续安装客户端后可重新扫描。只有配置就绪的应用才能启用，网关启动后再连接已启用的应用。
- **独立聊天列表**：按应用切换聊天，创建会话时直接归属当前应用；Claude Code 与 Cowork 分组并可折叠。网页和手机共用会话状态标识、重连入口及可用能力提示。
- **受保护的启停**：桌面、Web 和手机可管理已配置客户端。正常退出前检查运行任务、等待授权与待发送内容；任务状态不明时保留明确的恢复指引。退出选项区分仅停用手机接入、正常退出与二次确认的强制退出。
- **恢复已有连接**：改善 Claude 断线重连、隐藏窗口恢复、中文路径与目录信任提示；核验并恢复旧 Harness 接入，处理插件更新和残留实例。发送或授权结果未知时，不自动重放操作。

### 聊天与项目工作台

- **文件标签**：浏览本机或 Codex SSH 会话的项目文件，预览文本、Markdown 和图片，上传文件，在聊天文件链接与目录之间定位。普通点击先选择定位或下载，默认下载阈值为 20 MiB，可从网关、Web 或手机即时调整。
- **大文件与目录下载**：文件列表长按、右键或键盘菜单可明确下载文件及目录，不受普通点击阈值限制；目录打包为 ZIP。下载浮窗显示进度、速度和总量，支持暂停、继续、取消；原生手机使用磁盘下载，浏览器仍受站点存储和设备空间限制。
- **图片缩放**：聊天图片、发送前附件和工作区图片共用查看器。手机双指缩放、放大后拖动；电脑滚轮缩放与拖动；双击切换适应屏幕与两倍，支持 1–8 倍及恢复适应。关闭图片后保留草稿、阅读位置和文件标签。
- **连续终端**：终端保留工作目录、环境和交互状态，支持多行命令、停止、清屏与尺寸变化。macOS/Linux 使用 PTY，Windows 使用 ConPTY，并补齐跨盘 `cd` 的处理；关闭刚创建的终端时也回收其所属进程树，避免后台残留。
- **Git 面板**：查看变更、差异、提交历史图和分支；暂存、提交、切换分支、本地合并与中止合并。保留工作区检查与确认，不提供远程推送或历史重写。
- **Codex 侧边聊天与子智能体**：在工作台查看子智能体历史，创建临时侧边聊天，独立选择模型、推理、Skill、权限和附件；支持排队、补充任务、普通/计划模式与同网关多设备同步。侧边聊天在结束或网关重启后清除，暂不支持 SSH。
- **宽屏分屏**：电脑浏览器、平板与折叠屏可将工具标签放到右侧并调整宽度；窄屏恢复单栏，保留标签、草稿和阅读位置。Claude/DSH 按自身协议提供工具能力，不把 Codex 专属功能伪装成全部客户端可用。
- **上下文与权限**：Codex、Claude Code 和 DSH 在权限附近展示上游提供的上下文用量，点击查看已用量、容量及说明；未提供的数据显示未知。权限按钮显示当前模式，模型与推理选项依照客户端能力。Codex 支持不选择项目创建会话。

### 账号、API、额度与模型

- **按客户端管理**：桌面网关管理 Codex、Claude、DSH 各自的已保存账号或支持的 API 接入，提供导入、修改、重命名和删除。Web/手机展示当前应用的账号信息，可切换已保存接入；凭据的新增与编辑仍留在电脑端。
- **当前接入更清晰**：当前账号置顶并标记，额度和重置卡紧邻账号；切换前核验任务，必要时重启对应客户端，并保留恢复信息。
- **API 使用自己的模型**：Codex 模型选择器与账号页共用当前 API 上游目录，支持主动刷新及手动填写；修复切换 API 后仍用官方地址或旧 GPT 列表的问题，兼容 CC Switch 模型目录。能列出模型不代表第三方协议一定兼容。
- **查询节奏可控**：进入账号页自动查询，可见时每五分钟更新，手动查询立即执行并重新计时；保留上次成功值和时间，失败不把未知余额显示成零。
- **官方额度与重置卡**：查看官方账号额度、恢复时间及服务返回的订阅周期；可为任一已保存的 Codex 官方账号使用重置卡，无需先切换接入。确认页核对账号与到期时间，等待五秒后才可消费，结果不明时复用原请求标识。
- **客户端能力有别**：Claude 支持已登录配置及第三方网关配置，DSH 支持保存当前账号、管理官方 API Key 与查询可用余额，任意第三方提供商需在 Harness 配置；模型、推理和额度以客户端/上游实际返回为准。Codex Fast、重置卡及 Skills 不扩展为其他客户端的通用能力。

### Android、iOS 与手机网页

- **多台电脑与扫码保持登录**：App 保存多台电脑，支持重命名、删除、按最近访问排序和手动刷新在线状态。扫码建立可撤销的可信设备绑定，普通网页登录过期不再迫使手机反复输入密码。
- **更紧凑的聊天列表**：搜索、排序与归档入口收拢；功能栏位于应用切换栏上方。只有一个已启用应用时隐藏切换栏；更多菜单可隐藏底部图标。左右滑动切换应用默认开启，带拖动预览，也可关闭。
- **电脑卡片上的应用通知**：显示已启用应用的原始图标，网关按用户通知选择维护各应用未读数；点击图标直接进入该应用列表。列表加载成功后标记已读，其他应用及新到达提醒保留；已读不等于批准权限请求。
- **通知权限与来源**：首次打开申请通知权限，允许后默认使用横幅和声音，保留用户后续选择。Android 大图标与 iOS 图片附件标明来源应用；iOS 系统小图标仍属于 Bridge，不能逐条替换成其他 App。
- **原生交互修复**：修复 Android 应用图标跳转地址校验、重复更多菜单、输入换行、剪贴板、附件和返回导航等问题；iOS 与 Android 共用页面宿主适配，同时保留各自原生扫码、下载与系统返回逻辑。

### 远程连接与网关设置

- **固定 HTTPS · Tailscale**：检测官方客户端、读取固定 `.ts.net` 地址，支持公网 Funnel 与私有 Serve，连接随网关启停。Funnel 下手机无需安装 Tailscale；Serve 需要同一私有网络权限。首次登录、网络权限及 Funnel 授权由用户在官方界面完成。
- **自有服务器 + SSH**：保留普通用户 SSH 反向转发、主机指纹核验及固定入口检测。手机访问地址可留空并使用服务器公网 IP 的 HTTPS 地址，但服务器仍需已有 HTTPS 反代和与 IP 匹配的受信任证书；不会自动降级 HTTP。
- **保留多种入口**：局域网、内置 Cloudflare 临时 HTTPS、固定 Cloudflare Tunnel、Tailscale、自有服务器与 NAS/已有反代可按需配置。移除桌面端“自建中继 · 内测”邀请码入口，减少普通用户配置负担。
- **网络提示更准确**：Cloudflare 和 Tailscale 公网转发/中继可能经过境外节点，中国大陆直连可能较慢或超时；固定域名不保证国内速度。首次配置后应在实际 Wi-Fi 与蜂窝网络验证。
- **设置重新分区**：概览、客户端与接入、网络访问、登录与设备、消息通知、应用与维护各司其职；概览和客户端页均可启停网关。修复网关实际已启动却被界面误报超时的情况；文件传输设置独立保存，异步加载不再误报网关配置未保存并阻止启动。

### 安全、效率与平台维护

- **请求与文件边界**：加固 DSH 带认证请求的重定向限制；限制中继压缩请求，避免解压后体积绕过；保留登录、CSRF、同源图片入口和受控文件访问。Windows 补齐 junction/reparse point、`.git` 大小写及 Win32 路径别名检查。
- **减少重复工作**：同轮状态刷新共用进程扫描，相同只读请求合并；发送、授权、停止保持独立。后台暂停终端读取并保留 shell，回前台按游标补读；手机通知使用增量游标，离开前台停止巡检。
- **Windows 与 Ubuntu 实测分支整合**：吸纳 Windows 安装发现、进程退出、终端和路径边界调整；改进 Ubuntu 启动器识别、权限能力查询与侧边聊天权限确认。Linux 仍为实验性支持，Claude 自动连接仅限 macOS/Windows。
- **更清晰的源码结构**：共享业务、客户端协议、操作系统实现分别归入 `features`、`clients`、`platforms`；Web 宿主与宽窄布局独立，Android/iOS 保留各自原生入口，共用注入脚本只有一份。便于在目标系统上定向维护。
- **保留 v1.4.0 的基础能力**：登录保护、会话归属、原生 Fast、模型/Skill 独立加载、已安装 Skill 链接、图片路径规范化、临时隧道重试和签名更新检查继续保留。

### 安装、升级与能力边界

- **电脑端**：提供 macOS arm64/x64 DMG 与 ZIP、Windows x64 Setup 与 ZIP，以及实验性 Ubuntu x64/ARM64 DEB 与 AppImage。macOS 使用 ad-hoc 完整性签名、未公证；Windows 无发布者证书签名。没有 Windows ARM64 专用包。
- **升级网关**：macOS/Windows 可在“应用更新”查看正式版，或停止旧网关并退出后手动安装；保留原数据目录。Linux 手动升级。不要让两个网关同时操作同一套客户端与数据。
- **Android**：覆盖安装 APK 以保留电脑列表和登录，不要先卸载。**iOS IPA 未签名**，需自行签名；源码包包含 Xcode 工程，暂无 App Store/TestFlight 分发。使用 `SHA256SUMS.txt` 校验下载。
- **Claude**：接入 Code/Cowork，不包含普通 Chat。首次初始化或丢失连接后的重新初始化可能需要电脑解锁、辅助功能/开发者模式及目录信任确认；已有连接优先在后台复用。不能承诺从锁屏状态完成冷启动。Cowork 未提供可靠上下文用量时显示未知。
- **通知与在线状态**：普通手机包依靠前台同步，不保证后台、锁屏或被系统终止后的送达；可使用 Bark、ntfy、PushPlus。灵动岛在后台可能显示最后状态。电脑睡眠或离线时无法继续远程操作。
- **原版 Codex 更新**：Bridge 可查询支持渠道的版本并引导原生更新器/商店；安装资格与确认仍由原应用处理，不承诺完全无人值守升级。此入口与 Bridge 自身更新独立。
- 客户端内部接口可能随上游更新变化。平台打包、模拟协议检查与真实账号/模型执行是不同验证范围；没有设备耗电测量，不宣称具体续航提升。

### 致谢

感谢参与跨平台真机测试、反馈和贡献的用户。保留 [@qybgh](https://github.com/qybgh) 在 [#15](https://github.com/try2love/codex-mobile-bridge/pull/15) 中的更新交接贡献、[@702165405](https://github.com/702165405) 在 [#16](https://github.com/try2love/codex-mobile-bridge/pull/16) 中的模型目录兼容贡献，以及 MIT 项目 [coding-mobile](https://github.com/2389859005/coding-mobile) 对 Claude/Harness 接入的参考；相关许可与归属随源码保留。

---

### English · v2.0.0

v2.0.0 expands the v1.4.0 Codex mobile gateway into **one remote entry for Codex, Claude Desktop and DeepSeek Harness**. It brings the v2 preview workbench, mobile apps, client management, networking and platform improvements into the stable release. Tasks continue on their original computer or SSH host with their session ownership, provider, authentication and working directory preserved.

#### Clients and sessions

- Discover installed clients, inspect login/setup readiness and manage connections before starting the gateway. Rescan after installing a client. Starting the gateway connects enabled, configured applications.
- Keep separate application chat lists; create chats under the selected client. Claude Code and Cowork have collapsible groups. Share activity indicators, reconnect controls and capability-aware messages across Web and mobile.
- Manage configured clients from desktop, Web and mobile. Check running tasks, approvals and queued input before quitting. Distinguish disconnecting mobile access, a normal quit and an explicitly confirmed force quit.
- Improve Claude reconnection, hidden-window recovery, Unicode paths and trust guidance. Verify and restore existing Harness integrations, including plugin updates and stale processes. Never automatically replay an operation whose outcome is unknown.

#### Chat and workbench

- Browse project files, preview text/Markdown/images, upload and locate chat-linked files in their folder. Ordinary downloads use a live configurable threshold, 20 MiB by default; larger links offer location first.
- Explicit long-press/right-click downloads allow files and ZIP folders above that threshold. A floating panel shows progress, speed and size with pause, resume and cancel. Native apps stream to disk; browser downloads remain subject to browser storage and device space.
- Zoom chat images, pending attachments and workspace images with pinch, wheel, drag or double-click. Scale from fit-to-screen to 8× and retain drafts, reading position and tabs when closing.
- Use persistent terminals with interactive shell state, multi-line input and resizing. macOS/Linux use PTY; Windows uses ConPTY with cross-drive `cd` handling; closing a newly created terminal also reaps its owned process tree.
- Review Git changes, diffs, commit graphs and branches; stage, commit, switch and locally merge branches. Dirty-worktree checks remain; remote push and history rewriting are not exposed.
- Codex temporary side chats support independent model/reasoning/Skills/permissions, attachments, queued input and Default/Plan modes. View saved subagent history. Side chats are cleared on end or gateway restart and do not support SSH.
- Move tool tabs into resizable split panes on wide browsers, tablets and unfolded phones. Smaller layouts retain drafts, tabs and reading position. Claude/DSH expose capabilities their protocols actually support, rather than claiming all Codex-specific tools.
- Show upstream context usage beside permissions for Codex, Claude Code and DSH, with a detail popover; unavailable usage remains unknown. Show current permission mode and supported model/reasoning choices. Create a Codex chat without selecting a project.

#### Accounts, models and usage

- Desktop manages each client's saved accounts or supported API connections, including import, editing, renaming and removal. Web/mobile show the selected client's information and can switch saved connections; credential creation/editing stays on desktop.
- Keep the active connection first with quota/reset credits beside the account. Verify tasks before switching, restart the appropriate client when needed and retain recovery information.
- Codex's model picker follows the active API provider. Refresh the upstream catalog or enter models manually; fix stale official API routing and GPT lists after switching, and retain CC Switch catalog compatibility. Listing a model does not prove third-party protocol compatibility.
- Fetch account data on opening, then every five minutes while visible; manual refresh runs immediately and resets the timer. Preserve successful values/timestamps on errors instead of showing unknown balances as zero.
- Use reset credits for any saved Codex official account without switching it active. Review the account/expiry and wait five seconds before confirmation; reuse the operation ID after an uncertain result. Subscription dates and balances reflect available upstream data.
- Claude supports saved login and third-party gateway configurations; DSH supports saved sign-ins, official API keys and queryable balances; arbitrary third-party providers must be configured in Harness. Quota, model and reasoning availability vary. Codex Fast, reset credits and Skills are not advertised as universal client features.

#### Mobile experience and notifications

- Save multiple computers, rename/remove them, sort by recent access and refresh reachability. QR pairing creates a revocable trusted-device binding that outlives ordinary browser login expiry.
- Compact search/sort/archive controls and application navigation. Hide the app bar when only one client is enabled, or collapse it from More. Swipe switching is enabled by default, has a visual drag preview and can be disabled.
- Computer cards show enabled app icons and gateway-maintained unread counts filtered by notification preferences. Open an application's list directly from its icon; acknowledge loaded notifications without clearing other apps, newly arriving events or pending approvals.
- Request notification permission on first launch and default to banners/sound after approval, while retaining user preferences. Android large icons and iOS attachments identify the source app; iOS retains Bridge's system app icon.
- Fix Android app-icon navigation URL validation, duplicate native menus, newlines, clipboard actions, attachments and back navigation. iOS/Android share host adaptation while retaining native scanning, downloads and navigation.

#### Networking and desktop organization

- **Tailscale HTTPS:** discover the official client and fixed `.ts.net` address, select public Funnel or private Serve, and run the entry with the gateway. Public Funnel needs no phone-side Tailscale installation; Serve requires authorized tailnet access. Login, system permissions and first authorization remain with Tailscale.
- **Own server + SSH:** retain ordinary-user reverse forwarding, host-key checks and endpoint verification. A blank phone address may use the server's public IP over HTTPS, provided the server already has HTTPS reverse proxying and a trusted certificate for that IP. No automatic HTTP downgrade.
- Keep LAN, bundled Cloudflare temporary HTTPS, fixed Cloudflare Tunnel, Tailscale, SSH servers and existing NAS/reverse proxies. Remove the invitation-based experimental relay entry from the desktop UI.
- Explain that Cloudflare and Tailscale public relay paths may cross overseas nodes and may be slow or time out in mainland China. A fixed hostname is not a performance guarantee; test actual Wi-Fi and cellular networks.
- Organize the gateway into Overview, Clients and access, Network access, Login and devices, Notifications, and App and maintenance. Both Overview and Clients control gateway start/stop. Fix false startup timeout reporting when the gateway is already reachable. Independently saved transfer settings no longer create a false gateway draft during asynchronous loading and block startup.

#### Security, efficiency and platforms

- Prevent authenticated DSH requests from following redirects; reject compressed relay requests that could bypass body limits. Retain authentication, CSRF, same-origin image and workspace boundaries. Harden Windows junction/reparse, `.git` case and Win32 alias handling.
- Reuse one process inventory per status refresh and merge identical concurrent read-only requests. Writes remain independent. Pause hidden terminal reads while keeping the shell and catch up by cursor on return. Use incremental mobile notification cursors and stop foreground polling in the background.
- Integrate Windows and Ubuntu validation branches covering discovery, shutdown, terminals and path safety; improve Ubuntu launchers and permission capability/confirmation handling. Linux remains experimental; Claude automatic connection supports macOS/Windows only.
- Separate shared business features, client protocols and OS integration, with independent Web host/layout modules and shared mobile injection sources. Preserve v1.4.0's login protection, native Fast, independent model/Skill loading, installed Skill links, image path normalization, tunnel retries and signed-update checks.

#### Downloads, upgrades and limits

- Desktop targets: macOS arm64/x64 DMG/ZIP, Windows x64 Setup/ZIP, experimental Ubuntu x64/ARM64 DEB/AppImage. Mac builds are ad-hoc signed, not notarized; Windows builds have no publisher certificate. No Windows ARM64 package.
- Update Bridge from the macOS/Windows app or stop the old gateway and manually install, retaining the data directory. Linux updates are manual. Avoid simultaneous gateways sharing client state.
- Install Android over the existing app to retain data. **The iOS IPA is unsigned** and needs your own signing; the source ZIP includes the Xcode project. No App Store/TestFlight distribution. Verify downloads with `SHA256SUMS.txt`.
- Claude integrates Code/Cowork, not regular Chat. Cold initialization or recovery may require an unlocked desktop, accessibility/developer permissions and directory trust. Existing connections are reused in the background; cold startup while locked is not guaranteed. Cowork context usage remains unknown where unsupported.
- Standard mobile builds synchronize in the foreground and do not guarantee background/locked/killed-app delivery. Use Bark, ntfy or PushPlus as needed; Live Activities may show the last state. Sleeping/offline computers cannot continue remote interaction.
- Original Codex update checks and handoff to its updater/store are separate from Bridge updates. Native eligibility and installation confirmation still apply; fully unattended Codex upgrades are not promised.
- Internal client APIs can change. Packaging checks, simulated protocol tests and real account/model execution are distinct. No battery-life gains are claimed without device power measurements.

Thanks to contributors and cross-platform testers, including [@qybgh](https://github.com/qybgh) ([#15](https://github.com/try2love/codex-mobile-bridge/pull/15)), [@702165405](https://github.com/702165405) ([#16](https://github.com/try2love/codex-mobile-bridge/pull/16)), and the MIT-licensed [coding-mobile](https://github.com/2389859005/coding-mobile) reference implementation. Attribution and licenses are retained.

---

## v2.0.0-preview.3 · 账号、模型与移动端体验改进

- **账号与重置卡**：整理“账号与接入”布局，当前接入置顶，刷新时保留上次成功的额度与更新时间。每个已保存的官方账号均可手动使用重置卡，无需先切换登录，也不依赖 Codex 的代理用量重置开关；确认页展示账号和卡片到期时间，等待五秒后才可使用，结果不明时重试同一请求。
- **模型与旧聊天**：模型选择器与账号页共用当前接入的模型来源，可主动刷新上游列表；官方模型的推理选项按能力匹配。切换接入后，兼容的旧聊天可继续使用新接入，修复旧供应商检查误拦发送的问题。回复旁展示该轮模型与推理强度，缺少记录的历史回复不补猜标签。
- **更轻的账号切换**：切换时只更新认证与接入配置，不再批量加载旧聊天或访问其项目目录；取消网关启动时的文稿目录探测。主动打开文件树、预览或下载附件等文件功能仍可能需要对应的系统权限。
- **手机连接与附件**：电脑列表支持重命名、移除连接及入口在线状态；聊天顶部可在保存的连接名称与真实设备名称之间切换。改进扫码后的登录保持，修复手机选完文件后附件名称、预览及上传状态缺失的问题，Android 与 iOS 同步相关界面和功能。
- **更紧凑的界面**：调整聊天列表顶部及底部按钮布局，将账号页刷新按钮放在标题旁；完善中英文操作提示、网关默认语言和手机弹窗样式。共享中继入口暂时隐藏。
- **桌面程序与更新**：新增桌面程序扫描，macOS 支持直接填写 `.app` 路径。“在电脑上检查 Codex 更新”打开原版 Codex 的“检查更新 / Check for Updates…”菜单，后续检查、下载与安装由 Codex 自身处理；网关仍使用独立的更新入口。

### 已知限制

- 订阅日期接口可能受限或无法返回日期，此时显示暂未确认，不据此判断订阅过期。真实账号查询仍存在被上游拒绝的情况。
- 已知 GPT-Load v2.0.0-rc.45 的 Antigravity → Gemini 协议转换路径可能返回 `422 protocol_conversion_unsupported`；能列出模型不代表该模型已能正常对话。
- 旧 API 聊天切回官方接入后，部分聊天可能暂不显示 Fast 开关。原版 Codex 的实际退出、启动和更新菜单、macOS 系统权限弹窗及手机真机仍需进一步验证；隔离运行时与模拟上游测试不等于这些场景已经实测通过。

这是主动选择体验的 **Pre-release**，不设为 Latest，不向 v1.4.0 正式版用户推送。Android 请覆盖安装以保留数据；**iOS IPA 未签名**，需自行签名，源码包提供 Xcode 工程，暂无 App Store / TestFlight 分发。使用 `SHA256SUMS.txt` 校验下载文件。

### English

- **Accounts and usage resets:** Improve the Accounts and access layout, keep the active connection first, and retain the last successful usage reading while refreshing. Use reset credits for any saved ChatGPT account without switching sign-in or enabling Codex's agent usage-reset setting. Review the account and credit expiry, wait five seconds to confirm, and retry the same request if its outcome is unknown.
- **Models and existing chats:** The model picker and account panel share the active connection's model source and support refreshing the upstream list. Official models show supported reasoning levels. Compatible existing chats can continue through the new connection after switching, without the stale-provider warning blocking messages. Replies show the model and reasoning level recorded for that turn; missing historical metadata is left unset.
- **Lighter account switching:** Switching updates authentication and connection configuration without loading all old chats or accessing their project folders. Remove the Documents-folder probe at gateway startup. Explicit file browsing and attachment previews or downloads may still require system file permissions.
- **Mobile connections and attachments:** Rename or remove saved computers, see connection availability, and toggle the chat header between the saved name and device name. Improve sign-in persistence after QR pairing and fix missing attachment names, previews and upload status after file selection. Android and iOS share these interface and feature updates.
- **Interface refinements:** Tighten chat-list controls, place account refresh beside the heading, and improve English/Chinese operation messages, default language selection and mobile dialogs. The shared-relay entry is temporarily hidden.
- **Desktop discovery and updates:** Scan for the desktop application and accept macOS `.app` paths directly. “Check for Codex updates on the computer” opens the original Codex app's “Check for Updates…” menu; Codex handles checking, downloading and installation. Gateway updates remain separate.

### Known limitations

- Subscription-date queries may be blocked or return no date. The interface reports an unconfirmed date rather than treating the subscription as expired; real-account queries can still be rejected by the upstream service.
- The Antigravity-to-Gemini conversion path in GPT-Load v2.0.0-rc.45 may return `422 protocol_conversion_unsupported`. A model appearing in the list does not establish that conversation requests work.
- Some former API chats may hide the Fast toggle after switching back to official sign-in. Original Codex app quit/launch and update-menu behavior, macOS permission dialogs and physical mobile devices still need further validation. Isolated runtime and mock-upstream checks do not establish that those scenarios have passed.

This is an opt-in **Pre-release**, not Latest, and is excluded from stable v1.4.0 updates. Install Android over the existing app to retain data. The **iOS IPA is unsigned** and requires your own signing; the source ZIP includes the Xcode project. There is no App Store or TestFlight distribution. Verify downloads with `SHA256SUMS.txt`.

---

## v2.0.0-preview.2 · 更新与模型兼容改进

- 优化应用更新流程，修复更新时可能卡住的问题。
- 改善第三方 API 模型列表兼容性，支持 CC Switch 模型目录。
- 保留现有 Android、iOS 和 Web 界面及操作方式，三端共用模型兼容改进。

### 感谢贡献者

- 感谢 [@qybgh](https://github.com/qybgh) 在 [#15](https://github.com/try2love/codex-mobile-bridge/pull/15) 中贡献的更新交接修复与测试，本版在确认更新助手就绪后执行交接。
- 感谢 [@702165405](https://github.com/702165405) 在 [#16](https://github.com/try2love/codex-mobile-bridge/pull/16) 中贡献的模型目录兼容改进。本次接纳该共用补丁，独立原生 Android 客户端未纳入本版。

这是主动选择体验的预发布版本，不设为 Latest；v1.4.0 正式版用户的更新通道保持不变。Android 可覆盖安装并保留数据；iOS 未签名 IPA 仍需自行签名，源码包提供 Xcode 工程。使用 SHA256SUMS.txt 校验下载文件。

### English

- Improve app update handoff reliability and third-party API model catalog compatibility, including CC Switch.
- Keep the existing Android, iOS and Web experience; all clients share the model catalog improvement.
- Thanks to [@qybgh](https://github.com/qybgh) for the update handoff work in [#15](https://github.com/try2love/codex-mobile-bridge/pull/15), and [@702165405](https://github.com/702165405) for the shared model catalog contribution in [#16](https://github.com/try2love/codex-mobile-bridge/pull/16). The standalone native Android client is not included.

This is an opt-in prerelease, not Latest. Stable v1.4.0 users remain on the stable channel. Install the Android APK over the previous preview; the unsigned iOS IPA requires your own signing.

---

## v2.0.0-preview.1 · 网页与手机远程工作台

这是主动选择体验的 **Pre-release**，不会设为 Latest，也不会向 v1.4.0 正式版用户推送更新。正式版继续保留。请先停止旧网关再试用预览，保留配置备份；体验后可重新安装正式版。

- **工作台标签**：在聊天旁浏览和传输文件，预览文本与图片，按类型区分图标，选择是否显示缩略图。
- **连续终端**：保留目录和 shell 状态，支持交互、停止与尺寸适配；手机可编写多行后再发送。
- **Git 面板**：变更与提交历史图、差异、暂存、提交、分支切换与本地合并。暂不提供远程推送或历史重写。
- **临时侧边聊天**：继承创建时的上下文，独立设置模型、思考程度、Skill 与权限，支持附件、排队和补充任务；普通／计划模式，同一网关的多设备可同步。结束或重启网关后清除，不会显示为 Codex 原生侧边标签；暂不支持 SSH 侧边聊天。
- **宽屏分屏**：拖动工具标签到右侧，调整两栏宽度。手机与窄屏保持单栏，输入区更紧凑。
- **Android 与 iOS App**：扫码保存多台电脑、直接复制、文件预览与下载、清空通知、设置中检查新版。安卓电脑列表双击返回退出，应用图标与项目 Logo 一致。

### 下载与更新

电脑端提供 macOS arm64/x64、Windows x64 和实验性 Ubuntu x64/ARM64 包。先安装本版网关，Web 打开其地址，手机 App 扫码连接。移动端使用预览通道，只有用户主动检查并选择后才打开下载或安装指引。

- **Android APK**：下载后覆盖安装，不要先卸载，以保留已保存电脑与登录状态。与本地 preview.10 使用同一签名。
- **iOS 未签名 IPA**：必须使用自己的 Apple 账号签名后安装；不能直接点开安装。`iOS-source.zip` 提供 Xcode 工程，可连接手机后签名运行。免费开发签名可能需要定期重新安装；尚无 App Store / TestFlight 发布。
- **通知**：App 前台可提醒新任务；不保证后台或锁屏送达。Bark、ntfy、PushPlus 仍可作为外部通知通道。灵动岛在后台可能显示旧状态。

使用 `SHA256SUMS.txt` 校验产物。macOS 为 ad-hoc 签名、未公证；Windows 无证书签名。预览功能仍可能存在兼容性问题。

### English

**An opt-in Web and mobile workbench preview.** This pre-release is not Latest and is excluded from stable v1.4.0 update checks.

Open project files, a continuous terminal, Git changes/history/branches, temporary side chats and saved subagent history in tabs. Wide browsers support resizable split panes. Side chats share state across clients and support models, reasoning, Skills, permissions, attachments, queued messages and Default/Plan modes. They are temporary Bridge chats, not native desktop side tabs; ending them or restarting the gateway clears them. SSH side chats are not supported.

Install the preview desktop gateway for the Web workbench. Android and iOS apps save multiple computers, copy directly, preview/download attachments and check for new releases from settings. Android can update by downloading the APK and installing over the existing App. The unsigned iOS IPA requires your own signing; the source ZIP includes the Xcode project. There is no App Store or TestFlight distribution yet.

**Notifications work primarily while the App is active; background/lock-screen delivery is not guaranteed.** Use external Bark, ntfy or PushPlus where needed. Live Activities may show an older state in the background.

Stop the old gateway before trying another build on the same port, and retain a configuration backup. Stable downloads remain available. Verify assets with `SHA256SUMS.txt`.

---

## v1.4.0 · 连接更简单，远程使用更顺畅

- **开箱即用的外网连接**：App 内置 cloudflared，临时 HTTPS 无需额外安装；完善固定 Cloudflare 域名、普通用户 SSH 和 NAS / 已有反代方案。
- **更清晰的配置体验**：每种连接均可折叠并直接打开对应在线指引；地址框自动补入 HTTPS 前缀，错误字段自动展开定位，短期通知显示 5 秒。保存的凭据可遮罩查看，SSH 私钥选择器支持隐藏目录。
- **更完整的登录保护**：支持记住登录 7 天、密码尝试次数提示、IP 封禁及电脑端解除，可选发送安全通知。
- **模型和 Skill 更易用**：保留原生 Fast 和自定义 API 模型目录，模型与 Skill 独立加载；Skill 支持缓存、搜索分页和完整描述，兼容正常安装的符号链接。
- **聊天与更新更稳定**：改善图片预览、临时隧道重试和更新交接；修复过期接入记录误拦发送。App 和网页均可忽略未确认发送提示，不会自动重发消息。
- **更直观的教程**：临时 HTTPS 标注“推荐”，固定域名、服务器和 NAS 标注“进阶”，提供分步图示及参考命令的适用条件说明。服务器管理员操作由用户自行完成，App 不执行 sudo。

合并 PR #11，并包含 Preview 测试期间的兼容性与体验修复。

**升级**：在正式版 App 的“应用更新”中检查更新，或先停止网关并退出，再安装对应平台的新包；保留原数据目录。Preview 用户请手动安装正式版并确认使用原数据目录。更新后重新加载手机页面。临时 HTTPS 地址可能因重启变化，请提前开启入口变化通知。

**English**

**v1.4.0 makes remote setup and everyday access easier.** The App bundles cloudflared and provides guided Cloudflare domains, regular-user SSH and NAS/reverse-proxy setups. Connection cards collapse, link directly to online guides, and expand when a field needs attention. Saved credentials remain masked and revealable.

Remember sign-in for seven days, see remaining password attempts, and manage blocked IPs from the desktop. Native Fast and provider-specific model discovery are preserved. Skills load independently with caching, search, pagination, full descriptions and support for installed symlinks. Image previews, tunnel retries and update handoff improve. Stale account records no longer block existing chats; both interfaces can dismiss unconfirmed send records without resending messages.

Includes PR #11 and fixes validated during Preview testing. Update through the stable App or stop the gateway and install manually, retaining the data directory. Preview users should install the stable App manually and select their existing data directory. Reload the phone page after upgrading. Mac packages are ad-hoc signed and not notarized; Windows packages have no certificate signature. Linux remains experimental.

---

## v1.3.3 · 能耗与通知优化

- **按需监控会话**：持续监听运行中和等待处理的会话，结束后解除通知订阅；通过实时事件和每 30 秒的变更元数据检查发现新任务，减少反复读取历史会话。
- **通知重试更独立**：完成通知发送失败时保留重试记录，不必持续订阅已结束会话。补齐会话再次运行、断线恢复、通知开关变化及完成状态先后到达的处理。
- **优化能耗**：状态查询复用进程；窗口隐藏时暂停刷新，状态不变时不重绘界面。
- **稳定窗口标题**：统一管理原生窗口标题，避免页面标题反复覆盖；切换语言时按需更新。

Mac / Windows v1.1.0 及后续版本可在“应用更新”选择“更新并重启”。保留数据目录即可保留登录、网络和通知设置。通过临时 HTTPS 远程升级前，请确认 v1.3.2 引入的“网关启动与入口通知”已开启且手机能够收到。Linux 仍为实验性支持，请停止网关并退出 App 后手动安装新版。

提供 Mac Apple Silicon / Intel 的 DMG、ZIP，Windows x64 的 Setup.exe、ZIP，以及 Ubuntu x64 / ARM64 的 DEB、AppImage。使用 `SHA256SUMS.txt` 校验下载；Mac / Windows 应用内更新使用签名的 `bridge-update.json`。Mac 仍为 ad-hoc 签名、未公证；Windows 无证书签名。

---

## English

**v1.3.3 reduces notification monitoring and desktop refresh overhead.**

- Monitor running chats and pending requests, then release notification subscriptions when idle. Live events and a metadata check every 30 seconds discover new activity without repeatedly loading historical chats.
- Retry failed completion alerts independently of subscriptions. Handle resumed chats, reconnection, notification preference changes, and completion updates arriving in separate steps.
- Reuse the desktop status worker, pause refreshes while the window is hidden, and skip unchanged UI renders.
- Keep the native window title stable and update it only when the language changes.

**Upgrade:** Mac / Windows v1.1.0 and later support App updates → Update and restart. Retain the data directory to preserve settings. Before a remote update over temporary HTTPS, enable and test the startup and entry notifications introduced in v1.3.2. Linux remains experimental and requires a manual upgrade after stopping the gateway and quitting the App.

Packages include Mac arm64/x64 DMG and ZIP, Windows x64 installer and ZIP, and Ubuntu x64/ARM64 DEB and AppImage. Verify downloads with `SHA256SUMS.txt`; Mac/Windows in-app updates use the signed manifest. Mac builds are ad-hoc signed, not notarized; Windows builds have no certificate signature.
