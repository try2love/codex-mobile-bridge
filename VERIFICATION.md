<a id="v217"></a>

## v2.1.7 发布验收 / Release verification

功能基线为 `25bd5c48e1b6a8b1d54e416457a131dbd62b3b3c`，正式版本整理提交为 `404d584`。候选 `9ac8f0e` 只补齐代码高亮静态资源的两处测试清单，没有改变产品逻辑。桌面与手机版本统一为 **2.1.7**，Android/iOS 构建号为 **40**；正式应用标识、Android 签名和桌面更新验签公钥保持不变。

| 验收项 | 结果与证据边界 |
| --- | --- |
| 完整 CI | [候选 PR CI](https://github.com/try2love/codex-mobile-bridge/actions/runs/41031566392) 的 10 项任务全部通过，覆盖 Windows/Ubuntu Python 3.9、3.13，macOS Python 3.13、前端、真实浏览器及移动编译/更新检查。最终文档提交仍须满足 [发布 PR #109](https://github.com/try2love/codex-mobile-bridge/pull/109) 的必需检查后才能合并 |
| 本地回归 | 前端 1314 通过、1 跳过；Chromium/WebKit 浏览器 144 通过；更新器 32 通过、1 跳过。初次后端全量运行的两项失败来自已新增资源未列入旧测试预期；修正后相关 112 项检查通过（2 项平台跳过），完整跨平台 CI 随后通过。最终文档提交的 macOS CI 暴露两项依赖 200ms 线程调度的计时/快照等待夹具，改为可控时钟和等待模拟后相关 20 项通过，保留远端超时后检查本地忙碌会话的原断言；未改产品逻辑。Windows 的真实范围下载测试另沿用 250ms 超时夹具，350ms 人工传输延迟可复现 503；该文件语义测试改用相邻流式集成测试的 5s 预算，超时专项测试不变 |
| 五种桌面架构 | [候选构建](https://github.com/try2love/codex-mobile-bridge/actions/runs/41031509847) 的 macOS arm64/x64、Windows x64、Linux x64/arm64 全部通过。包括冻结运行时、安装启动、登录与扫码配对、通知、HTTPS、更新交接及适用平台的故障回滚；Windows 包含独立 ConPTY 组件，未替换系统组件 |
| 跨版本数据兼容 | 在真实 Mac arm64、Windows x64、Ubuntu x64 上，用已校验的正式 v2.1.6 与候选 v2.1.7 包执行隔离运行时 `2.1.6 → 2.1.7 → 2.1.6`，原 QR 手机认证仍有效，配置字节保持。此项是包内网关跨版本数据验证；GUI 安装与更新器验收由上述平台工作流单独覆盖，不将其称为三台日常正式 App 已被覆盖升级 |
| Android | 正式 APK 的应用标识及签名与 v2.1.6 一致。专用 Android 35 模拟器完成同包名覆盖升级/回退，偏好、电脑列表、原生加密绑定、WebView 认证及真实存储格式的草稿与引用均保留，无卸载或数据重置 |
| iOS | 正式标识与两个扩展均为 2.1.7/build40，unsigned IPA 与源码包构建通过。专用 iOS 18.2 模拟器完成覆盖升级/回退，偏好、WebView 认证/草稿和原生 Keychain 绑定记录保持。模拟器使用 Xcode 正常签名；验收脚本修正了将 Keychain 加密字段当作明文查询的误判。本轮不声明 iPhone 真机签名安装验收；用户仍须使用原签名身份覆盖安装 |
| 数据与资源边界 | 测试仅使用隔离配置和合成绑定，不发送聊天消息、不调用模型，不替换日常账号、配置、手机绑定或草稿。Windows 设备上的临时文件、安装包及日志均在 F 盘。Ubuntu 只清理已核实不在运行的旧 Test 重复产物，保留源码、验收记录和最近回退副本 |

PR #85/#86/#92/#95（@heiqiu47）、#88（@mc373906408 / waken）和 #96（@littltstream）的原始提交均保留于发布分支历史，整合修改独立提交。发布使用 merge 保留贡献者身份，不 squash。相关功能与 Issue 对应关系见 [发布说明](RELEASE_NOTES.md#v217)。[#77](https://github.com/try2love/codex-mobile-bridge/issues/77) 的原生归档限制和 [#103](https://github.com/try2love/codex-mobile-bridge/issues/103) 的原生路由限制继续跟踪，WSL 账号管理仍为实验性功能。

标签构建须再次通过；Release 保持草稿，直到全部 15 个桌面/移动/更新资产齐备、更新清单签名以及重新下载后的 SHA-256 校验通过才公开。最终标签工作流与资产见 [v2.1.7 发布页](https://github.com/try2love/codex-mobile-bridge/releases/tag/v2.1.7)。本轮本地证据在忽略目录 `.tmp/release-v217-20261030/`，不提交本机配置或凭据。

**English:** v2.1.7/build40 retains production identifiers, Android signing and the desktop update-verification key. The linked 10-job candidate CI and all five desktop architecture builds passed, including package installation/startup and applicable updater/rollback checks. Actual Mac, Windows and Ubuntu packaged runtimes passed isolated 2.1.6 → 2.1.7 → 2.1.6 data compatibility with the original QR binding and configuration bytes preserved; this is separate from GUI updater testing. Dedicated Android 35 and iOS 18.2 simulators retained preferences, native bindings, WebView authentication and drafts across overlay upgrades and rollback. This does not claim a new physical-iPhone installation. Daily apps/data were not replaced; Windows temporary files stayed on F:. Original PR author commits are retained. The final tag build, signed manifest and all 15 downloaded assets must pass verification before publication. Native archive/routing limits remain documented; WSL account management remains experimental.

---

<a id="v216"></a>

# v2.1.6 发布前验收（2026-10-27）

范围固定为相对 v2.1.5 的本轮会话整理、复制、文件阅读、账号展示、列表更新和 PR #73/#82；没有追加功能。产品与构建输入固定于 `8d0880b`，后续 `c3c404b` / `3e5f658` 仅修正跨平台测试夹具并合入原作者历史，`bridge/desktop/web/mobile/scripts`、依赖及构建配置逐项无差异。版本为 2.1.6，Android/iOS build 39。正式发布须等待维护者审查 Release 描述；本次不创建标签或 Release。

| 验收项 | 结果与证据边界 |
| --- | --- |
| 源码回归 | 本地后端 2671 项：2624 通过、47 平台/原生夹具跳过；前端 1207 项：1206 通过、1 跳过；更新器 33 项：32 通过、1 跳过。后续归档夹具 76 项和 CLI 合约 48 项通过；Windows 原生文件归档禁用的负向用例纳入最终 2672 项 CI |
| CI 与官方桌面包 | [最终产品候选五架构构建](https://github.com/try2love/codex-mobile-bridge/actions/runs/40383008443)覆盖 macOS arm64/x64、Windows x64、Linux x64/arm64。包含完整测试、打包、实际安装/启动、登录/扫码绑定、通知、HTTPS、更新交接及故障回滚；具体结论以任务结果为准。PR 的必需检查在合并前必须全部通过 |
| Windows 测试修订 | 真实 POSIX 文件归档不在 Windows 运行；未假装提供 Windows 原生 Claude 文件归档。Windows 上继续执行进程释放、协议、路由和明确不支持的负向检查。独立远端 worker 用临时脚本运行原始完整载荷，避免 Windows 命令行长度限制。未改产品逻辑或放宽归档安全条件 |
| 三端 Test | 同一 `c3c404b` 产品源分别编译并覆盖安装。Mac 包内 370 个 Web 文件一致，Windows 727、Ubuntu 734 个安装文件与 manifest 一致；三端网关健康与实例匹配，配置、账号、有效绑定及已有原生客户端进程保持。只正常退出已核验的 Test；Windows 的两条历史未确认记录按原字节保留，不清除、不重放，也不声称其原生结果已确认 |
| 界面验收 | Mac Test 窗口实际打开，全部访问地址可见，WSL 与冗余客户端分组不出现；具体额度及“添加账号或 API”保留，原 Claude 禁用状态不变。Windows/Ubuntu 已在原用户图形会话启动并验证渲染/实例与资源；本轮未取得远程窗口截图，不将进程证据称为视觉验收 |
| 原生 Codex 归档 | Mac 0.164.0-alpha.11.1、Windows 0.164.0-alpha.11.1、Ubuntu 0.160.0、WSL 0.164.0 均使用新建隔离会话与本地假模型验证：只停止目标、原运行时归档/恢复且 ID 保持、旁路会话仍活跃、第二写入者被拒绝。没有向真实模型发送请求或停止真实用户会话 |
| Claude 原生边界 | 原生 CLI 2.1.292 隔离验证已证明 interrupt → 结果收束 → EOF → 退出。后续真实写入进程检查正确拦截另一 CLI 存活时的文件归档，因此不声称这次完成真实 Claude 全流程归档。POSIX 文件归档/恢复与远端/WSL 路由有合成回归，原生历史列表隐藏/恢复已有指定版本隔离验证 |
| DSH 升级 | 实际 v2.1.5 旧连接器 LF/CRLF 源码均通过识别、只读发现及显式升级夹具；凭据与其他文件字节/时间戳保持，正常启动网关不重启原生 DSH。原生 stop/archive 顺序和失败拒绝有合约测试；本轮未新增真实 DSH/Claude Code Desktop 活跃会话完整归档验收 |
| Android | 正式标识 APK 2.1.6/build39，签名与 v2.1.5 一致。专用 API35 模拟器执行 v2.1.5 → v2.1.6 → v2.1.5 覆盖安装，首次安装时间、偏好、电脑绑定、原生与 WebView 认证保持；无卸载/数据重置 |
| iOS | [官方 unsigned 构建](https://github.com/try2love/codex-mobile-bridge/actions/runs/40378266701)通过；三个 bundle 的版本/标识及 49 个源码文件、共享 JS 均匹配。专用 iOS18.2 模拟器覆盖升级/回退保持原偏好和原生/WebView 认证。此次为模拟器兼容验证，不能替代 iPhone 真机签名安装证明 |

**归档限制是公开的功能边界，而非已解决的缺陷。** Codex App 仍持有写入权的部分会话无法由 Bridge 释放；不会退出整个 App 或改写原生数据库。Claude 文件归档仅对已验证的平台、版本、原配置和无写入者条件开放，Windows 原生 CLI 与未验证版本不开放，Cowork 暂不支持。DSH 旧连接器需在任务停止后显式重启升级；共用同一原生连接器的正式版与 Test 需同步升级兼容版本。[Issue #77](https://github.com/try2love/codex-mobile-bridge/issues/77)继续打开。

PR #73（原始提交 `2ecf0aab`，@lanchengjiu）和 PR #82（原始提交 `491a6f52`，@mc373906408 / waken）均使用 merge 保留作者提交及 GitHub 账号关联。发布说明见 [v2.1.6](RELEASE_NOTES.md#v216)。本轮详细日志、哈希和仅本地的安装/数据保护记录保存在忽略目录 `.tmp/release-v216-20261027/`，不提交凭据、会话或本地配置。

---

<a id="v215"></a>

# v2.1.5 发布验证

发布标签 `v2.1.5` 指向 `3e90c8d`，基于已验收候选 `1006a4e`。桌面与手机统一为 **2.1.5**，Android/iOS 构建号 **38**。PR #64 的 8 个原始提交与 PR #70 的 `d62002b` 均保留在历史中。版本整理后的修订仅修正测试夹具：真实 registry 路径、UTF-8 重读、SQLite 连接关闭及超时时钟隔离，未改变产品行为或放宽断言。

| 检查 | 结果与范围 |
| --- | --- |
| 标签完整 CI | [40205704693](https://github.com/try2love/codex-mobile-bridge/actions/runs/40205704693) 的 7 项检查全部通过：Windows / Ubuntu Python 3.9、3.13，macOS Python 3.13，前端及移动更新检查。后端共 2556 项，按平台保留已有原生夹具跳过；跳过不计为原生验收通过 |
| 本地前端与更新器 | 前端 1146 项：1145 通过、1 跳过；更新器 33 项：32 通过、1 跳过。原生移动发布及下载、恢复检查通过 |
| Android | 正式包 2.1.5/build38，应用标识和签名与 v2.1.4 一致。专用 Android 35 模拟器完成 2.1.4 → 2.1.5 → 2.1.4 覆盖与回退，未卸载或重置；电脑列表、设置、绑定凭据与原生/WebView 可信认证保留 |
| iOS | 正式主 App 与两个扩展标识均为 2.1.5/build38；官方 CI 未签名 IPA 的共享脚本与标签一致，源码 ZIP 的 49 个文件与 Git 跟踪内容逐一一致。专用 iOS 18.2 模拟器完成 2.1.4 → 2.1.5 → 2.1.4，电脑列表、设置及原生/WebView 可信认证保留。首轮夹具 cookie 基线变化已在旧版上复现，修正基线后复验；不将模拟器声明为本轮手机真机安装验收 |
| 更新与安装身份 | 桌面、Android、iOS 正式标识和桌面更新验签公钥保持。Windows 包含独立 ConPTY 组件，不替换系统组件；Android 沿用正式签名，iOS 仍需用户以原标识和签名自行覆盖安装 |
| 布局与 WSL 边界 | 最新 WSL 弹窗已在真实 macOS WKWebView 与 Chromium 的窄宽屏检查中通过，并核验 Windows Test 实际样式；不将 WKWebView 等同于 iPhone 真机。WSL 账号管理仍为实验性，隔离假 API 与配置恢复不代表真实备用账号全流程通过 |

正式包的五种桌面架构构建、安装启动、认证配对及更新恢复检查记录在[官方产物工作流](https://github.com/try2love/codex-mobile-bridge/actions/runs/40205704812)。正式产物的跨版本升级、回滚、原手机绑定复用以及最终资产核验结果见 [v2.1.5 发布页](https://github.com/try2love/codex-mobile-bridge/releases/tag/v2.1.5)；工作流和隔离验收全部通过后才公开 Release。

升级验证使用正式包的隔离副本，不覆盖日常正式版或 Test 的账号、配置、绑定和草稿。Windows 本机临时文件与验收副本限定 F 盘；运行中被系统锁定的草稿存储不强行读取或关闭程序，不将未能读取的文件声明为已做字节比较。没有为了验收发送真实聊天消息或调用模型。

**English:** v2.1.5 targets `3e90c8d`, retaining the original PR64/70 commits, official application identifiers and update-signing key. All seven tag CI checks passed; frontend/updater regressions retain their documented skips. Official Android signing is unchanged. Dedicated Android 35 and iOS 18.2 simulators passed 2.1.4 → 2.1.5 → 2.1.4 with settings and native/WebView trusted authentication retained. The official unsigned iOS artifact uses all three production identifiers; shared scripts and the 49-file source archive match the tag. This is not a new real-phone installation claim. See the linked build workflow and release page for official desktop artifacts, isolated cross-version upgrade/rollback and final asset verification; publication requires those gates to pass. Daily apps and data are not replaced, and Windows local temporary data stays on F:. Experimental WSL account tests do not establish real multi-account compatibility.

---

<a id="v215-pr70-integration"></a>

# v2.1.5 PR #70 与文件变更摘要整合（2026-10-25，本地 Test）

分支 `fix/v2.1.5-pr70-integration`，最终产品提交 `e0e087a`。通过 merge 保留 PR #70 作者 lanchengjiu 的原始提交 `d62002b`，UNC、发送竞态与混版网页修订分别提交；未推送 GitHub。内部版本仍为 2.1.4，不代表正式发布。

- PR #70 的发送修复恢复持久化草稿保护引入回归之前的体验：网关明确确认未提交后，保留输入并允许切换为排队或补充。断网、其他错误和结果未知继续保留提交 ID，不自动重放。逐次登记同一提交的发送尝试，迟到拒绝不会移除其他标签页仍在途或结果未知的尝试；仍开着的旧版网页后来写入的未确认记录也不能被忽略。协调不可用时保守保留已有记录，新的私有请求仍可在明确拒绝后改方式。
- Windows 项目比较补齐盘符、UNC 和扩展路径的分隔符与大小写处理；纯 `//` 路径由执行目标的平台消除歧义，单斜杠 POSIX 路径仍区分大小写。SSH 不依据网关操作系统猜测目标，保留原始 cwd、host 与原生项目成员关系。
- “已编辑文件”卡片仅展示文件路径及新增/删除行数，展开不请求补丁正文；125 个文件完整列出，旧缓存卡片也不重新拉取补丁。原工具过程正文仍可按需查看；累计修改与原生净差异继续区分。

| 检查 | 结果与边界 |
| --- | --- |
| 最终前端回归 | 1026 项：1025 通过、1 跳过。46 项发送/草稿定向检查覆盖明确拒绝、双标签页迟到回包、混版网页、存储不可用、账号/会话隔离、引用及后续草稿保护 |
| 后端与编译模块 | 最终后端代码 155 项：153 通过、2 Windows 专属跳过，使用 Mac 打包编译模块和隔离本地 IPC/HTTP 夹具。末次仅修订网页脚本，154 个 Bridge 编译模块与已验收候选逐一相同，无需重复编译 |
| 真实 Chromium | 文件摘要在 390/1440px 共 24 项；草稿真实 handler 与合成请求 24 项；最终脚本的双同源文档 10 项、两个真实顶层标签页 4 项、混版页面 7 项通过。没有发送真实聊天消息或调用模型；不将浏览器夹具计为手机真机或真实忙碌任务验收 |
| Mac Test | 最终候选覆盖安装并自动启动 8788；366 个包内网页文件与归档一致，8 个实际 HTTP 资源匹配、7 个条件缓存 304。复用固定开发证书，本轮覆盖后无人工钥匙串授权。正式版文件/进程、原生客户端进程、原配置、网络凭据及原手机绑定保护检查通过 |
| Windows Test | 最终安装 713 项文件逐一匹配；实际安装编译模块 138 项：137 通过、1 跳过，发送相关 Node 46 项与 WSL/Claude 包内检查通过。GUI 可见且无横向溢出，原用户会话启动 8788，实例归属正确；8 个实际版本化资源及 304 通过。正式版/WSL Test、配置与有效绑定、7 个原生 DSH 进程身份保持 |
| Ubuntu Test | 用户安装后，723 项安装文件逐一匹配 DEB，dpkg 状态正常；59 项包内编译模块回归、Node 草稿/发送/引用、smoke/项目检查通过。原普通图形会话启动 GUI 与 8788 网关，健康实例归属正确；8 个实际版本化资源哈希及 304 通过，最终草稿模块包含在实际资源中。正式版、自启动、账号配置、原手机绑定和 1 个原生 Codex 进程保持，Cloudflare 启用数仍为 0；未做远程 GUI 截图视觉验收 |

三台 Test 使用相同最终已提交源码归档；Mac/Windows 的最后一次网页修订在核对原生输入不变后复用已验收编译组件。Windows 临时文件与构建产物限定 F 盘，Windows/Ubuntu 重型构建串行。Mac 清理约 1.71 GiB、Windows 清理约 2.15 GiB 逻辑大小的本轮重复产物；Ubuntu 清理本轮重复源码、解包与临时目录。三端均保留最终安装或安装包、最终源码归档、本轮之前的一个 `c0cc4a2` 回滚副本及必要记录；清理后再次核验运行与保留状态。附加的原固定 HTTPS 地址只读静态请求返回 Cloudflare HTTP 403，尚未确认原因，因此不声称此次公网入口验收通过；没有修改该入口或放宽访问控制。记录位于忽略目录 `.tmp/v215-pr70-integration/` 与 `.tmp/v215-pr70-20261025/`。

**English:** PR #70 retains its author's original commit. The send-mode change restores behavior regressed by durable draft protection: only a definitive pre-submission rejection releases the corresponding attempts. Unknown delivery, concurrent tabs, older open pages and later draft edits stay protected. UNC comparisons preserve target-host semantics and original paths. Edited-file cards now expose paths and line counts without downloading patches. Final frontend and real-browser synthetic checks passed. Mac, Windows and Ubuntu Test are installed and running; installed files, live assets, configuration and bindings were verified. Ubuntu GUI process startup is not screenshot-based visual acceptance. Redundant build outputs were removed while retaining final artifacts and one pre-round rollback per platform. A supplemental public HTTPS probe returned Cloudflare 403; LAN acceptance passed and the existing network configuration was preserved. No GitHub publication or real model request occurred.

---

# v2.1.5 文件变更摘要（2026-10-25，本地源码）

按用户验收反馈，文件变更卡片收敛为文件路径和新增/删除行数。展开只显示已有清单，不再读取或展示补丁正文；超过 50 个文件也保留完整清单。分页卡片、详情以及旧状态响应中的文件变更 metadata 均不再携带补丁；原工具过程正文、原生会话与源文件保持原样。原生净差异与“累计修改”的统计来源区分保留。

定向验证：后端时间线 22 项与公共投影 25 项通过；前端分页、消息详情与资源 9 项通过。真实 Chromium 使用生产资源及合成数据执行窄屏/宽屏文件卡片各 12 项，原时间线、可见性和缓存 43 项通过。展开、收起、再次展开及统计更新没有发起补丁详情请求；125 文件全列、巨大补丁不进入卡片、普通正文详情继续可读。单个异常大的路径清单沿用原有单行可达规则，未增加新的文件列表分页协议。

本次仅修改本地源码，未重新编译或覆盖三台 Test；先前 c0cc4a2 的安装验收不能算本次摘要改动的实机验收。正式版、配置、账号与绑定未改。验收记录：`.tmp/v215-file-summary-pr70/`；未推送 GitHub。

**English:** Edited-file cards now show paths and added/removed line counts only. Expanding a card never downloads a patch, including cards restored from older cache metadata. Timeline cards and public file-change metadata exclude patch bodies; original tool output and native state remain intact. Focused backend and frontend regressions plus 390/1440 px Chromium checks passed using synthetic data. This source-only revision has not been rebuilt or installed on the Test gateways.

---

<a id="v215-lifecycle-output"></a>

# v2.1.5 生命周期、文件卡片与手机重连修订（2026-10-25，本地候选）

**修订与复验：** 用户在 iPhone 实测否定了 `4927458` 的引用位置和文件卡片结果，首版简化夹具的通过不算这两项实机通过。后续提交 `c0cc4a2` 修复实际输入区换行和 native/saved 分页合并中的遗漏；安装后已在真实 Mac 8788 会话页面复验引用布局和原回复的 9 文件卡片，Windows/Ubuntu 更新恢复推进。手机真机仍待用户复测。

分支 `fix/v2.1.5-lifecycle-output-regressions`，产品提交由 `4927458` 修订至 `c0cc4a2`，基于上一轮已验收的项目、WSL 与会话交互候选；没有推送 GitHub。内部版本仍为 2.1.4，不代表发布。

- 宽屏引用按钮跟随上下文用量；窄屏使用工具栏后的紧凑独立行，不再让原有按钮折行。按输入区域实际宽度切换，分屏和窗口缩放时保留选区与草稿。折叠引用只显示一行省略预览，展开和原草稿保留。
- Codex 原生 `FileChange` 历史生成完成回合的文件变更卡片，隐藏执行过程时仍可见。原生净差异优先；只有逐次补丁记录时明确标注“累计修改”，不冒充 Desktop 的最终净增删数。分页边界没有完整回合时不生成局部总计；详情继续按需分段读取。只读核对用户截图对应回合的 9 个文件，没有发送消息或调用模型。
- DSH 迁移补齐上一版已验证接入脚本的 LF/CRLF 指纹，保留归属及配置核验。Mac 强制退出后不再为已空进程集合调用 `ps`。Linux 单独处理 SSH 父进程不可读取可执行路径的情况，保留祖先进程保护和目标 UID、可执行文件、出生时间、pidfd 的严格核验。
- Android 已匹配的现有登录绑定直接进入网页，不再等待后台串行网络队列；身份不匹配的恢复仍经服务器核验。Android/iOS 初始文档加载设有有限等待与重试入口，提交文档后让网页接管加载状态；不重放聊天写入。

| 检查 | 证据与边界 |
| --- | --- |
| 完整本地回归 | 后端 2370 项：2288 通过、82 平台/显式原生跳过；前端 988 项：987 通过、1 跳过；最后的分页完整性和资源检查 31 项：30 通过、1 Windows 跳过 |
| 真实浏览器 | 1440px 时间线、缓存、可见性、文件卡片及引用 69 项；最新文件卡片另补宽度断言，宽/390px 均通过。使用合成内容，截图检查无溢出；首版简化 DOM 未覆盖用户问题。修订后复制完整生产输入区，320/390/844/1440px、区域缩放与草稿共 102 项通过，旧实现由同一夹具检出失败 |
| 实际会话页面 | `c0cc4a2` 安装后，真实 B 会话在 1440px 下引用按钮紧邻上下文环，390px 下位于工具栏之后的紧凑独立行，草稿未改。通过页面原有上翻入口读取历史，原回复的“已编辑 9 个文件”卡片出现且能展开 9 条文件路径，手机宽度无横向溢出；不是合成卡片或手机真机验收 |
| 实际文件卡片 API | 真实 B 会话原回合经 7 页读取返回完整 9 文件元数据，连接持续有效。保存的补丁累计为 +206/−15，标注“累计修改”；不将其声称为 Desktop 截图中的最终净差异 +199/−8 |
| Windows 原生 | 在现有 Windows 设备执行 Python/Node 及自建进程退出夹具；独立进程与观察器存活。真实旧脚本 LF/CRLF 迁移通过。正式/Test/WSL Test 安装与 30 项配置保护记录一致；构建安装结果另记 |
| Windows Test 安装 | 修订 `c0cc4a2` 在 F 盘串行构建并覆盖安装，713 个安装文件匹配。实际安装包编译模块 125 项、WSL/Claude 83 项通过；GUI、8788 健康归属及 8 个实际版本化资源/304 通过。原 Test 配置、账号、绑定及正式版/WSL Test 保留，原 Codex daemon 进程身份不变；只通过正常停网关结束已核对空闲的网关自有 Claude 执行。健康复验后清理本轮重复构建产物约 1.65 GiB，保留安装器和验收记录 |
| Ubuntu 原生 | 271 项：270 通过、1 Windows 跳过；修复前真实退出夹具失败，修复后目标退出而旁路进程存活。正式/Test 配置、绑定、自启动和进程身份保留；构建安装结果另记 |
| Ubuntu 修订包 | 用户安装 `c0cc4a2` 后，723 项文件逐一匹配（720 应用文件及 3 个 DEB 桌面/图标文件）；实际安装包编译回归 44 项：43 通过、1 Windows 跳过。8788 实例、局域网页面两次 200 及不同 nonce、1 项版本化 CSS 哈希/304 检查通过，正式版、账号绑定、自启动及原禁用 Cloudflare 状态保持。验收启动器首次使用的临时目录过长导致 Electron 单实例套接字失败，改短本次 GUI 进程的临时路径后桌面程序及渲染进程持续运行超过 3 分钟，网关没有重启；未改系统设置。远程 Wayland 窗口画面尚未完成视觉核验，不将进程运行算作截图验收 |
| Mac Test | 完整离线构建、签名和覆盖安装通过，8788 健康实例归属正确；366 个包内网页资源与源码一致，8 个实际 HTTP 资源匹配、7 项条件缓存 304；包内编译模块 106 项检查，105 通过、1 平台跳过；正式版、配置、网络设置及原绑定摘要一致 |
| Mac 后续修订 | `c0cc4a2` 编译模块 107 项：106 通过、1 平台跳过；安装启动、8 个实际资源和 7 项 304 检查通过。相同代码的本地 Test 改用已有固定开发证书，跨版本 designated requirement 一致，81 个 Mach-O 权限无变化。用户完成首次签名切换授权后，实际正常重启并自动读取钥匙串、启动新网关；启动命令约 0.10 秒返回，随后健康检查通过，无需再次人工授权。13 个原生客户端进程、正式版、原配置与绑定保持。后续本地构建复用同一签名，签名失败中止；未改变正式包签名或钥匙串权限规则 |
| 手机构建 | Android 已签名 APK 完成；实际抽取 Android 导航方法的 Java 夹具验证匹配绑定不等待占用队列，陈旧身份不恢复。iOS 独立 Test 已签名覆盖安装并启动，6 个已存电脑和 16 项偏好前后逐字节一致；不声称导出或直接核验了钥匙串令牌 |

手机真实后台停留后的体感等待仍需用户复测；原生进程检查使用自建夹具，没有强制退出用户正在使用的客户端。原生分页当前没有返回截图回合的净差异，因此其累计补丁数字与 Desktop 净差异可能不同，界面已明确区分。新 Test 启动通过后清理本轮旧 Test 副本与重复构建目录约 0.99 GiB，保留源码归档、手机包和验收记录。验收记录位于忽略目录 `.tmp/v215-lifecycle-output/`。

后续 `c0cc4a2` 验收通过后另外清理 Mac 约 1.05 GB、Windows 约 1.77 GB、Ubuntu 本轮合计约 1.62 GB 的明确重复载荷（逻辑大小）；当前安装、远端当前/回滚安装包、源码归档及必要日志保留。Mac 固定签名工具保存在本机 `.local/test-apps/build-tools/`，不随临时构建目录清理，不纳入正式包或 GitHub。

**English:** Initial phone acceptance reopened quote layout and the missing edited-file card despite simplified fixture passes. Follow-up c0cc4a2 separates compact quote actions from the complete toolbar and retains saved file metadata when native paging exposes a partial completed turn. The installed Mac gateway now exposes the actual nine-file card through its paging API and real session page; quote placement was visually checked at 390 and 1440 pixels with the draft unchanged. Recorded patch totals remain distinct from authoritative net diffs. This candidate also covers owned DSH connector migration, macOS/Linux shutdown regressions, and mobile connection-entry scheduling. After the user authorized the local-only transition to the existing development signing identity, an actual Test restart retrieved its Keychain credential and started automatically without another manual authorization. Original client processes, permissions, configuration and bindings remain intact. Physical-device layout and resume latency still require user acceptance. No GitHub publication occurred.

---

<a id="v215-chat-feedback"></a>

# v2.1.5 项目与会话交互修订（2026-10-24，本地候选）

分支 `fix/v2.1.5-chat-feedback`，基于已安装的 `5e6dd00` Test。没有推送、合并 main 或发布。

- Codex 新本机项目通过 App 自身登记目录，再创建并核对聊天的原生项目归属；DSH 通过原生工作区 ID 创建聊天。仅选择目录不会触发登记。Claude 的明确工作区信任拒绝改为可操作提示，保留首条消息；其他未知写入结果仍禁止重放。
- Codex 补齐消息引用；当前会话的授权图片可从预览添加回原草稿。DSH 隐藏无效引用入口。文件引用标记按既有文件权限显示文件名，不扩展路径访问权限。
- Claude Desktop Code、DSH 仅在原生能力可用时显示“从这里分支”，使用原生消息边界并保留原草稿和写操作回执。Claude 当前上下文只使用原生摘要；最近一次请求用量单独标注，不再充当当前占用百分比。
- 上翻历史处理触顶手势、隐藏工具记录和并发实时重置，单次请求意图最多补三页，保持阅读锚点。真实“筛选国考可报考岗位”会话的只读索引和原生跟随检查均可取得 355 条记录；没有激活、发送或调用模型。

| 检查 | 结果与边界 |
| --- | --- |
| Node 前端回归 | 984 项，983 通过、1 平台跳过，无失败 |
| Python 定向回归 | 160 项，159 通过、1 Windows URL 启动器跳过；覆盖项目登记回执、信任拒绝、分支、上下文、文件边界、历史和资源清单 |
| 真实 Chromium 浏览器 | 既有时间线/缓存/可见性 43 项；新增窄/宽屏历史与引用 20 项；输出交互 130 项；使用合成内容，不访问真实聊天写接口 |
| 真实 Electron 图片交互 | 预览布局 55 项；生产 Workbench、草稿、附件集成 54 项，390/1280px；没有发送或 HTTP 写请求 |
| Mac Test 安装启动 | 产品提交 `8ec4603` 完整离线构建、签名校验和覆盖安装；366 个包内网页资源与源码一致。用户完成钥匙串系统确认后，GUI 显示运行中、8788 实例归属正确，现有局域网入口的首页及 7 个脚本匹配、7 项条件缓存返回 304。正式版进程和文件、原配置及手机绑定摘要一致。本轮未更新 Windows/Ubuntu 安装包 |
| 原生接口证据 | 只读核对本机 Codex、Claude、DSH 安装包中的登记、分支及上下文接口。隔离 Codex 运行时创建空聊天验证存储关联；该检查不等同于桌面侧栏的完整实测 |

真实桌面新项目分组、Claude/DSH 原生分支以及用户指定会话的上下文数值仍需 Test 实测；不把合成接口检查记为原生端到端通过。新 SSH Desktop 目录尚无已验证的原生项目登记入口，需先在电脑 App 添加项目；已有 SSH 项目和 CLI 创建保留。Claude Cowork 没有已确认的原生分支接口，不显示该操作。手机触摸和系统输入法结果以真机复测为准。

本机诊断、浏览器结果与构建记录保存在忽略目录 `.tmp/v215-chat-feedback/`。不改正式版、账号、原会话连接、配置和手机绑定，不自动确认工作区信任。

**English:** This local candidate fixes native project association, known Claude workspace-trust refusals, message/image reuse, native Code/Harness branching, context measurement semantics, and in-place history pagination. Frontend and targeted backend regressions pass, with real-browser synthetic coverage at narrow and wide widths. Installed native sources establish the interface contracts; native sidebar/branch behavior and the reported live context count still require user acceptance. No messages or model requests were sent, and no GitHub publication occurred.

---

<a id="v214"></a>

# v2.1.4 正式发布验收（2026-10-24）

发布产品提交 `0f1934a`（标签 `v2.1.4`），承接已验收的历史读取与控制分离改动；桌面与手机版本统一为 2.1.4，Android/iOS 构建号 37。PR #63 作者的全部 8 个原提交保留。正式应用标识、安装身份、Android 签名与桌面更新验证公钥沿用原版本。

| 范围 | 结果与边界 |
| --- | --- |
| 完整 CI | Windows、Ubuntu 的 Python 3.9/3.13，macOS Python 3.13，以及桌面、更新器、手机发布与下载检查通过。源码与 PR 工作流均通过；构建工作流在各原生平台再次执行测试。修复 Windows Claude 历史元数据中 path stat/fstat 差异，并隔离 DSH 退出测试的时间模拟，补齐回归 |
| 正式桌面包 | Mac arm64/x64 DMG、ZIP；Windows x64 NSIS、ZIP；Linux x64/arm64 DEB、AppImage 完成原生构建、包内运行时与安装启动检查。Windows 带齐六项 ConPTY 文件；Mac 验证嵌套签名。五种桌面架构的关键启动资源与已验收源码一致 |
| Mac 正式升级 | 在本机隔离目录以正式 2.1.3 签名包执行真实更新助手、Electron 重启及原网关重启，升级到 2.1.4 通过；注入暂存可执行文件缺失后自动恢复 2.1.3。原配置值、通知配置和旧 QR 手机 cookie 均保留；日常正式版进程、包文件与 Test 配置绑定摘要前后一致 |
| Windows 正式升级 | 在真实 Windows 设备的 F 盘隔离目录，用已发布 2.1.3 ZIP 和本次 2.1.4 ZIP 执行真实更新助手与 Electron 重启。正常升级通过；移除仅属于测试事务的暂存可执行文件后，失败更新自动恢复 2.1.3。原 QR 配对 cookie 持续通过 trusted 认证，配置和通知设置保留 |
| Linux 升级与回退 | 真实 Ubuntu 虚拟机中，正式 DEB 解包载荷 2.1.3 → 2.1.4 → 2.1.3 切换、启动和原 QR 绑定认证通过。此项为隔离载荷切换，不是对用户正式安装执行 sudo 包管理回滚；两种架构的 DEB 安装与 GUI/AppImage 启动另由原生 CI 验证 |
| 配置迁移 | 新版仅为旧局域网 IP 选择补充对应网卡 `lanInterfaces`；验收逐字段确认全部旧值不变，新增选择与系统实际网卡一致。回退保留旧 IP 字段并正常启动；通知配置字节不变，原绑定命名空间与有效会话保留。现有正式版与 Test 包及持久配置的前后摘要一致 |
| Android / iOS | Android 正式签名 APK 在独立 API 35 模拟器完成 2.1.3/build35 → 2.1.4/build37 → 2.1.3，首次安装身份、电脑列表、设置及原生/WebView 认证保留。iOS 用正式应用及扩展标识完成设备构建，并在独立 iOS 18.2 模拟器完成同样升级/回退，电脑列表、设置与原生/WebView cookie 认证保留；不是重新签名安装用户真机的验收 |
| 手机长会话 | 用户在 Mac 8788 Test 原固定 HTTPS 入口，确认 A/B 两个长会话进入先显示最近内容、上翻读取旧记录且位置稳定、返回列表再进入复用均通过；无需发送消息或审批 |
| 下载与更新身份 | 14 个分发资产（含已签名更新清单）与 SHA256SUMS 核对通过，共 15 个 Release 文件。桌面更新清单签名及三种自动更新 ZIP 的大小和 SHA-256 通过原公钥验证；GitHub 草稿资产摘要与本地对应。iOS 三个正式标识和 Android 原签名核对通过 |

三平台 Test 安装、启动、原生分页与配置绑定保留证据见[历史与控制拆分](docs/architecture/history-control-separation.md#test-安装验收2026-10-24)。真实 A/B 会话位于 Mac，Windows/Ubuntu 的原生合成回归不冒充这两条会话的实际运行环境。历史首屏不等待完整控制快照，但 Desktop → 网关首次控制订阅仍可能传输全量；网络恢复默认关闭，受控换址测试不等同于真实 DHCP 租约切换。

本机记录位于 `.tmp/release-v214-20261024/`。Windows 临时文件与验收产物仅放 F 盘，Windows/Ubuntu 重型操作串行；测试只使用隔离配置与本地认证夹具，不发送聊天消息或调用模型。保留现有正式版、原会话、账号、配置和手机绑定；结束后移除本轮重复 App 载荷，保留结果、哈希和日志。

**English:** The product tag is fixed at `0f1934a`. Native CI covers macOS arm64/x64, Windows x64 and Linux x64/arm64, with official mobile identities and the existing Android/update signing keys. Isolated desktop upgrade/recovery and mobile simulator upgrade/downgrade checks verify original configuration values and trusted cookies. Linux rollback coverage is an extracted-DEB payload switch, not a system package-manager rollback. A/B long-chat reading was accepted by the user on the existing Mac Test HTTPS entry. Original desktop ownership and bindings remain intact; initial control subscription can still carry a full snapshot.

---

<a id="long-session-progressive-loading"></a>

# 长会话渐进式加载验收（2026-10-23，未发布）

独立分支 `perf/long-session-progressive-loading`，产品候选 `898549c4054a48db8ce685df98f9fca1502e594c`，承接已验收的 PR #63、Web 复制与 Issue #65 修复；版本仍为 `2.1.4-preview.1`，不推送、不合并 main、不发布。

- 首屏仍取最近 20 条展示记录；移除打开后自动补足 100 条的请求。上翻接近已加载记录顶部或点击“查看更早内容”才补页，保留阅读位置；展开长正文、工具详情仍单独读取。
- 网关最初读取最近 2 个保存回合，必要时按 5 个回合补读；展示投影初始窗口为最近 40 条，随上翻扩展。未变化的状态复用归一化与投影，写操作依旧读取实时授权状态。
- Web 页面存活期间保留最近 8 个会话、每个最近 20 条的内存缓存，按网关登录身份、主机和会话隔离。重新进入先显示已有文本；未完成的后台加载不会清空缓存，真实结果随后替换。退出登录、账号切换或网关身份变化时清理。缓存不恢复审批、编辑权限或草稿，也不是离线数据库。

| 验收范围 | 结果与证据 |
| --- | --- |
| 后端源码 | `scripts/test-backend.py --source-only`：2,147 项，2,065 通过、82 跳过。包含近期投影不处理旧正文、稳定游标、增量失效、重复读取复用、原始权威状态不裁剪及并发会话的大快照回归 |
| 前端源码 | Node 884 项，883 通过、1 跳过；浏览器合成测试 43 项通过，覆盖首屏 20 条、按需补页、稳定位置、流式替换、过期响应丢弃和缓存身份边界 |
| Mac 原生与安装包 | arm64 Test 完整构建、包内编译模块 18 项原生检查通过，覆盖安装及启动通过。原 14 个有效绑定、网络配置和正式版进程保持；固定 HTTPS 实际资源完成 390px 窄屏 30 项合成浏览器检查 |
| Windows 原生与安装包 | x64 Test 在 F 盘低并发离线构建；完整安装 706 文件哈希、二维码依赖、GUI、包内编译模块 18 项及 8788 HTTP 缓存检查通过。原 4 个 Test 绑定和 1 个正式版绑定保留。通过现有普通 Explorer 会话安装，无新增计划任务 |
| Linux / Ubuntu | x64 DEB 713 个应用文件与独立自启动标识核对、模拟仅更新 Test；包内编译模块 18 项在真实 Ubuntu 执行通过。安装后 716 个包文件（含桌面入口）与 DEB 逐项一致；真实图形窗口、8788 启动、静态资源缓存和绑定保留检查通过，原禁用本机访问与 Cloudflare 配置保持 |
| 弱网 | Windows Test 实际加载的页面脚本，800 ms 网络延迟、约 1 Mbps 下载条件；合成消息缓存约 0.4 ms 展示，实际只读 `/api/auth` 请求约 815 ms 返回后更新。不是聊天内容的端到端耗时基准 |

真实 Mac A/B 验收均为被动读取，没有调用模型、发送、恢复或切换会话。源码基线中 B 的 27,810 条展示投影约 2.92 秒；同机修订样本的初始 40 条约 0.03 秒，未变化时不再次归一化。安装包再次读取 B 时先得到已保存的最近 20 条，再接收原生状态；实际运行的 8788 HTTP 并行读取中 A 约 0.07–0.19 秒、B 约 0.39–0.81 秒，B 上翻 100 条约 0.13 秒，旧页与首屏无重叠且游标保持。此会话持续产生新内容，记录是当次测量，不代表固定网络延迟或所有用户的首屏承诺。临时 HTTP 验收登录已退出，原手机绑定保留。

**Desktop 分页能力边界：**核验本机已安装 Desktop 代码，内部 `thread/turns/list` 与 `thread/items/list` 有游标分页；目前网关跟随通道暴露的是完整历史请求与快照广播，未发现可用的分页参数。本次没有猜测调用、触发完整历史请求或改用 CLI 接管原会话。原生传输仍可能接收完整快照；本次减少首屏等待、展示投影及重复处理开销，并不声称已将 Desktop 原生传输改成分页。共享连接仍保留 Issue #65 的有界接收保护。

额外的 Python 公共 HTTPS 探针被 Cloudflare 以 403/1010 拒绝；该项未计为通过。固定域名的浏览器加载及窄屏回归已通过，访问安全设置未放宽。

原始证据保留于忽略目录 `.tmp/long-session-20261023/`：协议核验、性能样本、浏览器结果、各平台构建清单及配置绑定哈希。仅保留当前 Test 安装包和必要记录，替代旧包与重复构建产物完成验收后清理。手机共享页面由网关更新，未改原生壳或重新安装手机 App；真实手机体验留给用户复测。

---

<a id="issue65-large-desktop-snapshot"></a>

# Issue #65 与跨平台 Web 复制验收（2026-10-23，未发布）

分支 `fix/issue-65-desktop-ipc-session` 保留已验收的 PR #63 与 Web 一键复制改动，产品提交 `16d6ef51ca42f3fe1da966db23c1f01833a1c35a`。桌面与手机版本仍为 `2.1.4-preview.1`，未推送 GitHub、未合并 main、未发布更新。

根因由只读原生 IPC 探针确认：用户指定的 B 会话快照约 89 MB，超过旧客户端 64 MiB 接收上限，触发共享连接断开，连带影响同一连接上的 A 会话。没有发现“会话链接导致 A 占用 B 连接”的证据。接收上限改为有界的 256 MiB，并以最多 1 MiB 分块读取；出站请求仍维持 64 MiB 限制。不会因此发送、恢复或切换原会话，也不会把完整原始快照传给手机。

| 范围 | 本轮证据 |
| --- | --- |
| 回归 | 新增 4 项：超过 64 MiB 的快照、Unicode、两个会话后续增量、分页体积、分片读取、非法长度拒绝及出站限制。定向 Bridge 85 项中 83 通过、2 跳过；CLI 41/41；平台 14 项中 11 通过、3 跳过；Web/原生复制 8/8 |
| 真实 A/B | 源码和已安装 Mac 包中的编译 IPC/服务模块均完成原生只读连接。后者 A 1.57 秒、B 6.47 秒，两者保持连接，B 最近 20 行约 12 KB；原会话 id/owner 匹配。随后通过实际运行的 Mac 8788 HTTP 接口复验：B 首次分页约 7.05 秒，后续 A/B 均为 connected、原 id 匹配、无恢复动作，分别返回 20 行约 12/94 KB。分页体积随最新聊天内容变化；没有把约 89 MB 原始快照传给浏览器，也没有发送消息、改变草稿或调用模型。耗时仅为当前机器和会话测量 |
| Mac arm64 Test | 完整构建及签名检查通过，360 个 Web 文件匹配。已安装编译模块 4/4；本机钥匙串确认后，经正常 App 入口启动 8788，通过实际服务 A/B 与 HTTP/HTTPS 一键复制验收。正式版进程和文件、认证及全部 14 条原有效绑定保留。人工操作阶段界面语言由前序基线变为英文，保留当前选择；其余受保护设置不变 |
| Windows x64 Test | F 盘完整原生构建、NSIS 覆盖安装，706 个安装文件匹配；二维码、完整 ConPTY、独立 Test 数据与自启动检查通过。已安装编译模块 4/4；普通桌面 GUI、8788 启动和版本资源 304 通过。正式版、原配置、有效手机绑定和用户已启用的网络变化检测选项保留；GUI 旧夹具的“必须关闭”前提已修正，仅续验、未重复安装 |
| Windows 网关 Web | 实际安装服务提供脚本，macOS 上真实 Chromium 访问 Windows 的局域网 HTTP 地址，点击 → 系统粘贴逐字验证中文、emoji、多行文本、延迟 600ms 的 30,010 字符正文及弹窗内源码；无原生手机桥接，`isSecureContext=false`、现代 Clipboard API 不存在，未出现手动复制窗口，草稿不变。此项明确为浏览器客户端访问 Windows 网关，不冒充 Windows 本机 Edge 或手机真机验收 |
| Ubuntu x64 Test | 原生 DEB 已由用户 sudo 覆盖安装，713 项应用文件及 3 项包管理文件逐项匹配。已安装编译 IPC 4/4、实际桌面 GUI、8788 启动、资源 immutable/304 及原配置绑定保留通过。保留原 `localAccess=false`，以虚拟机局域网入口验收；未为测试开放本机网页访问 |
| Ubuntu 网关 Web | Ubuntu 真实桌面中使用既有 Electron Chromium，保持沙箱和网页安全设置、关闭 Node 集成，无原生剪贴板桥接及权限自动批准。访问已安装服务的 HTTP 入口，原生鼠标点击 → 系统粘贴验证中文、多行、延迟长正文和弹窗源码逐字一致；草稿不变，无手动复制框。验收用浏览器已退出，Test App 与网关保持运行 |

三端各完成原生接收大快照回归；真实 A/B 原会话位于 Mac，因此 Windows/Ubuntu 的原生 IPC 合成大快照验收不冒充原会话实测。手机原生包未更新，手机真机点击复制仍由用户继续实测。

收尾发现 Mac 和 Ubuntu Test 均启用同一个 Cloudflare 域名，实际 HTTPS 请求曾返回 Ubuntu 实例，导致 Mac 的短期配对授权不匹配。用户明确选择域名保留给 Mac：仅通过正常控制接口关闭 Ubuntu Test 的该入口并重启该 Test 网关，保留局域网、凭据、其他配置和原绑定；正常保存将缺省网卡选择显式记为 `null`，仍为自动选择。固定域名随后连续核对为 Mac 实例，HTTPS 一键复制复验通过。没有修改 DNS、正式版或 Mac 入口配置。

安装后验收通过再清理旧 Test 与重复产物：Windows 1,271,041,272 字节、Ubuntu 1,485,982,308 字节、Mac 660,562,967 字节（均为文件逻辑大小，不是磁盘实际释放量）。保留当前已安装 Test、Windows/Ubuntu 最新安装包、源码归档、配置绑定及必要验收记录。Windows 产物始终在 F 盘，构建与 Ubuntu 串行进行；清理后再次核对正式版和原绑定。

本地构建和验收证据保存在 `.tmp/issue65-20261023/`，Windows 对应文件全部位于 F 盘。本轮没有更新手机原生包；Web 复制沿用上一轮已验证的共享实现与原生 App 适配。操作系统或浏览器明确拒绝剪贴板写入时仍保留手动兜底，不宣称绕过权限。

**English:** Issue #65 was reproduced as an oversized Desktop snapshot closing the shared IPC stream. The bounded receive budget is now 256 MiB with 1 MiB reads; outbound limits remain unchanged. All three Test installations passed native IPC, startup and preservation checks. Actual A/B sessions were verified through the running Mac gateway without sending or activating turns; Windows/Linux used native synthetic large-snapshot regressions. Browser copy/paste passed against Mac HTTP/HTTPS, Windows HTTP from macOS Chromium, and Ubuntu HTTP in a sandboxed native Electron browser. The user's shared Cloudflare hostname was isolated to Mac by disabling only the Ubuntu Test entry as explicitly authorized. Original bindings remain valid, redundant Test artifacts were removed, and no code was pushed or released.

---

<a id="web-clipboard-one-click"></a>

# Web 一键复制本地验收（2026-10-23，未发布）

分支 `fix/web-clipboard-one-click` 从已验收的 PR #63 集成提交 `f0bbdad` 新建，保留该轮网络恢复功能。产品提交 `76ef57e`、`4680695`；本机最终 Test 包源码为 `46806959d8940470ebfff5051cb507d7542a7c8e`，版本仍为 `2.1.4-preview.1`。未推送 GitHub、未合并 main、未发布更新。

- 复现并修复普通 Web 只尝试 Clipboard API、局域网 HTTP 直接进入手动复制窗口的问题；已读取文本在点击内立即复制，完整正文通过 Promise ClipboardItem 保留原始手势，兼容路径恢复原焦点和选择。读取失败或浏览器拒绝不能显示成功；兜底窗口提供新点击重试。
- Node 定向回归 **158 项全部通过**，包括 8 项复制用例、分页正文与版本校验、Claude/DSH 的原生可信点击桥接、资源白名单及启动恢复。原生剪贴板脚本没有变更。
- 真实 Chromium 的安全 loopback、普通局域网 HTTP、固定 HTTPS 入口完成按钮点击 → 系统粘贴检查。消息、延迟完整正文、代码、全屏 Mermaid 源码保留中文、emoji 和换行；HTTP 明确验证 `isSecureContext=false`、`navigator.clipboard` 不存在时仍能复制。草稿内容保持不变。
- 390px 窄屏完成普通消息、延迟正文、代码复制；1280×800 浏览器完成 Markdown 15 项、Mermaid 全屏 22 项检查。初次超大窗口下，全屏夹具未满足缩放后必须可平移的前提；限定标准窗口后通过，未因此改动缩放或拖动逻辑。
- Mac arm64 独立 Test 已构建、覆盖并启动 8788。360 个打包 Web 文件与源码归档匹配，签名和包内二维码验证通过；固定 HTTPS 刷新后确实加载最终脚本。正式版进程/文件、网络设置、原 Test 配置及 **12 个有效登录绑定记录**保持不变。
- Mac、Windows、Linux 网关共用此次 Web 源码；本轮只更新 Mac Test。Windows/Ubuntu 安装包、Android/iPhone 原生 App 未重装；Chromium 窄屏不等同于 iPhone Safari 或 Android 浏览器真机验收。浏览器或系统明确禁止自动复制时仍需使用兜底操作。

本地日志与构建清单位于 `.tmp/web-clipboard-20261023/`、`.tmp/web-clipboard-final-20261023/`，不提交临时文件或任何配置、凭据和绑定数据。

**English:** local one-click Web clipboard support covers direct and delayed text, LAN HTTP compatibility, modal source copying and a fresh-click retry. All 158 targeted tests passed, with real Chromium copy/paste checks over loopback, LAN HTTP and the fixed HTTPS entry. The Mac 8788 Test was rebuilt and started with configuration, binding records and the formal app preserved. Other native packages were not rebuilt, and physical Safari/Android-browser acceptance remains separate.

---

<a id="pr63-network-adaptation"></a>

# PR #63 可选网络恢复本地验收（2026-10-23，未发布）

分支 `feature/pr63-network-adaptation-opt-in` 基于 `v2.1.4-preview.1`（`4c251de`），通过合并保留 [@qybgh](https://github.com/qybgh) 的 [PR #63](https://github.com/try2love/codex-mobile-bridge/pull/63) 全部 8 个原始提交；修订另行提交。Test 包源码固定为 `11bbba74b81d88c6b6a46a29f3eaf60da953d4ca`，版本仍为 `2.1.4-preview.1`，未推送 GitHub、未合并 main、未发布更新。

- 默认关闭「网络变化自动恢复」。桌面网关的「网络访问」和登录后的 Web/手机「应用管理 → 网关连接」共享即时保存的开关；关闭时不启动后台网卡/路由变化监视器。开关单独保存，普通配置表单不会覆盖手机端刚保存的值。保存结果不明时只读回查，不重放写入。
- 开启后使用平台原生事件与 30 秒低频兜底，合并短时事件并等待地址稳定。同 IP 续期不重绑，绑定失败使用有上限的退避，仅发布实际成功监听的地址。
- 修正 Windows 网卡结构及 IPv4 地址偏移；旧 IP 选择逐项迁移为唯一网卡身份，保留多网卡和旧字段。迁移只在明确启动时保存，不由状态读取写盘。歧义匹配不扩大访问范围。
- Quick Tunnel 的局域网地址变化不直接触发重建；路由变化先留恢复时间，再检查当前自有进程的本机就绪端点。连续明确失败后才有限重建，且有冷却时间；未知健康结果不当成失败。固定域名隧道、Tailscale 等仍使用原有恢复机制。

| 范围 | 当前证据 |
| --- | --- |
| 完整源码回归 | Python discovery 2,127 项：2,046 通过、81 跳过。前端 876 项：875 通过、1 跳过。最终迁移、控制与网络修订另做定向复验；首次沙箱禁止本机监听的检查在获准监听后通过，没有修改产品代码绕过测试 |
| 原生平台 | Mac 原生路由监视器创建/关闭通过；Windows、Ubuntu 各 80 项定向测试通过，涵盖平台枚举、运行时、真实回环监听地址变化和断开恢复、鉴权控制、旧配置迁移及 Quick Tunnel 策略 |
| 浏览器 | 真实 Chromium 中英界面，宽屏与 390px 手机视口：默认关闭、打开不写入、单次切换单次写入、设置复用、CSRF、丢响应后只读确认、未知状态冻结和无横向溢出通过 |
| Mac arm64 Test | 新冻结后端通过 25 项回环与本机控制检查，含启停/重启持久化和合成可信手机会话保留。已覆盖并启动 8788；实际 App 确认开关未启用，固定 HTTPS 入口在真实浏览器中显示登录页。正式版进程/文件不变，原登录会话保留；仅为 Test 的旧局域网选择新增 `lanInterfaces`，原字段保留 |
| Windows x64 Test | 新冻结后端与完整 NSIS 包已覆盖安装，706 项载荷、二维码、完整 ConPTY、F 盘数据指针和独立 Test 自启动检查通过。普通桌面会话的实际 GUI、新开关默认关闭、8788 启动及版本资源 immutable/304 通过；正式版、原配置和有效手机登录记录保留。GUI 续验仅修订窗口可见性检查脚本，未重装或修改产品源码 |
| Ubuntu x64 Test | 新冻结后端和独立 DEB 已覆盖安装，713 项应用载荷及 3 项包管理文件匹配。实际 GUI、新开关默认关闭、8788 启动与静态资源缓存通过；保留原 `localAccess=false`，网页验收使用实际监听的局域网入口，未为测试修改配置。正式版、原配置与有效手机登录记录保留 |
| 手机 | 使用现有 Android/iOS App 加载网关共享 Web 控件，无原生代码或应用标识变化。本轮手机布局为 Chromium 视口验收，未冒充 Android/iPhone 真机触控验收 |

测试以隔离配置、回环监听和受控网卡/路由/隧道事件验证 DHCP 地址替换、同 IP 续期、断网恢复及失败退避，没有修改用户真实网卡、释放 DHCP 租约或中断正式网络。手机中保存的旧 IP 不会因网关恢复自动变为新 IP；使用新地址、重新扫码或稳定域名连接，原认证与绑定继续保留。真实物理切网和手机跨 IP 重连由本轮 Test 继续实测。

Windows 构建与临时产物均在 F 盘，与 Ubuntu 虚拟机构建串行进行；复用既有依赖，未安装新软件。验收后清理 Mac 旧 Test 和重复中间产物约 841 MiB、Windows 本轮重复构建文件约 1.10 GiB（按文件逻辑大小），Ubuntu 本轮重复产物约 1.34 GiB（按已分配空间）。保留当前已安装 Test、唯一 NSIS/DEB 安装器、源码归档、清单与日志；上述口径不同，不作为三端实际释放空间的精确总和。详细本地证据位于 `.tmp/pr63-integration-20261023/`，不提交配置、凭据或编译产物。

**English:** this local, unpublished integration preserves all eight original PR #63 commits and adds default-off network recovery controls shared by desktop and authenticated Web/mobile clients. Native event monitoring, bounded fallback/retries, adapter migration and conservative Quick Tunnel recovery have targeted regression coverage on Mac, Windows and Linux. All three installed Test gateways passed startup, visible GUI and preservation checks; Windows and Ubuntu also verified versioned asset caching. No real DHCP lease or physical network was changed. Mobile viewport tests are distinguished from physical-device acceptance, and saved old-IP client addresses still require an updated address or stable hostname.

---

<a id="v214-preview1"></a>

# v2.1.4-preview.1 启动恢复验收（2026-10-22）

预发布分支 `release/v2.1.4-preview.1` 基于 main `de7b840`，整合 `fix/issue-62-startup-recovery` 已验收修订。桌面/手机发布版本 `2.1.4-preview.1`，手机构建号 36；iOS 系统版本 2.1.4。应用标识、签名身份、数据目录与绑定格式不变。本轮不合并 main，v2.1.3 保持稳定通道。

| 范围 | 已验收结果 |
| --- | --- |
| 启动与资源 | Node 回归覆盖资源有限重试、严格执行顺序、提前下载、不支持 preload 的回退、CSS 读取异常、超时取消及晚到结果。真实 Chromium 生产资源夹具覆盖窄/宽屏、减少动态效果、资源连续失败、外部统计脚本被 CSP 拦截、原生剪贴板时序、运行时异常和配对未知结果 |
| Mac / Cloudflare | 独立 8788 Test 实装后通过固定 Cloudflare HTTPS 入口；该次冷加载 6.87 秒、重复打开 1.43 秒，55 个资源复用缓存。此为该次网络测量，不是蜂窝网络速度承诺 |
| Windows x64 | 独立 Test 完整安装的 707 个文件逐项匹配（含 ConPTY），真实 GUI 和网关启动通过。旧缓存覆盖升级后 0.50 秒可用、48/54 个资源复用；再次打开 0.34 秒、54/54 复用 |
| Ubuntu x64 | 独立 Test DEB 的 745 个应用文件及 3 个包管理文件匹配，GUI/网关启动通过。旧缓存覆盖升级后 0.79 秒、48/54 复用；重复打开 0.42 秒、54/54 复用 |
| 缓存与保留 | Windows/Ubuntu 的 gzip、ETag 304、内容版本 immutable、旧哈希 no-cache、HTML no-store 通过，无运行时异常。正式版文件与配置不变，每端原 3 条 Test 登录记录保留；Mac Test 的原配置与绑定也保留。用户随后确认测试通过 |

上述实装验收使用源码指纹 `0c1d7b6e1ca79269c02eef0b7ad36c688f40a5527fe07eb4de3121cae542fe46`，Test 内部版本当时为 2.1.3；后端/原生源码与 v2.1.3 相同，使用已核验的正式原生运行时并重新打包全部候选 Web 资源。本预发布在此基础上仅统一版本与文档，公开包另由原生 CI 完整构建，不能把此前 Test 包称为公开预览安装包。测试只重试初始只读认证，不重放未知配对或消息写入；CSP 未放宽。

**English:** accepted macOS, Windows and Ubuntu Test installations verified startup, resource caching and settings/binding preservation before the preview version bump. Windows/Ubuntu old-cache upgrades reused 48/54 resources, followed by 54/54 on repeat visits. Timings describe the measured connections, not a universal mobile-network guarantee. Test artifacts and public preview artifacts are distinct; the public packages are built separately by native CI. No main merge or stable-channel replacement is part of this preview.

---

## v2.1.3 发布验收（2026-10-22）

本版整合已验收的缓存与 Windows 包体优化、Mermaid、PR #51/#52、PR #40 查询生命周期和多目标 Webhook，以及手机弹窗、焦点与回答卡片定位修复。桌面与手机版本统一为 2.1.3，Android/iOS build 35；沿用更新公钥、Android 签名和 iOS 正式应用标识。

- 本机完整 Python discovery：2,057 项，2,018 通过、39 项按平台跳过；包含已有原生 macOS 夹具。前端：849 项，848 通过、1 跳过；更新器：33 项，32 通过、1 跳过。首次前端运行的两项 loopback 监听被沙箱拒绝，以相同代码在允许本机监听后重跑通过。
- 手机更新选择：Java/Swift 均通过；下载与安装恢复专项分别通过 14、47、38、26、23 项。发布资源与清单检查 8 项通过。
- Windows CI 原失败是两终端隔离测试在输出文件创建后立即读取；受控 Windows 夹具证实文件存在时内容可仍为空。修订等待后续完成标记，保留原内容和第二终端仍存活的断言，不延长超时、不修改产品终端实现。已有 Windows Python 3.11 定向修订复验 20/20 通过；原失败未在基线 20 次中自然重现。本轮完整 GitHub CI 的 7 项任务全部通过，包括 Windows Python 3.9/3.13、macOS Python 3.13、Ubuntu Python 3.9/3.13，以及桌面和手机检查（运行 39656034549）。
- Android API 35 模拟器与 iOS 18.2 模拟器均完成正式应用标识下 2.1.2 → 2.1.3 覆盖安装；电脑列表、当前电脑和 Cookie 命名空间保留，实际 WebView/原生认证沿用升级前的合成可信会话，无需重新登录。Android 沿用原签名，构建号 34 → 35；iOS 同样为 build 35。此项是隔离模拟器升级证据，不等同于新正式包真机验收。
- 正式构建固定在标签 `v2.1.3`（`fa483c4545d773b5d0e6002d2d20842f75ac1e0f`）。[发布构建 39658137984](https://github.com/try2love/codex-mobile-bridge/actions/runs/39658137984) 的 8 个任务全部通过，覆盖 macOS arm64/x64、Windows x64、Linux x64/arm64 和 iOS。桌面包在对应原生架构构建；Mac/Windows 包完成真实窗口、登录配对、更新与回滚检查，Windows NSIS 安装逐项核对载荷并运行包内原生终端检查，Linux DEB 安装及 AppImage 解包启动均通过。
- Windows 正式 ZIP 包含锁定版本 `1.25.260930003` 的 6 项 ConPTY 组件；语言资源仅保留 en-GB、en-US、zh-CN、zh-TW。各桌面包更新公钥与源码一致；Windows PEM 的 CRLF 差异已通过规范化及 DER 公钥比较确认不改变密钥。Android 正式 APK 重新执行 aapt/apksigner，原签名、包名、2.1.3/build 35 均通过；iOS IPA 的主 App 与两个扩展使用正式标识，包内手机脚本与源码一致。

| 补充隔离验收 | 结果与边界 |
| --- | --- |
| Mac arm64 | 使用已发布 2.1.2 ZIP 和本次正式 ZIP，完成旧版更新工作进程的真实替换、重启及故障注入回滚；四份配置逐字节不变，升级前建立的可信手机 Cookie 在升级和回滚后继续有效。新包冻结网关通过 115 项 Webhook 回环检查 |
| Windows x64 | CI 的 NSIS 安装、窗口启动、终端、更新与回滚通过；用户设备 F 盘上的真实 2.1.2 → 2.1.3 隔离更新事务亦通过，故障注入后恢复旧包，四份配置原字节和原可信手机绑定保留。SSH Session 0 事务结果不冒充普通桌面的交互 GUI 验收，后者由原生 CI 覆盖 |
| Ubuntu x64 | 在用户既有虚拟机中以独立目录解包运行 2.1.2 → 2.1.3 → 2.1.2；四份配置原字节和旧 QR 可信绑定均保留，新冻结网关通过 115 项 Webhook 回环检查。此项是版本切换兼容检查，不冒充系统级 dpkg 升降级；真实 DEB 安装由上述原生 CI 覆盖 |
| Android / iOS | 模拟器正式标识覆盖升级及旧可信会话认证通过，范围如上。此前用户已在独立 iPhone Test 确认本版手机弹窗、焦点和回答框定位修复；没有将该反馈称为本次正式 IPA 真机签署验收 |

上述 115 项为相同协议夹具在各平台复验，不累计成不同功能项；所有新一轮通知验收均使用回环接收器，没有向真实机器人发送消息。日常正式版、Test、账号配置与手机绑定不作为破坏性测试目标。运行记录保存在本地 `.tmp/release-v213-20261022/`，临时数据、凭据和安装包不提交源码。

正式候选的[完整源码 CI 39658147614](https://github.com/try2love/codex-mobile-bridge/actions/runs/39658147614) 7 项全部通过。Mac 任务首轮因 GitHub 执行器容量不足、未获得 runner 而取消，单独补跑后通过，没有修改产品代码绕过测试。15 个草稿附件已从 GitHub 重新下载，GitHub 资产摘要、14 项文件校验和及三种桌面更新载荷的签名清单均核对通过；下载的校验和文件与本地独立整理结果一致。版本号、应用标识、移动构建号及贡献者记录已统一；发布仅在全部验收结果通过后公开。

**English:** v2.1.3 uses native CI builds for both macOS and Linux architectures, Windows x64, and official iOS identifiers. All seven source CI jobs and eight release workflow jobs passed. Additional isolated checks exercise the actual 2.1.2 → 2.1.3 update and injected-failure rollback on Mac/Windows with retained configuration and trusted sessions; Linux bundle switching is distinguished from CI DEB installation, and mobile simulator upgrades are distinguished from physical-device acceptance. Fifteen draft attachments were downloaded again and verified against asset digests, all fourteen file checksums and the signed desktop update manifest. Everyday formal/Test profiles are preserved.

<a id="webhook-multi-target-acceptance"></a>

# 多目标 Webhook 与手机弹窗本地验收（2026-10-22，未发布）

桌面网关候选为 `70ed6efdf71cc642dd2627c9da9cc046eea1b50e`。手机焦点修订 `d2020b18e45d` 安装后收到严重交互回归反馈，已在独立分支 `bugfix/issue60-ios-input-recovery` 的 `6acebf9556e9` 中撤回；恢复候选的整个 `mobile/` 源码与 `70ed6ef` 相同。网关资源未改变。版本仍为 `2.1.2`、手机构建号 `34`；未推送 GitHub，也未发布新版。

本轮补齐多个同类或不同服务的 Webhook、独立目标编辑与发送、跨进程保存保护、已保存启用状态、紧凑操作布局，以及手机原生菜单对弹窗的让位。旧单目标配置与凭据保留；普通读取脱敏，主动查看与测试均限定已选目标。

| 范围 | 当前证据 |
| --- | --- |
| 源码 | Python 201 项中 199 通过、2 跳过；桌面/Web Node 840 通过、1 跳过。首次 Node 运行的两项回环服务测试受沙箱端口限制，允许回环后定向重跑通过。恢复候选手机脚本 33/33 通过 |
| 打包后端 | macOS、Windows、Ubuntu 的冻结网关各通过相同的 115 项真实回环 HTTP/桌面工作进程检查，包含五种服务协议、签名、认证与 CSRF、脱敏、多目标增删改查、失效目标拒绝及跨进程可见性；没有向真实机器人发送本轮验收消息 |
| 界面 | 实际浏览器核验桌面 900px、手机 390px 的中英文布局，无横向溢出；配置选择与添加同行、地址查看同行、底部操作分组。多目标交互及弹窗菜单信号检查通过 |
| macOS arm64 | 独立 Test 已替换并启动 8788，实际窗口布局已核对；正式版、配置及手机绑定保护检查通过 |
| Windows x64 | 构建、临时文件与验收均在 F 盘；独立 Test 已覆盖安装，705 个安装文件与候选一致，真实 GUI 和 8788 启动检查通过；正式版、配置及绑定保留 |
| Ubuntu x64 | 用户完成覆盖安装后，715 个文件与冻结包一致，真实 GUI、8788 启动、静态资源缓存与正式版/配置/绑定保护检查通过 |
| iOS | 用户确认 `70ed6ef` 的弹窗“更多”入口与紧凑布局通过。`d2020b1` 覆盖安装保留了 5 个电脑连接及偏好，但用户反馈蓝框消失后会话无法唤起输入法且点击无响应；该修订不通过，已撤回。恢复包覆盖安装后，5 个电脑连接及偏好再次核对不变；用户确认会话按钮与普通输入框已恢复，补充回答框的键盘后定位以及列表返回高亮单独修订 |
| Android | 新 APK 已构建，原包名、版本与签名保持一致；包内共用脚本与源码字节一致。本轮未连接 Android 真机 |

已撤回的焦点修订曾在实际 Chromium 中通过按钮轮廓与输入方式切换检查，但该检查遗漏真实 WKWebView 的会话触摸、键盘弹出与点击链路，不能支撑完整可用性。当前 Chromium 触摸对照仍能聚焦并触发点击，尚未复现用户的 iPhone 故障；全页触摸监听导致根节点样式变更属于待验证原因，而非已确认根因。用户已确认回退后普通输入与按钮恢复。

随后按三个独立分支修订：`8665e05` 只在紧凑布局返回列表后清除会话选中背景，并限制无悬停设备的列表悬停背景；宽屏当前会话标识保留。`6964f48` 在原生手机键盘改变视口时，只校正当前回答卡片所属滚动区；不转移焦点、不修改草稿、不截获触摸或输入事件。`22a9744` 给账号管理、第三方通知与应用管理的标题设置初始焦点，保留按钮 Tab 导航，不修改通用弹窗或输入处理。

新修订通过移动脚本 36/36、账号/导航/弹窗/资源与布局 Node 132/132、Web 资源 Python 8/8。真实 Chromium 的三个客户端紧凑触摸进入/返回与宽屏选中态共 6 个场景通过；回答框在 844→500px 视口变化后无需输入即进入可见区，保持原焦点，重复事件、失焦、普通输入框与部分可见长回答框不被滚动。弹窗合成页核验初始焦点从按钮改为标题；补充提交 `3173754` 仅去掉这些非交互标题自身的浏览器默认轮廓。最终生产 CSS 独立复核：三个标题均无轮廓，Tab 后按钮仍显示键盘焦点框，触摸输入可键入中文。以上是浏览器与源码证据，不能替代 iPhone 真机的键盘动画和按钮颜色验收。

后续候选 `2e4d7f87e4f013ddce9f613ecf4421ff3212951a` 已编译 Mac Test、签名 iOS Test 和 Android APK。Mac 独立 Test 已覆盖并启动 8788，正式版进程、配置与绑定核对不变；5 个修改后的已安装 Web 文件与源码一致，实际首页除运行时安全 nonce 外一致并保持 no-store，三个脚本/样式的内容与 304 重新校验通过。本机网页入口按原配置保持关闭，资产验收使用原局域网入口。iPhone Test 覆盖安装并启动，5 个电脑连接及全部偏好逐项相同。用户随后确认列表返回、弹窗按钮与回答卡片等操作基本正常，剩余返回按钮、Webhook 地址框及刚进入聊天的输入框仍出现蓝色边框，未把颜色验收记为全部通过。Windows/Ubuntu 仍是已通过验收的 `70ed6ef`，未将这次仅在 Mac/手机安装的焦点后续修订记作远端已更新。

针对剩余蓝框，独立分支 `bugfix/issue60-mobile-control-focus` 只调整两个通知子弹窗的标题初始焦点，并添加原生手机宿主的控件样式：关闭默认蓝色触摸高亮，保留中性贴边焦点提示，主按钮使用高对比内圈；普通 Web、终端辅助输入及勾选控件不受该规则影响。没有修改 `mobile/`、触摸监听、键盘处理或草稿逻辑。Node 50/50 和资源 Python 5/5 通过；完整生产 CSS 的浅/深色 × 原生手机宿主/普通 Web 共四个实际 Chromium 场景通过，包含子弹窗初始标题、Tab 导航、触摸点击和中文文本插入。浏览器验收发现主按钮样式优先级不足并在编译前修正。该证据未确认 iOS 初入聊天时的实际焦点来源，也不等同于真实手机 IME 组合输入验收。候选 `95153e59f7d8` 只编译 Mac Test；iOS/Android 原生包沿用 `2e4d7f8`。 Mac Test 已覆盖安装并启动 8788，3 个变更资源与源码一致，首页及时刷新及样式 304 重新校验通过；正式版文件与进程、原配置及手机绑定核验不变。iPhone 无需重装，退出到电脑列表再进入原 Mac 连接即可复测，颜色结果等待用户确认。 安装验收后又清理 14 项本轮重复产物及旧 Mac Test 包，逻辑文件大小约 1.30 GiB（不等于 APFS 实际释放空间）；当前 DMG、已安装 App、原手机测试包和记录保留。

用户对 `95153e5` 的反馈进一步区分了剩余问题：Webhook 当前配置仍有蓝色选中框，新建会话关闭按钮及普通聊天输入框有灰色外框，补充回答框在输入中仍会主动移位。独立分支 `bugfix/issue60-mobile-focus-residual` 的 `84a5849` 将 Webhook 持久选中样式改为中性填充和字重，为 Codex/Claude/DSH 新建弹窗指定标题初始焦点，并仅取消原生手机普通聊天输入框的附加轮廓；输入框边框与光标保留。`bugfix/issue60-answer-focus-once` 的 `4847b4d` 将回答卡片校正限制为每次聚焦最多一次：首个 1 秒内等待 120ms 视口稳定，输入、中文组合输入、手动触摸/滚轮滚动或失焦即取消待执行校正；没有强制失焦、拦截输入、修改草稿或全页触摸样式切换。

集成候选 `0af8fb61cabc` 的 Node 163/163、资源 Python 5/5 通过。旧实现的连续键盘尺寸变化用例先复现二次移位，新实现及真实 Chromium 隔离夹具确认首次必要校正仅写一次滚动位置，随后输入及视口变化不再由该辅助逻辑滚动；浏览器自身的焦点滚动未被禁用。生产 CSS 检查确认选中 Webhook 无外框、创建弹窗标题初始聚焦、普通手机输入框无附加轮廓，其他控件与普通 Web 的焦点样式保留。Mac Test、iOS Test 和 Android APK 均已构建，签名及变更资源与冻结源码核验一致。Mac 8788 已覆盖启动，正式版文件/进程、配置与绑定保护核验通过；4 个已安装 Web 文件、实际首页及三项静态资源内容和 304 重新校验通过。iPhone 独立 Test 已覆盖安装并启动，5 个电脑连接及持久偏好相同，仅当前 Mac 连接的最近打开时间更新。用户随后完成本候选 iPhone 复测，反馈“现在似乎是没有了这些问题了”；据此将本次反馈范围内的选中/焦点外框、回答卡片移位及基本输入点击记为实测未再复现，不外推为所有设备或场景均已验证。Android 无真机连接，Windows/Ubuntu 未重装该焦点候选。安装验收后清理 18 项重复中间产物和旧 Mac Test 包，逻辑文件大小约 1.43 GiB；当前已安装 App、DMG、iOS App、APK 与验收记录保留。

本地记录位于 `.tmp/issue60-feedback-20261022/`，包括归档和安装包哈希、配置保护摘要、截图及清理清单，不提交凭据或完整配置。Mac 和 Windows 的被替代 Test 包与重复构建产物已按精确路径清理；当前安装包、已安装 Test、签名资源及必要验收记录保留。Ubuntu 安装验收后已清理旧 DEB/AppImage 与重复中间产物，回收约 1.16 GiB，保留当前安装包、解包核验副本和共享缓存。焦点后续修订安装检查通过后，删除故障手机包、废弃候选、旧 Mac 安装包和重复中间产物，额外回收约 2.35 GiB；保留当前 DMG/iOS App/APK，以及用户已确认恢复基本输入的上一份手机包，等待新修订真机验收。

**English:** packaged gateways on macOS, Windows and Ubuntu passed the same 115-check loopback suite, followed by Test installation, GUI, startup and preservation checks. The user accepted iOS modal-menu and layout behavior, but reported that the subsequent touch-focus change prevented conversation input and interaction. That change failed acceptance and was reverted; all five saved computers and preferences remained intact, and the user confirmed normal input and buttons recovered. Three separate follow-ups address compact-list selection, focused answer-card visibility after keyboard resizing, and initial focus for selected management dialogs. The `2e4d7f8` candidate passed source and Chromium checks and was built for Mac, iOS and Android. Mac 8788 and the independent iPhone Test were upgraded and launched with preservation checks passed; the user accepted the interaction follow-ups while reporting remaining blue control outlines. A CSS-only mobile-host follow-up plus initial headings for notification subdialogs passed four light/dark browser scenarios and preserves keyboard focus visibility; native iPhone color acceptance remains pending. Windows/Ubuntu remain on the previously accepted gateway candidate. No GitHub push or release occurred.

The latest local candidate, `0af8fb61cabc`, removes the persistent Webhook selection outline and extra native-composer ring, starts new-chat dialogs on their heading, and bounds answer-card positioning to one initial correction. Typing, IME composition and manual scrolling cancel pending repositioning. Targeted Node checks (163), resource checks (5), and isolated Chromium scenarios passed. Mac 8788 and the existing iPhone Test were upgraded and launched; five saved computers and persistent preferences were preserved, with only the current connection's last-opened timestamp advancing. Android was built and signed. The user subsequently reported that the previously observed problems seemed absent on the iPhone retest. The reported outline, answer-card positioning and basic interaction cases are therefore recorded as no longer reproduced in that test, without extending the result to all devices or scenarios. Windows and Ubuntu were not upgraded to this focus-only candidate.

---

<a id="webhook-local-acceptance"></a>

# Webhook 服务预设本地验收（2026-10-22，未发布）

上一轮安装候选源码为 `e766d406cea87d9e2f0a962a765e675564ec2239`，分支为 `feature/issue60-webhook-notifications`，基于 main `d900c02`。Issue #60 的通用 Webhook 通道在本轮补齐通用自定义、飞书、钉钉、Discord、Telegram 的可编辑模板、可用字段说明、可选飞书/钉钉签名、服务业务响应检查及已保存地址的隐藏/查看；沿用既有通知策略、去重和重试。版本仍为 `2.1.2`、手机构建号 `34`；未推送 GitHub，未创建 Release。

首轮 `76867ec` 通过通用回环接收器检查，但用户真实飞书测试未收到消息。本轮授权对照确认：原通用 JSON 得到 HTTP 200 / 业务码 19002，正确飞书文本格式得到业务码 0，用户确认收到消息。因此本轮按服务协议检查响应，不再把飞书 HTTP 200 直接视为接受通知；首轮的通用接收器结果不作为飞书兼容证据。

| 范围 | 本轮证据 |
| --- | --- |
| 后端与界面 | 本次修订通过通知/桌面 Python 70 项、桌面/Web JS 118 项、鉴权与 CSRF HTTP 3 项；覆盖默认模板迁移、自定义正文保留、两种签名算法、密钥保留/更换/清除、业务失败判定及主动查看地址 |
| Web / 手机共享界面 | 390px 实际 Chromium 中通过 24 项检查；1200px 桌面生产页面配合合成 IPC 通过 22 项检查。覆盖五种预设、签名字段、地址隐藏/查看、非法输入、保存失败草稿保留及仅测试已保存配置；没有横向溢出 |
| 三平台打包网关 | macOS arm64、Windows x64、Ubuntu x64 各通过同一组 76 项真实回环 HTTP 检查：认证、CSRF、脱敏与主动读取地址、中文 JSON、各服务默认格式与业务失败、独立计算的飞书/钉钉签名、Discord 确认及 Telegram chat_id；隔离网关运行后均停止 |
| macOS arm64 | 新 Test DMG/ZIP、网关和签名核验通过；旧 Test 已替换，原配置与绑定保留，8788 启动正常。真实窗口中的服务选择与保存状态已检查；安装后的网关通过已保存配置向授权飞书机器人发送测试，飞书返回接受成功。正式 8787 进程和配置保持不变 |
| Windows x64 | 全部构建、临时与验收文件位于 F 盘，低优先级单任务构建；安装后 705 个载荷文件与候选逐项一致，二维码、真实 GUI、五种服务配置、8788 启动及静态资源检查通过。安装目录约 450 MB，包含 ConPTY；正式版、配置、可信手机会话、自启动项及已运行 DSH 均保留 |
| Ubuntu x64 | DEB/AppImage 构建通过；用户覆盖安装独立 Test DEB，715 个安装文件与候选逐项一致；真实 GUI、Webhook 控件及 8788 网关启动通过。正式版文件与进程、配置、可信绑定及独立 Test 自启动身份保留 |
| Android / iOS | 本次服务预设与地址查看只修改网关共享界面，可沿用原独立手机 Test，重新打开连接即可加载。首轮已生成签名 Android APK，并覆盖安装、启动独立 iPhone Test，12 项已保存偏好保持一致；本次未重新编译原生手机壳，也未把 Chromium 手机尺寸检查等同于真实手机验收 |

76 项检查是三种平台各自运行的相同功能检查，不累加为不同功能的测试数量。飞书有授权真实机器人接收确认及新版已安装网关的服务响应；钉钉、Discord、Telegram 本轮使用本机协议接收器验证，没有声称取得其真实账号的送达确认。服务接受与用户实际看到通知分别记录。未运行新的 GitHub 发布 CI，也不借用此前正式版结果作为本轮证据。

源码归档摘要、安装包哈希、配置/绑定摘要、运行结果和截图保留在本地 `.tmp/issue60-webhook-20261021/` 与 `.tmp/issue60-feishu-20261021/`；凭据及完整配置不提交。已安装 Test、当前安装包、共享构建依赖与验收记录保留；被替代的首轮 Test 包和本轮重复构建目录仅在安装验收通过后按精确路径清理。

**English:** the revised, unreleased candidate supplies five editable presets, Feishu/DingTalk signing, service-specific success checks and explicit saved-endpoint visibility. All three packaged gateways passed the same 76-check loopback suite, followed by Test installation, visible GUI, startup and preservation checks. Windows compared 705 installed files; Ubuntu compared 715. Formal apps, settings and trusted phone bindings remain intact. The user confirmed receipt from the authorized Feishu bot, and the newly installed macOS gateway also obtained a successful Feishu response; other providers have protocol-fixture evidence only. Existing mobile Test apps load the shared UI without a native rebuild. No GitHub push, release CI or new release occurred.

---

<a id="mermaid-preview-acceptance"></a>

# Mermaid 预览本地验收（2026-10-21，未发布）

本轮候选为 `31cc463434a01c83f51abcf805cfee2350d6e1f4`，开发分支为 `integration/mermaid-preview-test`。范围为聊天与 Markdown 文件中的图表预览、源码切换及复制、全屏缩放、流式与缓存复用，以及 iOS 子页面导航修复。用户已反馈测试通过；本节记录本地 Test 验收结果，版本号仍为 `2.1.2`、手机构建号 `34`。后续仅合并源码与文档，不构建 App 或创建新 Release。

| 范围 | 本轮证据 |
| --- | --- |
| macOS arm64 / Web | 实际打包网关加载生产资源，通过 19 项浏览器检查；包含中文 SVG 实际解码、源码、全屏缩放、流式状态、缓存复用、无效内容回退及 CSP。用户已确认宽屏 Web 图表正常 |
| Windows x64 | 独立 Test 安装后 705 个文件与候选载荷一致；GUI、二维码及网关启动通过。已安装网关配合 Chrome 通过相同的 19 项实际图表检查，JS 错误及 CSP 违规均为 0，中文截图已核对 |
| Ubuntu x64 | DEB/AppImage 构建通过；DEB 覆盖安装后 715 个文件与包内一致，Test 安装与自启动身份独立，GUI 与网关启动通过。已安装网关配合可见 Electron 窗口通过 19 项实际图表检查，JS 错误及 CSP 违规均为 0，中文截图已核对 |
| Android | 独立 Test 已提供给用户；用户确认 App 能正常加载图表。共享渲染功能与 Web 使用同一实现 |
| iOS | 完整 App 在 iOS 18.2 模拟器中复现原导航拦截；仅加入精确 Mermaid 子页面许可后，19 项真实图像、源码、全屏、流式与缓存检查通过。独立 iPhone Test 已覆盖安装并启动，用户确认图表与全屏缩放正常 |
| 原生导航与移动资源 | 真实 Swift URL 判断检查通过，覆盖直连/中继路径、外域及额外路径/query/fragment 拒绝；移动源码测试 30/30 通过。保留预览壳主框架导航拒绝 |
| 配置与绑定 | Windows、Ubuntu 覆盖安装及启动前后，正式版与 Test 的配置、可信绑定、自启动隔离检查通过；iPhone Test 的 10 项保存设置逐项一致。独立 Test 未替换正式 App |

19 项浏览器检查分别验证每个平台，不累加为不同功能的测试总数。覆盖流程图、时序图、状态图、类图、饼图和 ER 图；确认图表图片实际解码，而非仅存在 SVG 字符串。检查还包括引擎按需加载、未变化内容复用缓存、源码原文保留、后续流式文字不关闭全屏或重置缩放、未闭合代码块保留源码，以及图表不撑宽页面。

iOS 根因为完整 App 的导航代理只允许 HTML 预览壳，取消了 Mermaid 子页面导航；简化 WKWebView 检查未包含该限制。本轮只增加当前网关下精确子页面地址的许可，未放宽外部导航、主页面导航、认证或 CSP。Web 更新不能替代这项原生 App 修复。

以上为本地 Test 构建、安装和实测记录，不借用 v2.1.2 的历史 CI 结果作为本轮证据。macOS Intel、Linux ARM64 及正式标识 iOS 的新发行构建不在本轮记录范围内；尚未执行新的全平台发布 CI。原始日志、截图、包哈希和清理清单保留在本地 `.tmp/mermaid-platform-20261021/`，不提交配置、账号或聊天数据。

新版 Test 验收后已清理旧测试 App、安装包和重复构建产物：Mac 约 2.23 GiB、Windows 约 2.41 GiB、Ubuntu 约 3.82 GiB。当前 Test、必要记录和复用缓存保留，清理后复核正式版、配置、绑定及 Test 网关正常。

**English:** the local Mermaid candidate passed real packaged rendering checks on macOS arm64, installed Windows x64 and Ubuntu x64 gateways, plus full-App iOS simulator checks. Each 19-check run covers actual image decoding, source, fullscreen, streaming, cache reuse and CSP; these are not additive counts of distinct features. Users confirmed Android/Web rendering and iPhone diagram/fullscreen behavior, then accepted the round. Independent Test upgrades retained configuration and trusted bindings. The iOS fix narrowly permits the expected diagram subframe; it does not weaken top-level navigation or authentication. This is local acceptance, not a new release or cross-platform release CI result.

---

<a id="v212-platform-status"></a>

# v2.1.2 正式发布验收（2026-10-20）

桌面与手机版本统一为 `2.1.2`，Android/iOS 构建号为 `34`。本轮以终端交互为主，改善 OpenCode 类终端 CLI 的触摸滚动。桌面 appId、数据目录、更新公钥、手机包名与绑定存储方式保持不变；Android 沿用原发布证书，iOS 沿用正式应用标识及扩展标识，不采用临时 Test 标识。

| 范围 | 本轮证据 |
| --- | --- |
| 产品实测 | 用户已实测 Mac、Windows、Ubuntu、Android 和独立 iPhone Test；覆盖终端直接输入、中文输入法、Enter/Tab、触摸滚动、OpenCode 交互、字号及退出布局。Windows 10 的鼠标信号使用包内 ConPTY 验证；Test 安装目录逐文件与打包目录核对 |
| 本地完整检查 | Python 源码检查 1,997 项中 1,918 通过、79 条件跳过；前端 800 通过、1 条件跳过；更新器 32 通过、1 条件跳过；移动共享资源 29 通过、iOS 资源/源码包边界 6 通过。不同分组存在重叠，不累加为独立总数 |
| 跨平台 CI | [完整 CI](https://github.com/try2love/codex-mobile-bridge/actions/runs/39307261300)全部通过：Windows / Ubuntu 的 Python 3.9、3.13，macOS Python 3.13，以及前端、更新器和移动端更新检查 |
| macOS arm64 / Intel x64 | [原生打包工作流](https://github.com/try2love/codex-mobile-bridge/actions/runs/39307265826)通过 DMG/ZIP、嵌套签名、已打包 App 启动、鉴权、通知、HTTPS、配对及更新控制器检查；更新成功与失败回滚均保持配置和原可信手机会话 |
| Windows x64 | [同一原生构建](https://github.com/try2love/codex-mobile-bridge/actions/runs/39307265826)完成 NSIS/ZIP；实际安装器安装后 741 个载荷文件逐项 SHA-256 核对，安装后 GUI、二维码与冻结终端检查通过。另验证登录、HTTPS、配对、通知和更新成功/失败恢复，保留配置及原可信手机会话 |
| Linux x64 / ARM64 | [原生构建](https://github.com/try2love/codex-mobile-bridge/actions/runs/39307265826)完成两种架构的 deb/AppImage；deb 安装、AppImage 解包启动及网关检查通过。Linux 保持实验性支持，使用安装包手动升级 |
| 真实旧版桌面覆盖升级 | 官方 v2.1.1 macOS arm64 App 与本轮原生 CI 的 2.1.2 ZIP 在隔离目录完成实际替换；另注入替换失败并恢复旧 App。两轮均逐字节保留网关、桌面、通知和订阅配置，原扫码可信手机 Cookie 仍通过认证。没有替换日常正式 App 或数据 |
| Android 覆盖安装 | 已发布 v2.1.1/build33 APK 在隔离 Android 35 模拟器中直接覆盖为 2.1.2/build34。签名证书和首次安装时间不变，保存的电脑与设置保留，重开后仍使用同一可信持久会话；最近访问时间及绑定密文正常刷新 |
| iOS 构建与覆盖安装 | [原生 iOS 构建](https://github.com/try2love/codex-mobile-bridge/actions/runs/39306057821)通过未签名 IPA 与源码包检查。在 iOS 18.2 模拟器中，正式标识的 v2.1.1/build33 覆盖为 2.1.2/build34 后，电脑列表、当前电脑、Cookie 命名空间和原可信持久会话保留，重开无需登录 |

本轮发布检查修正了测试夹具误用 CI 登录 Shell 配置、Windows 路径分隔符写死的假设，保留原行为断言。Windows 发布流水线新增实际 NSIS 安装后的全文件 SHA-256 对比，并从安装目录运行 GUI 和冻结终端检查；用于验证 ConPTY DLL、三种 OpenConsole 宿主及其他资源全部安装，无需手动补文件。

覆盖升级使用隔离配置与合成网关登录，不替换日常正式版、账号或手机绑定。手机覆盖测试验证登录和保存状态，不运行真实模型聊天。iPhone Test 实机验收与正式标识的模拟器覆盖升级分别记录；发布 IPA 仍需自行签名，并以相同 Bundle ID 和签名身份覆盖安装。候选后的纯文档修改不改变构建输入；正式标签重新运行完整测试与全平台构建，发布前核验完整资产集、更新清单签名、包大小/哈希及上传后下载结果。

**English:** v2.1.2/build34 retains desktop/mobile application identities, data locations, Android signing identity and trusted-device storage. Acceptance separates real-device terminal testing, native release-package checks, and isolated overwrite upgrades. Windows installer validation compares every installed file with the built payload, including bundled ConPTY, then runs GUI and terminal checks from the installed directory. Android and official-ID iOS simulator upgrades retain saved computers and the same trusted sessions. iOS distribution remains unsigned and requires the user's signing identity; Linux remains experimental with manual package upgrades.

---

<a id="v211-platform-status"></a>

# v2.1.1 正式发布验收（2026-10-18）

桌面与手机版本统一为 `2.1.1`，Android/iOS 构建号为 `33`。保留桌面 appId、数据目录、更新公钥、手机包名和绑定存储格式；Android 沿用原发布签名。下述记录区分本轮产品实测、发行构建与覆盖升级，旧节按原版本保留。

| 范围 | 当前证据 |
| --- | --- |
| 界面与业务 | 用户已实测账号/模型界面、草稿恢复及文件定位相关功能；源码规范与功能合同分别复核。完整前端 745 通过、1 条件跳过；更新器 32 通过、1 条件跳过；移动共享资源 29 通过，iOS 资源/源码包边界 6 通过 |
| macOS 本机 | arm64 Test 实际安装并提供 8788 页面；账号/模型、草稿、文件定位及标题返回通过定向检查。正式 8787 网关、原配置及绑定保持不变 |
| Windows 本机 | `4f3793d` Test 安装与启动、账户/模型界面及冻结网关验证通过；模型目录隔离回环验收确认首次 1 次上游读取、缓存 0 次、手动刷新及失败保留目录。17 个保护文件、3 个绑定会话与原 DSH 进程保持不变；未调用付费模型 |
| SSH CLI | 本轮在实际 Linux SSH 执行端及 Mac/Windows 原生 CLI 上，以隔离配置和回环上游验证模型查询、原执行环境、缓存及身份隔离。服务器自身网络仍决定真实上游可达性；未为 example-ssh 添加代理 |
| v2.1.0 旧数据 | 使用标签 v2.1.0 的认证和配对实现生成隔离数据；新实现读取后，配置与桌面偏好字节、Cookie 命名空间、可信手机会话、中继身份及绑定证明均保留 |
| 真实旧版桌面覆盖升级 | 使用官方 v2.1.0 macOS arm64 App 与原生 CI 生成的 2.1.1 ZIP，在隔离目录完成实际替换；注入替换失败后恢复旧 App。两轮均逐字节保留网关、桌面、通知和订阅配置，原扫码可信手机 Cookie 仍通过认证。未替换日常 App 或数据 |
| 跨平台完整 CI | [候选精确提交测试](https://github.com/try2love/codex-mobile-bridge/actions/runs/39105761941)全部通过：Windows / Ubuntu Python 3.9、3.13，macOS Python 3.13，以及前端、更新器与移动端检查 |
| macOS arm64 / Intel x64 | [原生打包工作流](https://github.com/try2love/codex-mobile-bridge/actions/runs/39105759061)通过 DMG/ZIP、签名完整性、App 启动、鉴权、通知、配对及真实更新控制器检查；更新成功与失败回滚均保留配置和原可信手机会话 |
| Windows x64 | 同一原生工作流通过 NSIS/ZIP、安装后 GUI、二维码、连续终端、网关鉴权、HTTPS、配对、通知和更新控制器检查；更新与失败恢复保留配置和原可信手机会话 |
| Linux x64 / ARM64 | 同一原生工作流完成 deb/AppImage；两种架构的 deb 安装及 AppImage 解包启动检查通过。Linux 仍为实验性支持，使用安装包手动升级 |
| Android 覆盖安装 | 官方 v2.1.0/build32 APK 在隔离 Android 35 模拟器登录后，直接覆盖为 2.1.1/build33；签名证书、首次安装时间、保存的电脑及同一可信持久会话均保留，重开无需重新登录 |
| iOS 构建与覆盖安装 | [原生 iOS 构建](https://github.com/try2love/codex-mobile-bridge/actions/runs/39104303887)通过未签名 IPA 与 Xcode 源码包检查。在 iOS 18.2 模拟器中，从 v2.1.0 标签编译 build32 并登录隔离网关，直接覆盖 build33 后，电脑列表、当前电脑、Cookie 命名空间和同一持久登录会话保留；首次启动无需重新登录 |

原生构建候选为 `7155ff1`；其后桌面产品补入下述 Windows 账号文件替换重试，并修正验收夹具和文档。iOS/Android 构建输入仍与 `792b048` 一致。正式标签工作流重新构建桌面与 iOS 资产，发布以最终完整 CI、完整资产集、更新清单签名、大小/哈希及上传后下载复核为门槛。

本轮修复了验收夹具中的 Windows 默认编码、命令行长度、PID/路径假设，以及全局时钟模拟对后台线程的干扰；保留原行为断言，没有通过关闭产品检查获得通过。 正式标签初次构建进一步捕获 Windows 恢复配置时的 `os.replace` / WinError 5；隔离实机以不允许删除的打开句柄复现后，补充仅针对 Windows 5/32/33 错误的最长 2 秒重试。临时占用解除后恢复成功；持续占用仍抛错，原文件完整且临时文件清理。原恢复断言和异常诊断均保留，修订标签重新执行完整 CI。覆盖升级使用隔离目录、测试账号和绑定，未替换日常 App 或配置。以上证据不等于所有操作系统版本、真实付费接入或任意 iPhone 签名方式的验证。iOS IPA 仍需自行签名，并使用相同签名身份和 Bundle ID 覆盖安装。

---

<a id="v210-platform-status"></a>

# v2.1.0 正式发布验收（2026-10-16）

发行标签固定在 `582beb52b46c0c584da468197083dd2cafa30361`，版本统一为 `2.1.0`，Android/iOS 构建号为 32。桌面 appId、安装名称、数据目录定位、手机包名、绑定存储键及更新公钥保持原样；Android 沿用原发布签名。下表为本次正式发行检查，后续旧节按历史提交保留。

| 范围 | 本次发布证据 |
| --- | --- |
| 源码与移动端检查 | [精确标签测试](https://github.com/try2love/codex-mobile-bridge/actions/runs/38888357130)：Windows / Ubuntu 的 Python 3.9、3.13，macOS Python 3.13，以及前端、更新器和移动端资源/更新检查通过。此前本地后端 1760 项中 1715 通过、45 条件跳过；前端 664 项中 663 通过、1 平台跳过，分组不重复累计 |
| macOS arm64 / Intel x64 | [正式发布构建](https://github.com/try2love/codex-mobile-bridge/actions/runs/38888357147)在对应原生运行器完成 DMG/ZIP、签名完整性、已打包 App 启动、网关鉴权、通知、HTTPS、配对及界面控制检查；更新成功与失败回滚后，配置字节和原可信手机会话认证均保持 |
| Windows x64 | 同一发布工作流完成 NSIS/ZIP、安装后 GUI、二维码、原生/HTTP 终端、网关鉴权、通知、HTTPS 和配对检查；更新成功、失败回滚及旧工作目录恢复检查均保持配置与原可信手机会话 |
| Linux x64 / ARM64 | 同一发布工作流完成各架构 deb/AppImage；原生运行器上的 deb 安装、AppImage 解包启动及打包网关检查通过。Linux 仍为实验性支持，使用安装包手动升级 |
| 真实旧版桌面覆盖升级 | 在隔离 macOS arm64 环境中，使用从官方 v2.0.3 Release 下载并核验的旧 App，完成 2.0.3 → 2.1.0 实际替换；另一次注入替换失败后回滚到 2.0.3。两次均逐字节保留网关、桌面、通知及通知订阅配置，原扫码生成的可信手机 Cookie 仍通过认证。未替换日常 App 或数据 |
| 旧数据兼容 | v2.0.3 和 v2.1.0-preview.1 的旧认证/配对实现分别生成隔离配置和可信手机会话；当前实现读取后，配置、Cookie 命名空间、可信会话、中继设备身份及绑定证明核验通过 |
| Android | 正式 APK 为 2.1.0/build32，v2/v3 签名和资源校验通过，签名证书与 v2.0.3 相同；在隔离 Android 35 模拟器内从已发布 preview.1/build31 覆盖安装，已保存电脑、首次安装时间和同一可信网关会话保留，无需重新扫码登录 |
| iOS | 同一正式发布工作流完成 2.1.0/build32 的未签名 IPA 与 Xcode 源码包构建、资源及版本检查；在 iOS 18.2 模拟器中，以官方 preview.1 源码编译 build31 并登录隔离网关，直接覆盖为 build32 后，电脑列表、当前电脑和原可信持久会话保留，首次打开无需重新登录。IPA 仍需用户自行签名 |
| 发布资产 | 15 个附件均从 GitHub Release 读取并校验：13 个平台安装/源码包、签名更新清单及 SHA256SUMS；14 项载荷校验和匹配，桌面更新清单 Ed25519 签名、包大小和哈希核验通过 |

本轮修正了 Windows 测试夹具读写中文源文件及桥接响应时依赖默认编码的问题，显式使用 UTF-8，没有因此改动产品行为。最终提交的独立 macOS 测试首轮在旧 DSH 夹具的全局 `time.monotonic` 模拟值用尽处失败；保留首次记录，同一提交、相同断言在新的运行器复验通过，对应 macOS 打包完整检查及本地定向检查也通过。不将复验结果描述为已修复该夹具的所有时序干扰。

CI 与覆盖升级检查使用隔离配置、合成会话和测试绑定；前序 Windows/Linux 原生 CLI 以及用户手机实测证据按当时版本记录在下方。模拟器安装不代表任意 iPhone 签名工具或全部上游 CLI 版本。Android 应覆盖安装而非先卸载；iOS 需要使用相同签名身份及 Bundle ID 覆盖安装，才能保留应用数据。

---

## v2.1.0-preview.1 发布验收（2026-10-15）

预览标签固定在 `195d0a3949068009300e7cf8dce13a52568750b7`，版本为 `2.1.0-preview.1`，Android/iOS 构建号为 31。发布使用独立预览分支；GitHub `main` 与 v2.0.3 稳定版保持原状。

| 范围 | 本次发布证据 |
| --- | --- |
| 源码与移动端检查 | [精确标签测试](https://github.com/try2love/codex-mobile-bridge/actions/runs/38602320392)：Windows / Ubuntu 的 Python 3.9、3.13，macOS Python 3.13，以及桌面前端、更新器和移动端资源/更新检查通过 |
| 桌面安装包 | [发布构建](https://github.com/try2love/codex-mobile-bridge/actions/runs/38602320477)：macOS arm64/x64、Windows x64、Linux x64/ARM64 的构建与各自工作流中的打包运行检查通过；Linux 检查包含 deb 安装和 AppImage 解包启动 |
| iOS | 同一发布工作流完成 iPhone 未签名 IPA 与 Xcode 源码包构建、资源及版本检查；IPA 需用户自行签名 |
| Android | APK 的版本、构建号、v2/v3 签名及 SHA-256 核验通过；证书与 v2.0.3 相同，保留覆盖安装身份。后续提交只改文档和验收脚本，Android 构建输入未变 |
| 发布资产 | 完整下载并复核 15 个资产：13 个平台安装/源码包、签名更新清单和 SHA256SUMS；14 项载荷校验和匹配，桌面更新清单 Ed25519 签名及包大小/哈希匹配 |
| 发布通道 | GitHub 标记为 prerelease，未设为 Latest；v2.0.3 的元数据、资产和 Latest 状态保持不变，远端 main 仍为 `25867f7` |

CI 使用隔离数据及合成网关内容；Windows/Linux 原生 CLI 完整回复、权限、Goal、审批与冷恢复的实机证据见下方前序安装包验收。两类证据分别记录，不将 CI 夹具扩大为所有真实账号、上游版本或用户网络的兼容承诺。

本次发布检查还修正了跨平台测试夹具中的路径、UTF-8 和错误信息契约，并替换 Windows GUI 验收脚本的回环 HTTP 读取方式，以避开 Node 24.21 内置 Undici 的连接结束断言。大响应完整读取与截断拒绝通过定向复现检查，最终 Windows 打包流程保留原有 GUI、鉴权、通知、HTTPS、配对和更新回滚检查。

Windows Python 3.13 首轮在非法 Origin 上传拒绝检查中遇到一次 WinError 10053；仅在新的运行器复验同一提交与原断言后通过。保留首次失败记录，不将复验通过描述为已定位或修复该瞬时连接中断的根因。

以下为按当时提交记录的历史准备与实机验收，不覆盖本节的最终发布结果。

---

## v2.1.0 集成基线与前序实机验收（2026-10-14，历史记录）

本节记录产品代码合并至 `b5d1e57` 时的实机验收，以及此前 Windows/Linux Test 安装包与 CLI 矩阵。v2.0.4 阶段的文件阅读与 CLI 工作一并纳入 v2.1.0；下表和后续旧节保留当时的提交、结果与边界，最终发布状态以上方 `v2.1.0 正式发布验收` 为准。原 v2.0.3 发布 CI 不作为本轮通过证据。

| 平台 / 通路 | 当时已实测范围 | 当时的边界记录 |
| --- | --- | --- |
| macOS Apple Silicon | 前序 arm64 Test 包构建、签名完整性、原生启动及 CLI/Web 联调；Codex 0.162.1、Claude Code 2.1.287 | 最终 `b5d1e57` 尚未重编 Mac 包；本地签名、未公证；不把原生 CLI 夹具当作全部日常账号/配置兼容证据 |
| Intel Mac | 保留已有 x64 构建目标与共享实现 | 本轮未新增 Intel 原生运行或最终候选构建验收 |
| Windows 10 x64 | `b895720` NSIS Test 安装/更新；已验收 GUI 的 APP/asar 字节保持一致；已安装 worker 的 16 项 CLI HTTP 检查全通过，包含恢复、模型/权限、Goal、审批及重启历史 | Windows 11 未实测；无 Windows ARM 包；ZIP 未独立启动；Test 未签名；未验收正式版升级/卸载 |
| Ubuntu 22.04.5 x64（实验性） | `9f34ee0` deb Test 安装、GNOME GUI 和 16 项 CLI HTTP 检查全通过；保留正式版 | AppImage 只构建/静态校验；其他发行版与 Linux ARM64 未实测；Claude Desktop 自动连接不支持 |
| 真实 Linux SSH | Codex 接入、冷恢复、新建、发送、权限与 Goal；Claude Code 恢复、新建、模型/权限、Skill、上传、审批拒绝、中断及写入者保护 | 仅列明的原生版本、服务器和隔离配置；不代表所有 SSH 环境；App 接管的 SSH 聊天仍不支持 Goal；另一用户不可达的 A/B/C 原故障未复现 |
| Android | 前序测试 APK 构建/签名与模拟器文件阅读、诊断下载等指定流程通过；新 CLI 使用共享 Web | 最终合并后未重新构建/安装手机包；本轮安装包验收不含物理手机；原生双指手势未完成可靠注入验证 |
| iOS | 前序 iOS 18.2 Simulator 完整构建/安装/启动及文件阅读检查；未签名 IPA 构建记录 | 最终合并后未重编；不等于物理 iPhone 或最终 WebView 诊断导出通过；原生快速滑动/双指手势需实机复验，IPA 需自行签名 |
| Web 与已有 HTTPS 入口 | 前序中英文窄宽屏与隔离 HTTP/TLS、绑定恢复、安全拒绝检查；macOS 实际固定入口检测通过，检测成功会覆盖旧错误 | 不等于 Windows/Linux 真实公网代理或手机蜂窝聊天/文件全链路；任意代理的限流、缓冲和超时需实际确认 |

macOS 前序 Claude 原生进程曾对已选认证和项目 `CLAUDE.md` 继承做隔离验证；合成请求与回环模型证据不等于真实付费上游或 OAuth 登录验收。

Windows/Linux 原生 CLI 和 API 配置切换、失败回滚使用本机模拟服务，验证端点、模型、权限、历史和工具效果；未使用真实付费模型，也未完成桌面账号退出/重启与“同时应用到本机 CLI”的整条跨平台实测。SSH 始终保留服务器自身配置。测试版本为 Windows Codex `0.162.0-alpha.17.2` / Claude Code `2.1.168`，Linux Codex `0.160.0` / Claude Code `2.1.287`；不能推广到所有上游版本。

Windows 最终包包含 `9f34ee0` 的状态读取修复及两项 Windows 专属修复；Ubuntu 已验证包为 `9f34ee0`，没有因仅作用于 Windows 的后续修复重复构建。合并后的产品源码与 Windows 候选源码一致，验收夹具与 `4c4b7cc` 一致；合并后定向检查 24 项通过、1 项 Windows 专属检查在 Mac 跳过，该路径检查已在真实 Windows 通过。分组测试存在重叠，不累加成独立总数。

**预览版准备：**发行版本已统一为 `2.1.0-preview.1`，Android/iOS 构建号为 31；Android 沿用原签名。各平台发布构建、签名清单与完整资产检查由预览标签工作流完成。上表的 `2.0.3` Test 元数据属于前序实机验收产物，稳定版下载仍保留 v2.0.3。

---

## v2.1.0 Windows/Linux Test 安装包验收（2026-10-14，本地候选）

先以本地源码 `104d11c` 构建 Windows x64 NSIS/ZIP 和 Linux x64 deb/AppImage，再以 `9f34ee0` 修订客户端状态读取；Windows 最终候选为包含后续原生记录与历史路径修复的 `b895720`，Ubuntu 已验收候选为 `9f34ee0`。构建元数据仍为 `2.0.3`。Test 使用独立包名、安装路径和应用标识；仅在构建副本中调整 Windows AUMID/登录启动项名称、Linux 自启动文件名，避免与正式版冲突。不是正式 v2.1.0 发布，未推送 GitHub。

| 范围 | 已验证 | 尚未验证或限制 |
| --- | --- | --- |
| Windows 10 x64 安装与 GUI | 普通桌面用户完成首次 NSIS 安装及 `9f34ee0` Test 包 GUI 验收；原生启停、鉴权、静态资源、中文数据路径、语言记忆及关窗重开通过，英文 1100px/820px 无横向溢出。最终 `b895720` NSIS 更新通过，已安装 APP、asar、worker 哈希匹配候选；APP 与 asar 沿用已验收的相同字节，仅 worker 更新；正式版 2.0.2 的文件、注册信息及当时的七个进程保持不变 | 最终更新只复验历史与 CLI HTTP，不重复 GUI 操作。Test 包未签名；ZIP 已构建并校验，未独立启动；不代替 Windows 11、ARM64、正式版升级/卸载或物理手机验收 |
| Ubuntu 22.04.5 x64 安装与 GUI | `9f34ee0` 独立 deb 重装成功，已安装 worker/asar 与候选包一致；正式版与 Test 文件路径无交集；真实 GNOME 桌面完成内置 worker 启停、鉴权、静态资源、语言记忆与关窗重开，客户端页正常加载；英文 1100px/820px 无横向溢出 | AppImage 完成构建与静态校验，未独立启动；未验证其他发行版或 ARM64 |
| Ubuntu 已安装网关的 CLI HTTP 链路 | 原生 Codex 0.160.0、Claude Code 2.1.287：关闭后的会话列表/历史、显式恢复、模型与权限切换、下一回合实际模型、完整回复、Codex Goal 设置/清除、Claude 工具拒绝/允许及其文件效果、网关重启后的历史均通过；鉴权与 CSRF 拒绝、测试运行时退出通过 | `9f34ee0` 的 `d3104d` 运行：回环模拟 API；3 次 Codex、6 次 Claude 模型请求，13 次无关外部 CONNECT 被拦截；59 次 HTTP 请求，三次客户端状态 GET 为 7/2/2 ms。不代表真实付费接入、物理手机或任意上游版本 |
| Windows 已安装网关的 CLI HTTP 链路 | `b895720` 的 `3bd284` 运行通过全部 16 项检查：鉴权/CSRF、两种 CLI 的关闭历史、显式恢复、模型与权限、完整回复、Codex Goal 设置/清除、Claude 工具拒绝/允许、重启后历史及自有运行时退出。原生 Codex 0.162.0-alpha.17.2、Claude Code 2.1.168；93 次 HTTP 请求，客户端状态 GET 最大 16 ms；正式版七个进程、文件和注册信息保持不变，Test 进程退出 | 普通桌面用户环境、回环模拟 API；3 次 Codex、6 次 Claude 模型请求，12 次无关外部 CONNECT 被拦截，无夹具拒绝。不代表真实付费接入、物理手机或任意上游版本 |

后续源码候选 `9f34ee0` 将客户端状态 GET 改为展示快照加后台刷新，Web 在 `pending` 期间保留已有列表和操作结果未知标记；写操作继续实时核验。根复核通过 119 项 Python、35 项 Web 定向测试；修订 Ubuntu 安装包已完成上述验收，Windows 原有状态读取超时已在安装包中消除。Windows 后续候选 `2c15108` 仅在已确认 PID 不存在时允许缺少启动标识的已知 Claude 记录；活跃进程、查询不确定和非法记录仍阻断，记录不删除。该修复的 57 项 Claude 定向回归通过，随后安装包原问题回归及运行时退出均通过。候选 `b895720` 再修正 Windows 普通路径与扩展路径的等价目录核验；实际 Windows 四项回归通过，原失败会话已只读恢复且 SQLite、WAL、JSONL 哈希不变。最终安装包也通过原记录回归与完整重启历史复验。验收脚本按 Web 的 10 秒单次读取期限记录请求耗时，历史后台加载使用有界只读等待，HTTP 错误立即失败，不重发写操作。

本轮 CLI 测试使用原生程序、隔离配置和回环模拟 API，不调用付费模型或修改日常账号。Linux 复验修正了测试脚本对最新用户消息、原生 CLI 来源标识及模型别名展开的处理，未因此改动已安装产品代码。安装包、截图和日志仅保存在本地及获准的设备测试目录，不提交仓库。下一节记录中的“未验证 GUI 安装包”是该阶段的历史边界；本节仅补充以上已完成项目。

## v2.1.0 Windows/Linux CLI 适配（2026-10-14，本地候选）

本轮从本地 main `33d1bbc` 建立独立分支，使用真实 Windows 10 x64、Linux x64 服务器和 Ubuntu 22.04.5 VMware 来宾机验收。以下结果只覆盖列明的原生版本与路径，不等同于所有平台正式发布通过；未推送 GitHub。

| 范围 | 已验证 | 尚未验证或限制 |
| --- | --- | --- |
| Linux Codex CLI | 原生 0.160.0 经真实 SSH 完成被动历史、显式接入、新建、发送、权限确认、Goal 设置/清除与停止 daemon 后冷恢复；保留原 ID/provider/cwd | 使用隔离 CODEX_HOME 和回环假模型，不是所有版本、ARM64 或真实付费认证 |
| Linux Claude Code | Ubuntu x64 原生 2.1.287 经真实 SSH 完成冷恢复、新建、发送、模型/权限、Skill、文件上传、审批拒绝、中断和再次恢复；本机/SSH 进程核验拒绝活跃写入者，退出与 PID 复用可区分 | 原生 CLI 配置与假 Key，未验证真实付费账号、完整 Linux 桌面安装包；Claude Desktop Linux 自动连接仍不支持 |
| Windows Claude Code | 原生 2.1.168 经已安装的 npm `.cmd` 入口完成创建、两轮完整回复、关闭后恢复并回复、权限/模型/中断控制；工具拒绝无写入、允许仅写指定文件，精确匹配本次 tool_result 与最终回复；重复审批被拒，原生历史、配置、cwd、模型及进程退出通过；CP936 下中文历史正常 | 使用回环模拟 API；未验证真实付费账号、物理手机、完整 Windows GUI 安装包或其他版本登记格式；未知格式继续拒绝恢复 |
| 两平台 API 账号切换 | Codex 与 Claude 分别验证 A/B 端点、假凭据和模型；注入 B 核验失败后恢复 A 文件，并通过后续原生请求确认 A 生效；成功切换 B 和任务/未知状态阻止切换通过 | 不改变日常账号；未测真实 OAuth 登录、付费模型或桌面 App 退出/重启整条同步链路。Windows Codex 使用已安装 MSIX 内同字节原生程序的隔离副本 |
| Windows Codex daemon | 原生 0.162.0-alpha.17.2 在普通用户终端完成原会话接续、发送回合、权限生效、新建 CLI 聊天、Goal 设置/清除与停止 daemon 后冷恢复；原 ID/provider/cwd 保持一致；3 次模型请求均到回环接口，测试 daemon 已停止 | 使用已安装 MSIX 程序同字节副本和隔离托管目录，不证明仅安装 MSIX 就具备日常 CLI 托管目录；10 次无关外部连接被拦截。未验证真实付费账号、Windows GUI 安装包或全部上游版本 |
| 固定入口反馈 | 先失败后成功、再次失败、轮询/语言切换、编辑地址、实例变化、并发结果丢弃的 65 项桌面定向测试通过；成功结果保留在入口卡片 | 不代替用户穿透节点和蜂窝网络的端到端测试 |
| macOS Test 包交付 | 源码 `0f3af7f` 构建 arm64 Test App；深层严格签名、真实隔离界面与内置 worker 通过；替换 8788 后局域网登录、会话列表、CLI 配置和 5 项共享资源摘要一致；实际固定 HTTPS 入口检测通过 | 保留原配置、密码和绑定数据目录；正式 8787 的进程及实例不变；旧测试包已关闭清理。本地签名、未公证，仍沿用 2.0.3 构建元数据；手机蜂窝网络整条聊天链路待用户实测 |

源码定向回归中，账号/Codex/资源检查 128 项通过；最终 Claude/资源/账号检查 83 项、Codex app-server 检查 5 项通过。桌面入口 65 项通过。分组有交叉，不合计为独立测试总数。补充 Windows 冷恢复修复后，CLI/app-server 定向 55 项通过。原生 Windows Claude 的 21 项结果检查通过，包括精确审批请求、原生历史、配置与目录，以及测试进程和监听端口关闭。

原生测试均使用专用临时目录、合成会话和本机模拟 API。Ubuntu Claude 二进制来自官方 2.1.287 Linux x64 下载，按官方清单核验 SHA-256 后仅在获准目录执行。测试没有安装到系统 PATH、调用付费模型或修改日常认证。测试日志与运行环境信息保存在本地 `.tmp/cross-platform-cli-20261014/`，不提交；源码夹具位于 `tests/acceptance/`。正式 Windows/Linux 安装包、原生 GUI、ARM64 和手机设备仍需对应验收。

## v2.1.0 网络入口与绑定安全（2026-10-14，本地候选）

本轮从本地 main `bbfe6d4` 分支实现并集成。原 v2.0.4 候选内容并入 v2.1.0 待发布范围；下方历史记录保留当时版本名称与验证条件。公开版本仍是 v2.0.3，本轮未推送、打标签或发布；正式多平台构建未执行。

| 范围 | 已验证 | 边界 |
| --- | --- | --- |
| 连接界面 | 真实 Electron 渲染器默认展开连接方式；已有穿透主表单只要求 HTTPS 地址，裸域名直接回车保存也补全协议；实际端口目标可复制，刷新和切换语言保留折叠状态；旧 NAS 的高级位置和上游保留 | 独立数据目录，无真实隧道启动；中英文 820/1100 像素均无横向溢出 |
| 外部 HTTPS | external 只登记 publicUrl，允许关闭 LAN 与本机网页访问；固定地址、配对、通知、入口检测共用现有路径 | 用户管理穿透、DNS、证书，不安装或代管 frpc；不支持任意子路径 |
| 访问安全 | 可信证书、错误上游、证书拒绝、重定向拒绝、精确 Host/Origin、CSRF、Secure/HttpOnly/SameSite Cookie 均验证；两条配置入口不能交叉 Origin | 公开 instanceId 仅核对路由，不授权凭据迁移；没有修改系统信任存储 |
| HTTP 连接复用 | 打包验收发现拒绝响应关闭套接字但未发送关闭头；现已在关闭时发送 Connection: close，保留原错误状态；同一 HTTP 客户端在 403 后可正常请求公开入口，认证相关 41 项回归通过 | 不重试未知写入、不放宽入口限制 |
| 绑定恢复 | 隔离 TLS 代理上的扫码可信绑定在真实网关服务重启后恢复，Cookie 名称稳定；退出和撤销后失效；原生源码检查保留按地址恢复和 HMAC 跨地址证明 | 未操作实体 Android/iPhone 的系统存储；并未新增跨入口恢复协议 |
| 代理数据流 | 19 项本机 TLS 代理检查通过；已登录 SSE 状态事件通过；358400 字节合成文件长度和 SHA-256 一致 | 代理夹具只读取一个 SSE 事件；未验证长时间流、重连、真实终端或公网节点 |
| 源码回归 | 后端 source-only 共 1674 项：1645 通过、29 条件跳过；首轮全量前端 633 项中 632 通过、1 跳过，套接字受限的 2 套夹具获准重跑通过；后续受影响前端 75 项通过 | 不能替代 Windows、Linux 或其他架构原生验收 |
| 说明页 | 新增中英双语 external 指南，7 个连接选择项与面板匹配；中文 1100px、英文 390px 浏览器无横向溢出 | 在线网站尚未更新；本地指南与代码同批整理 |
| macOS 测试包 | main `4cc839b` 编译 arm64 Test App，深层严格签名、隔离真实 UI 与内置 worker 通过；打包运行时关闭 LAN 和本机网页后，已登记公开 Host 的登录、Secure Cookie、Origin/CSRF 与拒绝后的连接复用均通过 | 本地签名、未公证；沿用 2.0.3 构建元数据，正式 v2.1.0 版本切换和多平台构建尚未执行 |
| 8788 交付 | 新 Test App 使用保留的测试数据开启 LAN；局域网登录、CLI 被动历史、来源筛选、CLI 配置读取与 11 项共享资源摘要通过；正式 8787 的 PID 与实例保持不变 | 没有给用户原会话发送消息；公开穿透地址与手机蜂窝网络仍需用户实测 |

本轮日志、TLS 夹具和截图保存于本地 `.tmp/network-entry-20261014/`，不提交 Git。手机蜂窝网络与具体穿透服务仍由后续实际测试确认，入口检测成功不等于聊天、终端和大文件的整条公网链路已验收。

已只读核对 [issue #35](https://github.com/try2love/codex-mobile-bridge/issues/35)：所述提示由 Host 允许列表检查产生，与仅做端口映射而未登记公开入口的场景一致。该用户的实际请求头不可见，因此不能排除代理改写 Host 或丢失端口；配置指南同时覆盖这两种原因，未关闭安全校验，也未在 GitHub 评论或关闭 issue。

## v2.1.0 前序 CLI 与界面反馈补录（2026-10-14）

`bbfe6d4` 已整合按提供商归属的 CLI 账号面板、模型列表端点探测、Claude 本机/SSH 新建 CLI 会话、按实际库存出现的类型筛选和日期上方类型标签、Codex/Claude 列表对齐、Claude 上下文圆环，以及重置卡入口与下载阈值位置调整。记录补齐本轮网络改动之前的事实，不将旧测试计作本轮新证据。

前序验证覆盖 320px 中英文、390px 手机壳布局与 1440px Web；已知和未知容量的上下文圆环、32px 操作栏对齐及详情通过。隔离原生 Claude Code 本机与回环 SSH 验证配置/目录/合成认证继承、新原生 session id、首次消息一次发送、JSONL 历史和上下文用量；使用本机假模型接口，不是远端 Linux 或付费调用验收。原生 SSH 操作、Skill、权限、上传、审批与中断的验证边界详见相应实现笔记。

---

## SSH CLI Goal、权限与 Claude Code 可行性（2026-10-14，v2.0.4 待发布）

本节更新下节关于 CLI 权限与 SSH Goal 的限制。Goal 开放给已显式连接且原生协议支持的 SSH CLI；由远端 Codex App 持有的会话仍保持原 owner，不另开运行时。CLI 权限按当前执行连接处理，聊天按钮简写为“完全访问”，确认提示保留完整含义。

| 范围 | 已验证 | 边界 |
| --- | --- | --- |
| 源码回归 | 后端 1574 项：1545 通过、29 跳过；前端 615 项：614 通过、1 跳过。最后权限窗口防串接修正后，后端定向 90 项、前端定向 32 项通过 | 首次受限运行无法绑定隔离 socket，随后在允许本地通信的环境重跑通过；跳过项不计通过 |
| 原生 CLI 与 SSH | Codex CLI 0.162.1 经临时 OpenSSH 通道完成原生 Goal 创建、暂停、修改、恢复、清除与断线恢复；权限状态和后续模型请求均反映所选权限，Goal 创建及重连后恢复也遵循新权限 | SSH 目标为本机隔离环境，未代替 Linux 远程实机；模型服务仅返回本地预设响应，无外部推理费用 |
| 权限边界 | 本机及 SSH CLI 读取同一 daemon 的策略；不以乐观 UI 冒充保存成功；旧权限窗口在会话、连接方式或连接状态变化后关闭，服务端拒绝不匹配的运行时 | 保留原 provider、认证、cwd 和 owner；未知写入结果不重发；不修改用户原聊天 |
| 网页 | 真实页面完成请求批准与完全访问切换和确认；中文、英文 390 px 无横向溢出，Goal 入口可用，中文按钮显示“完全访问” | 本轮共享 Web 与后端更新，未重编手机原生壳；手机设备手测留给用户 |
| Claude Code 研究 | 2.1.287 在独立 HOME、假 Key 与回环假服务下完成冷恢复、流式多轮、模型切换、权限切换、中断和工具审批拒绝；被拒绝命令未执行 | 未接入生产界面；真实认证、正常项目配置继承及任意活跃终端接管未验证。详见 [可行性核查](docs/claude-code-feasibility.md) |
| macOS 测试包与交付 | 本地 main `5c15d2b` 编译 arm64 Test App，嵌套签名、隔离真实启动和内置 worker 验收通过；8788 LAN 登录、原 CLI 保存历史与现有 Desktop owner、权限等能力及 6 项资源摘要通过 | 本地签名、未公证，构建版本仍为 2.0.3；保留测试绑定数据，正式 8787 的 PID 与实例均未改变 |

本轮各项独立分支已合并到本地 main，没有推送 GitHub。浏览器验收空间、合成会话进程及临时 SSH 服务/密钥已关闭或清理。Windows/Linux 原生实机和外部 SSH 服务器尚未新增实测。

## CLI 模型、Skill、计划与 Goal（2026-10-14，v2.0.4 待发布）

上一轮仅开放 CLI 的基础聊天操作，模型、Skill 和模式仍被来源限制拦住。本轮按实际执行进程开放所需能力，保留原 owner、提供商、认证与工作目录。

| 范围 | 已验证 | 边界 |
| --- | --- | --- |
| 路由与能力 | App 接续的 CLI 使用已有 owner；原生 CLI 的目录、设置、Skill、计划及本机 Goal 使用同一 daemon；未接入时不激活目录读取，断线保留 Skill 草稿 | 不开放 CLI 权限设置、编辑/分支、重命名和侧边聊天；SSH Goal 仍禁用 |
| 原生协议 | 隔离 macOS CLI 0.162.1 真实验证模型/effort 设置、Skill 输入、plan/default 回合，以及 Goal 创建、暂停、修改、恢复、清除；计划转 Goal 使用 default，修改后的目标到达原生执行请求 | 模型 Responses 服务仅在本机模拟，无外部推理费用；不据此宣称外部模型输出质量或其他平台已验证 |
| 实际网页 | 浏览器点击修改模型、选择 Skill、计划发送及完整 Goal 操作通过；模型/effort/Skill 参数到达模拟服务；390 px 英文页面无横向溢出，权限仍禁用 | 手机原生壳未因本轮共享界面与后端修改重编，设备手测留给用户 |
| 回归 | 后端 source-only 1565 项：1503 通过、62 跳过；前端 613 项：612 通过、1 跳过；最后 Goal 激活修复后，相关后端 116 项与前端 24 项通过 | 首次后端运行复现两项 Desktop catalog 回归并修复；系统 Python 缺少 Paramiko，最终使用既有完整依赖环境，未新增安装 |
| 本地测试包 | macOS arm64 冻结构建、独立 Test App 打包、深层严格签名校验和隔离真实启动通过 | 未进行 Windows/Linux/SSH 原生平台验收；无 GitHub 上传 |
| 8788 交付 | LAN 登录、原 CLI 来源会话的保存历史与现有 Desktop owner、四项控制能力、诊断及 6 项共享资源摘要通过；正式 8787 的进程和实例保持不变 | 仅只读检查用户原会话；沿用测试绑定数据，旧测试 App 退出并清理 |

Goal 暂停不会中断当前回复；原生恢复可能立即继续执行，验收不把“回到空闲”误作 Goal 成功条件。发现并修复了模型设置空成功响应误报、重连状态丢失、断线 Goal 按钮重新启用及计划模式被 Goal 继承的问题。用户原会话未发送测试消息或修改设置。Windows、Linux 与不同 SSH 环境的原生交互尚未新增实测。仅本地修改，不推送 GitHub。

## CLI 已有执行连接修复（2026-10-14，v2.0.4 待发布）

上一轮原生 warm/cold 测试未覆盖“CLI 创建后由 Codex App 接续”的会话，不足以证明这类会话可操作。本轮修正来源与执行归属混淆：优先跟随经核验的现有 App owner，无 owner 时保留显式 CLI 恢复。

| 范围 | 已验证 | 边界 |
| --- | --- | --- |
| 报错会话 | 真实本机只读 owner 查询成功；原生 daemon 对同一 ID 返回 notLoaded。修复后约 0.11 秒连接原 App owner，CLI 来源标记、可发送状态及保存历史保留，native attach 为零 | 没有向用户原会话发送测试消息或修改原数据库 |
| 原生 writer | 隔离 CLI 0.162.1 的第二运行时恢复复现 active-writer 拒绝；原持有者可正常重新接入 | 没有模型调用，没有复制 auth/config；测试进程均已清理 |
| CLI-only | 在真实 Desktop IPC 可用但无该测试会话 owner 的情况下，查询超时后显式原生冷恢复通过 | 使用项目 .tmp 测试历史；没有模型调用；测试 daemon 已关闭 |
| 路由与回归 | 既有 App owner 发送目标、cwd/provider/host 核验、双向迟到事件、并发连接、断线及分页历史回归通过；后端 source-only 1549 项：1487 通过、62 跳过；前端 611 项最终 610 通过、1 跳过 | 前端首次有两项受 loopback 沙箱限制，单独放行重跑通过；不把跳过计为通过 |
| 本地构建 | macOS arm64 Test App 冻结构建、打包、深层严格签名校验、隔离真实启动及内置 worker 加载通过 | 手机原生壳无需因本次后端修复重编；Windows/Linux/SSH 原生平台未新增实机验收 |
| 8788 打包验收 | 新测试包实际 LAN 登录、用户原 CLI 聊天历史与 Desktop owner 连接、连接诊断和 5 项共享资源摘要通过；8787 PID 与实例保持不变 | 保留测试绑定数据；旧测试包退出并清理，没有向用户原会话发送测试消息 |

仅本地修改与合并，不推送 GitHub。CLI 来源的模型/权限、目标与编辑等操作仍维持此前限制。协议 writer 锁由原生运行时管理；本轮不清锁、不关闭现有持有者。详见 [CLI 接入说明](docs/codex-cli.md) 和 [路由决定](.agents/notes/implemented/bug-fix/2026-10-14-cli-existing-owner.md)。

---

## CLI 关闭终端后继续（2026-10-14，v2.0.4 待发布）

本节更新下节“已有运行环境接入”的限制：显式“继续会话”现在允许恢复未加载聊天，并在需要时启动同一 CODEX_HOME 中已安装的原生托管 daemon。不会自动安装 CLI 或改动日常项目的信任设置。

| 范围 | 已验证 | 边界 |
| --- | --- | --- |
| 真实 CLI | macOS CLI 0.162.1，真实 TUI 创建隔离聊天；原终端退出且聊天卸载后恢复成功；daemon 停止后冷启动恢复成功；同一 ID 发送、流式回复、防重复提交和 provider/model/cwd 保持通过；完成事件后用户消息保留的修正也经真实 CLI 复验；重新打开 TUI 可见两次网关回复且 daemon PID 不变 | 用户原有聊天只读核验，没有发送测试消息；信任和凭据副本只用于项目 .tmp 隔离配置 |
| Web | 真实 HTTP 页面点击“继续会话”冷启动成功、发送后收到 CLI_WEB_RESUME_OK；设置中可读诊断摘要、复制和触发导出 | 一次原生请求响应较慢，随后自行完成，没有自动重发；不把验收作为延迟保证 |
| 回归 | 后端 source-only 1537 项：1475 通过、62 跳过；终审补充后 CLI/服务/SSH/协议定向 43 项通过；完整前端 611 项：610 通过、1 跳过 | 跳过不计通过；平台边界不因夹具通过而消失 |
| 原生诊断下载 | Android Java 与 iOS Swift Foundation 实际 HTTP 下载测试通过，包括精确来源/路径校验及动态部分报告禁止续传；中继双电脑隔离与鉴权通过；Android 模拟器真实 App 登录、查看诊断、点击导出并完成 346 B JSON 下载通过 | iOS 本轮只完成模拟器安装启动及 Foundation 下载联调，未复验 WebView 导出点击；未验收系统分享/保存面板 |
| 构建 | macOS arm64 Test App 编译、嵌套签名、真实启动和内置 worker 通过；Android APK 构建/签名、iOS 模拟器完整构建/安装/启动、iOS 未签名 IPA 构建通过 | Test 本地签名、未公证；IPA 需自行签名安装。仍沿用 2.0.3 构建元数据，未发布 v2.0.4 |
| 8788 实测入口 | 保留原测试绑定数据，重启后 LAN 登录、用户原 CLI 聊天被动历史、诊断目标状态和 5 个共享资源摘要核对通过 | 正式 8787 PID 与实例保持不变；Windows/Linux 及任意 SSH 主机的冷恢复尚未实机验收 |

SSH proxy 在 PATH 无 CLI 时使用已选托管程序的 shell 夹具测试通过；这不代替远端实机测试。详细行为与限制见 [CLI 接入说明](docs/codex-cli.md)。本轮仅本地合并，没有推送 GitHub。

---

## Codex CLI 接入本地验收（2026-10-14，v2.0.4 待发布）

| 范围 | 已验证 | 边界 |
| --- | --- | --- |
| 已有 CLI 历史 | 用户提供的本机会话可被 SessionStore 发现并只读读取；CLI 标记、旧 schema 与子任务排除回归通过 | 没有向该用户会话发送测试消息 |
| 原生运行环境 | macOS Codex CLI 0.162.1 的隔离 TUI 会话：被动阅读不建原生连接，显式接入、发送、流式回复、重复提交保护通过；提供商、模型、cwd 保持一致 | 测试目录信任经用户明确授权，仅保存于隔离 CODEX_HOME；未改日常信任设置 |
| 浏览器 | 真实 HTTP 网关中文/英文界面；390px 无横向溢出；只读/已连接能力区分、发送、停止、诊断下载通过；官方原生 thread/read 确认最后任务为 interrupted | 审批与问题卡的数字 ID、未知结果和并发防重发由协议/服务夹具验证，未据此宣称所有真实 MCP 审批都已联调 |
| SSH | 当前可达的已配置服务器可读会话来源计数，并可只读连接已有 daemon、列出已加载会话 | 未发送远端任务；另一用户 A/B/C 不可达，不能声称复现或确认修复其特定故障 |
| 回归 | Python 完整 1528 项，26 跳过、无失败；Desktop/Web 完整 609 项，608 通过、1 跳过。最终连接读取线程修复后，29 项原生协议与服务集成定向测试全部通过 | 原生平台限制仍以当前 macOS 环境为准；不替代 Windows/Linux 实机验收 |
| macOS Test App | arm64 Test App 重新打包，嵌套签名、真实 App 启动与内置 worker 通过 | 本地测试签名、未公证；版本仍沿用候选代码的 2.0.3 元数据，未发布 v2.0.4 |
| 最终测试入口 | 独立 Test App 在 8788 开启局域网访问；实际登录、原 CLI 会话列表与被动历史读取、诊断目标状态均通过；5 个共享界面资源与源码摘要一致 | 正式 8787 网关保留原进程和实例；只读核验未向用户原会话发消息 |
| 手机 App | 本次 CLI 改动均在网关与共享 Web，未修改 Android/iOS 原生代码；浏览器窄屏交互已验证 | 本次 iOS Simulator UI 控制无响应，未进入 App、未完成 WebView 复验；不计为通过。Android 本轮未重新验收，需用户用现有测试 App 实测 |

现有 daemon 的显式接入使用上游 `thread/resume`。该接口无原子 loaded-only 条件，核验后恰逢卸载仍可能冷恢复同一会话；不把预检查描述为绝对 owner 保证。完整功能限制见 [CLI 接入说明](docs/codex-cli.md)。本轮未推送 GitHub。

---

## v2.0.4 本地优化验收（2026-10-13，待发布）

范围为 v2.0.3 后的文件目录返回、Claude 手动额度、源码阅读、PDF/HTML 预览及后续文件头、全屏和 PDF 绘制优化。最终代码为本地 main `077d9c2`，PDF 连续绘制修复为 `a91842a`。用户已确认本轮测试通过。当前安装包版本仍为 2.0.3；v2.0.4 为待发布文档版本，尚未统一构建版本、推送、打标签或发布。

| 范围 | 已完成的验证 | 边界 |
| --- | --- | --- |
| 自动回归 | 最终 Node 603 项：602 通过、1 跳过、无失败；PDF 定向 20/20。四项集成的后端 source-only 回归 1495 项：1466 通过、29 跳过、无失败，此后 PDF 修复未改后端 | source-only 不执行原生平台夹具；跳过项不计通过 |
| 目录返回 | 合成目录 `src/lib → src → 根 → 聊天`，Codex 顶部按钮、共享返回、快速返回与迟到响应保护覆盖；iOS 模拟器逐级返回通过 | 未据此宣称所有系统历史手势均已覆盖 |
| Claude 额度 | 验证被动读取不解密或联网，显式查询才刷新，失败及不识别的响应保留成功快照和原时间；中英文状态通过 | 使用模拟数据；未实际调用用户账号额度接口，不代表全部钥匙串问题已修复 |
| 源码与布局 | 320/390px 中英文文件头、源码高亮/行号、长行换行、未知语言及超限退化；中文、CRLF、NBSP 和复制原文一致 | 只读源码视图；本轮未改终端颜色或光标 |
| PDF 与全屏 | Chromium 验证中文文字层、扫描页、损坏/超限、混合页宽、标签往返和全屏位置；触摸仿真双指缩放 100%→200%，页面整体比例保持 1 | 首次打开或跳到未绘制远页仍需加载；扫描件无 OCR |
| PDF 闪屏修复 | 延迟绘制、取消旧任务、恢复原比例文字层、邻页复用、逐次提交预算回归通过。前台 Chromium 在 6 倍 CPU 限速下快速缩放：修复前短采样 4 帧中 2 帧无可见画布，修复后 7 帧未观察到空白或黑色画布；最终邻页返回复用原 canvas | 短采样验证呈现顺序，不作为帧率基准或任意文档零闪烁保证；单阅读器完成画布约 12 MP、额外绘制约 4 MP，不是全部内存上限 |
| HTML 隔离 | 内联交互/动画、源码切换、全屏状态及标签返回重载通过；cookie、storage、父页与宿主桥访问受阻，网络、表单和跳顶层检查未到达合成目标 | 仅自包含文件；不支持外部资源与后端依赖 |
| Android | 测试 APK 构建与签名校验通过；模拟器混合 PDF 单指滑动、全屏、标签往返位置与 HTML 重新挂载通过 | 模拟器未完成原生双指注入；非正式发布 APK 验收 |
| iOS | Xcode 16.2 + iOS 18.2 Simulator 完整构建、安装和运行；首次连接/重连、源码换行、中文与混合尺寸 PDF、HTML 隔离、全屏、大小限额与目录返回通过。闪屏修复后复验 PDF 显示和全屏 | 本轮未新装物理 iPhone；模拟器自动化未可靠验证原生快速滑动或双指手势。用户总体确认不扩展为逐机型、逐手势矩阵 |
| macOS 测试包 | arm64 测试 App 的架构、嵌套签名、内置运行时、HTTPS 与实际隔离启动通过；更新后的测试网关资源与最终源码一致，配置保留 | 本地测试签名、未公证；正式运行网关保持原进程和实例 |

正式发布前仍需统一版本并完成 Windows x64、macOS arm64/x64、Linux x64/arm64、Android 和 iOS 的对应发布构建、签名/完整性及适用验收。不能复用下方 v2.0.3 CI 结果作为本轮正式构建通过的证据。

---

## v2.0.3 正式版验证（2026-10-13）

本节记录 v2.0.3 的用户验收、源码回归和原生平台构建结果。桌面、Android、iOS 版本统一为 2.0.3，Android/iOS 构建号为 30。下表为优化期间的用户验收，正式构建检查列于其后。

| 范围 | 已完成的验证 | 边界 |
| --- | --- | --- |
| 聊天列表、搜索与设置 | 本地前端完整回归 560 项：559 通过、1 跳过；后端完整回归 1488 项：26 跳过、无失败。浏览器检查中英文、三个客户端、手机横竖屏、平板宽度及 310px 侧栏；后续设置行在 320px、390px 下无裁切或重叠 | 为优化期间的阶段性回归，不是最终发布构建的全平台验收；浏览器尺寸模拟不能覆盖全部真实平板与折叠屏 |
| 列表恢复与工作台 | 验证下拉刷新、错误提示恢复、搜索筛选保留、横竖屏草稿与滚动位置，以及关闭工具标签后的分屏状态 | 采用受控浏览器夹具与定向回归 |
| 登录与设备绑定 | 真实本机 HTTP 验证会话 Cookie 隔离；Android/iOS 原生凭据校验夹具通过；打包网关扫码、一次性兑换、持久绑定、重启恢复与撤销通过 | 不代表所有系统清理、钥匙串异常或设备迁移场景均已真机覆盖 |
| 第三方通知 | 通道读取、保存、测试路由、过期请求隔离及共享中继权限回归通过 | 使用模拟响应与受控本机 HTTP；未据此宣称 Bark、ntfy、PushPlus 在真实手机后台全部送达 |
| macOS Claude 连接 | 最终修复的 78 项定向回归通过，隔离编辑器的完整输入与异常输入检查通过；用户随后确认测试网关实际连接通过 | 真实连接确认来自本轮 macOS 测试；不外推至所有 Claude 版本、Windows 或锁屏冷启动 |
| macOS 测试 App | Apple Silicon 测试包的架构、签名完整性、内置运行时、HTTPS 与隔离启动检查通过 | 使用本地测试签名，未执行公证；不代表正式发布包或 Intel 原生验证完成 |
| Android 更新 | 应用内下载、大小/SHA-256 校验、安装权限交接、进程退出后的已下载包恢复、导出与失败重试经回归和 Android 模拟器验证；电脑协助下载及显式下载方式选择已完成隔离测试，用户确认 Android 测试版可用 | 安装演练使用受控局域网更新源；不能代替每个用户网络对 GitHub 正式资产的下载验证 |
| iOS 测试 App | 完成 Swift 检查、签名及共享资源核对，并已安装到用户连接的 iPhone 供实测 | 设备安装不等于所有 iOS 功能完成验收；正式分发仍需用户自行签名 |

### 正式构建验收

- [源码 CI](https://github.com/try2love/codex-mobile-bridge/actions/runs/38368945783) 全部通过。各环境均运行 1489 项后端测试：Windows Python 3.9/3.13 各跳过 37 项，Ubuntu Python 3.9/3.13 各跳过 35 项，macOS Python 3.13 跳过 33 项；均无失败。跳过项为平台条件或可选环境限制。
- Desktop/Web 回归：560 项，559 通过、1 项平台条件跳过；更新器回归：32 项，31 通过、1 项平台条件跳过。Android/iOS 版本解析、移动下载与安装恢复、原生绑定选择和 iOS 绑定恢复夹具通过。
- [桌面原生 CI](https://github.com/try2love/codex-mobile-bridge/actions/runs/38368989555) 的 Windows x64、macOS arm64/x64、Linux x64/arm64 五个任务全部通过。
- Windows：生成 Setup EXE 与 ZIP，打包 App 启动、连续终端、HTTPS、通知、登录、扫码配对、更新成功/回滚及真实 UI 更新交接通过。原生 Claude 控件夹具通过，正常连接沿用 v2.0.2 路径；这不等于在用户的所有 Windows/Claude 版本上完成真实账号连接或安装器实测。
- macOS：Apple Silicon 与 Intel 均由对应架构的原生 runner 构建；DMG/ZIP 解包、架构、签名完整性、内置运行时、HTTPS、启动、通知、登录、配对与更新链路检查通过。签名为 ad-hoc，未公证；Intel 结果不是由 Rosetta 代替。
- Linux：x64/ARM64 的 Debian 包安装、架构/版本、打包运行时、HTTPS、通知、登录、配对及 AppImage 解包启动检查通过。Linux 仍为实验性支持，Claude 自动初始化仍不支持。
- Android：2.0.3 / versionCode 30 的 APK 已构建，v2/v3 签名校验通过，签名证书与 v2.0.2 发布 APK 一致；保留覆盖安装所需的应用标识与签名。
- [iOS 原生 CI](https://github.com/try2love/codex-mobile-bridge/actions/runs/38368994811) 通过。下载后核对 IPA 主 App、两个扩展均为 2.0.3 / build 30，标识和资源正确，未包含签名或描述文件；Xcode 源码 ZIP 与候选提交一致。安装仍需用户自行签名。
- [v2.0.3 标签构建](https://github.com/try2love/codex-mobile-bridge/actions/runs/38371899527) 的五个桌面原生目标与 iOS 全部通过，生成正式分发文件。
- [发布文件完整性 CI](https://github.com/try2love/codex-mobile-bridge/actions/runs/38375594938) 两次下载完整 Release 草稿，核对全部 15 个文件及 14 项内容文件的 SHA-256；更新校验清单后再次下载验证通过。Android 文件与已核验签名的本地 APK 一致；Windows x64、macOS arm64/x64 的更新清单签名、安装包大小和哈希通过 v2.0.2 升级校验。本机仅取回小型报告，复核文件 ID、大小、摘要及已批准的发布说明与草稿一致。

历史验证记录保留如下，不作为 v2.0.3 的新增验收结果。

---

## v1.4.0 发布候选检查（2026-10-06）

- 用户已验收 Preview 并授权正式发布；保留 PR #11 原始提交历史及 Preview 期间的兼容性修复。
- 本地完整 Python 套件 473 项：467 通过、6 项 Windows 条件跳过；Desktop/Web 144 项通过；更新套件 15 通过、1 项 Windows 条件跳过。
- 未确认发送支持显式忽略，记录保留以阻止同一消息自动重发；账号切换阻塞同步解除。HTTP 操作需登录、同源和 CSRF 校验，仅允许处理未确认记录；明确的提供商拒绝在记录发送前校验。
- 折叠箭头增大，空白地址输入框聚焦时提供 HTTPS 前缀。最终跨平台构建、签名清单与线上资产验证由发布工作流完成，以下保留本地 Preview 验证历史。

## v1.4.0-beta.3 界面验证（2026-10-06，未发布）

- 复现 Skill 描述裁切：旧卡片固定 74px，测试内容需要 196px。恢复自适应高度，移除固定高度虚拟列表，保留目录缓存、搜索和分页，按真实滚动位置加载后续页。
- 390px 手机宽度实测完整描述可见，卡片高度随内容增长，无页面横向溢出；截图已检查。更新样式与脚本资源标识，避免浏览器继续使用旧 CSS。
- Desktop/Web 回归 143 项通过，包含完整描述、真实滚动分页、搜索与选择状态。
- 隔离 Electron 检查通过：局域网、本机及四种外网连接均可折叠；已有配置默认收起，新增配置展开，重绘保留状态；折叠后的在线指引可点击，校验错误自动展开定位。
- beta.3 macOS arm64 DMG/ZIP 已生成。打包 App 的折叠、指引及隔离启动停止通过；DMG 架构、深度签名、内置网关和 TLS 检查通过。未公证，未构建其他平台。
- 当前安装的 App 和真实网关均未替换；没有 GitHub 推送或线上发布。

## v1.4.0-beta.2 定向修复验证（2026-10-06，未发布）

- 复现正常安装的 Skill 符号链接阻断目录，以及过期账号切换记录误拦原提供商发送。修复前失败，修复后通过。
- 原生只读目录实测：71 个 Skill，无目录错误，链接型 Skill 可选择；首次约 0.172 秒，内存缓存约 0.0002 秒，磁盘缓存约 0.0006 秒。此为本机一次测量，不是性能保证；测试缓存位于项目临时目录。
- 目录、账号、聊天 IPC 和原生 Fast 定向 Python 回归：125 项，123 通过、2 项 Windows 条件跳过。Desktop/Web：142 项通过。
- 已验证原生目录发现的外部路径与符号链接、断链不阻断其他条目、加载后链接目标变化拒绝发送、保留原会话提供商及 IPC owner；加载错误退出等待状态并可重试。
- 隔离 Electron 测试确认各连接方案旁的中英文指引链接及实际点击 URL，界面截图已检查。线上教程 HTTP 200，五个目标章节均存在。
- macOS arm64 DMG/ZIP 已生成；DMG 解包架构、深度签名、内置网关和 TLS 检查通过；打包 App 隔离启动停止、在线指引、配置定位及凭据检查通过。
- 未替换已安装 App，未重启真实网关，未向真实聊天发送测试消息。真实手机发送验收仍待用户；未构建其他平台。本次没有推送 GitHub 或更新线上网站。

## v1.4.0-beta.1 本地整合验证（2026-10-06，未发布）

- 来源：本地 v1.3.3 后续改动与 PR #11 的 cdcd28cf0 整合；保留普通用户 SSH、固定 Cloudflare、凭据管理、登录保护和原生 Fast。自定义 API 继续使用现有供应商目录读取策略。
- 已新增并通过回归：完整远端 helper 构造、独立模型接口的 Fast 能力与当前档位、原生供应商权限边界、Skill 链接真实目标校验、分页期间新选择、更新停止请求与原 PID 退出确认。
- Python：完整套件 467 项，457 通过、10 跳过；其中 4 项 SSH 测试已用现有打包依赖环境补跑全部通过，剩余 6 项仅适用于 Windows。合计 461 项通过。
- Desktop/Web：141 项通过。更新 Node 套件：15 项通过，1 项 Windows 条件跳过。
- 本地 macOS arm64 DMG、ZIP 已生成。DMG 实际解包后通过架构、App 深度签名、内置网关签名与证书验证；签名为 ad-hoc，未公证。
- 打包 App 使用隔离数据通过启动停止、内置 cloudflared、默认入口通知、字段定位、5 秒提示及凭据保留检查；打包网关通过持久登录、重启、设备撤销、IP 封禁、白名单与电脑端恢复检查。
- 未测试本次候选在真实 Cloudflare/SSH 入口和 iOS 真机上的完整链路；未构建 Windows、Intel Mac 或 Linux 包。需要用户本地验收后，才进入 v1.4.0 正式发布。
- 没有推送代码、合并远端 PR、发布 Release 或替换 Applications 中现有 App。

---

## PR #11 作者提供的 v1.3.4 验证记录（历史参考，非本地整合验收）

- Quick Tunnel：排除 Cloudflare API 域名误识别；cloudflared 仍在重试时保持 connecting，不再提前失败或重启存活进程。真实包内隧道冒烟通过，本机与外网 HTTP 均为 200。
- 更新链路：官方直连优先、受限镜像兜底；签名与包哈希不放松。检查按钮立即进入忙碌态，更新助手重试自有网关停止确认，保留启动输出/控制错误并持久化更新结果日志。本机 Bark 测试请求不再经过系统代理，避免设备 Key 泄露给代理。
- 图片预览：本机会话可渲染模型 Markdown 本地图片和运行时 `ImageView` 证据；模型 Markdown 仍限制在 workspace/visualizations，只有 `ImageView` 允许桌面截图特例。兼容 `ImageView` / `imageView`，空正文不占位，路径不跨会话暴露，仍需登录与图片类型校验。
- 模型目录：自定义 provider 优先读取运行时 `model/list`，仅在无原生目录时回退 OpenAI-compatible `/models`；目录携带当前 effort，手机端可加载 3 个 GLM 模型与 low–ultra 强度，且不向其他端点转发凭据。
- 独立加载：进入会话时 `catalog?kind=models` 与 `catalog?kind=skills` 并行请求，分别缓存；模型读取不被 Skill 扫描阻塞。Skill 默认 200 条、最大 500 条分页，搜索 200ms debounce，虚拟列表每次仅渲染约 30 条；重复打开等待同一 pending 请求，不重复触发 runtime。
- Skill 一致性：用户自装 Skill 权威目录为 `~/.codex/skills`，符号链接逃出 `~/.codex` 时不触发 runtime 扫描；SQLite 按 `CODEX_HOME + cwd` 分桶，WAL/0600/原子写入，5000 条目录分页和搜索通过。发送前校验路径边界、文件大小、mtime 和 SHA-256，失效选择不允许静默发送。远端 SSH 在远端主机读取和校验，不把远端 metadata 写入本机。
- 竞态与滚动：搜索或显式刷新会递增 Skill 请求代际并重置滚动位置；延迟 append 返回时若查询已变化则丢弃，不覆盖新搜索结果。
- 最终回归：Python 425 项通过、6 项平台条件跳过；Desktop/Web Node 140 项通过。包含与 main 新增通知监控/能耗优化合并后的完整套件，并覆盖 Windows/POSIX 图片路径归一化。
- macOS arm64 v1.3.4 包通过深度严格签名、架构、内置运行时、公网 HTTPS 和打包 App 隔离启动冒烟校验。

---


# 验证记录

## v1.3.3 发布准备（2026-10-05）

- 通知订阅在任务结束后释放；等待审批仍保留，新运行通过实时事件或 30 秒元数据增量检查发现。独立持久化完成通知重试，并覆盖断线恢复、重新启用、先空闲后完成等边界。
- Python 全量 409 项：405 通过、4 项平台条件跳过，通知专项 39 项通过；桌面/Web 131 项通过；更新器 13 项通过、1 项 Windows 条件跳过。正式五架构包仍由标签发布工作流重新测试、构建与验证。
- 独立 macOS arm64 测试 App 已完成实际启动、包内工作进程响应、相同快照不重绘以及签名校验；测试实例关闭后，原正式 App 和网关健康检查正常。
- 同一网关的 30 次只读状态查询：独立进程 CPU 2.1389 秒，复用进程 CPU 0.2727 秒，减少 87.3%。仅代表该查询路径，不代表整机或整个 App 的能耗降幅；未重新测量 12 小时电源指标。
- 原生窗口标题覆盖和重复语言设置有自动化回归；用户报告的偶发标题闪烁尚待长期使用确认。

## v1.3.2 发布准备：网关启动与入口通知

- 默认关闭的独立开关、可选网关名称、当前入口测试与更新前配置提示；复用启用的通知通道，独立于聊天订阅。每次网关启动重新发送，即使地址未变；同一次运行内对相同列表去重。用户已验收临时隧道与局域网真实通知，并授权发布 v1.3.2；保持 v1.3.1 正式运行实例不变。
- 通知汇总已启用的局域网、NAS / 已有反代固定域名、自有服务器（SSH 转发建立后）和已就绪的临时 HTTPS；遵循网卡选择，不包含关闭入口与回环地址。稍晚就绪的入口补发更新。固定域名由用户完成部署，本机健康及转发状态不证明远端 HTTPS 可达。
- Python 398 项回归：394 通过、4 项平台跳过；桌面/网页 Node 128 项通过。新增验证相同地址重启重发、固定地址与局域网汇总、网卡与入口开关过滤、延迟就绪更新，并保留各通道独立重试、停止/关闭后抑制发送及手动测试覆盖。
- 新 macOS arm64 测试包通过签名验证；包内运行时结合本机 HTTP 接收器验证 6 次通知：临时入口首次启动、同址重启、地址变化、手动测试，以及固定域名和局域网汇总在两次启动时发送。仅模拟固定域名部署。新测试 App 已启动，真实临时隧道就绪，ntfy 与 Bark 均接受本次启动通知；正式版网关保持运行。
- 前一版独立 App 的真实 Cloudflare 临时隧道和 ntfy / Bark 通知已由用户确认测试通过；不代表 PushPlus 或个人服务器真实部署已验收。

## v1.3.1 发布准备（2026-10-04）

- 用户已完成临时 App 与局域网网页测试，并明确批准合入 PR #8、发布 v1.3.1；包含 Goal 生命周期、计划修改、通知偏好、历史读取及手机布局优化。保留原作者提交，README 与发布说明明确署名。
- 最终本地 Python 全量 385 项：381 通过、4 项平台条件跳过；桌面/Web 127 项通过；更新器 13 项通过、1 项 Windows 条件跳过。Node 检查复用已有依赖，未安装新软件。
- 320px 与 390px 手机宽度检查发送栏保持一行、无横向溢出；320px 下目标操作按钮同排。临时包已完成 macOS arm64 构建、签名校验与实际局域网资源核对。
- 双语发布说明、README 和官网下载入口更新为 1.3.1，历史视频与截图继续标注 v1.3.0。正式发布由原生五架构 CI 重新构建并生成签名更新清单。
- 本地模拟及用户验收不代表 Windows/Ubuntu 真机、SSH Goal 或所有 Codex 运行时已验证；Linux 保持实验性，Goal 控制仅支持本机。

## v1.3.0 正式发布（2026-10-03）

- 用户验收后，标签 `v1.3.0` 指向 `9d798f12c8f9001e2a6c39638c8ed5e0bd3b78e4`，Ubuntu 集成和账号功能一并进入正式版本。[预检五架构构建](https://github.com/try2love/codex-mobile-bridge/actions/runs/37123464691)、[正式签名发布](https://github.com/try2love/codex-mobile-bridge/actions/runs/37124047542)与[正式标签测试矩阵](https://github.com/try2love/codex-mobile-bridge/actions/runs/37124047365)全部成功。
- Apple Silicon、Intel Mac 与 Windows x64 原生 runner 验证安装包、GUI/网关启动、登录设备管理、通知、二维码登录和升级/失败回滚。Ubuntu 22.04 x64 与 ARM64 原生 runner 验证 DEB 安装、AppImage 解包启动、TLS、登录、通知和语言持久化；已查看 Linux GUI 截图。五架构均通过包内 API 账号添加、网关重启后读取、密钥不外露与删除检查，未使用真实账号或模型推理。
- [v1.3.0 Release](https://github.com/try2love/codex-mobile-bridge/releases/tag/v1.3.0)已公开且为最新正式版，12 个附件齐全。10 个安装/更新包的 GitHub SHA-256 元数据与校验文件一致；用原客户端公钥验证六个旧版本到三个目标的更新选择，共 18 组通过。未在本机重复下载全部大包；原生包内运行验证来自上述 CI。
- 双语官网增加多账号、上游模型与 Ubuntu 下载入口，保留 v1.2.0 视频的版本标注。真实浏览器在 320/390/768/1280 宽度下检查中英文布局，五个下载入口均指向 1.3.0，没有横向溢出，已查看桌面英文与手机中文截图。
- Linux 保持实验性标注，应用内更新仍仅支持 Mac/Windows。真实 Codex 桌面版本的 IPC、Windows/Ubuntu 账号切换、Wayland/FUSE 和用户真实上游不能仅由隔离 CI 推断为全部通过。Mac 仍为 ad-hoc 签名且未公证，Windows 无证书签名。

## v1.3.0 发布准备（2026-10-03）

- 用户已完成本地体验并明确批准发布 v1.3.0。包含多账号/API 管理、上游模型目录、额度展示与计时、computer use 授权修复，以及 Ubuntu x64/ARM64 集成。
- 发布前本地 Python 全量 320 项中 316 通过、4 项平台条件跳过；桌面/Web Node 115 项通过；更新器 13 项通过、1 项 Windows 条件跳过。新增包内账号持久化检查进入五架构共用登录验收脚本。
- Ubuntu 集成提交 `e5f1596` 的原生五架构[桌面构建](https://github.com/try2love/codex-mobile-bridge/actions/runs/37111811063)与[测试矩阵](https://github.com/try2love/codex-mobile-bridge/actions/runs/37111811019)已通过；v1.3.0 完整提交仍须重新通过这些检查。原生 CI 不替代具体 Codex 桌面版本的真实 IPC 测试。
- 版本和 lockfile 更新为 1.3.0；双语发布说明、下载链接和账号/Linux 使用文档同步。Linux 继续标注实验性，应用内更新仍仅覆盖 Mac arm64/x64 与 Windows x64；公钥沿用现有发布身份。

## 网页聊天上游模型目录（2026-10-03，本地试用，未发布）

- `scripts/smoke-api-catalog.py` 使用独立 Codex 目录、虚构 Key 和回环模拟上游复现：上游仅有两个 Gemini 模型，旧会话目录仍返回官方 GPT 系列。修复后使用原生有效配置查询带认证的 `/v1/models`，只返回这两个 Gemini ID；没有调用真实上游或模型推理。
- 模型目录按聊天提供商、工作目录和执行主机读取，缓存区分提供商。官方账号保留原生目录；API 查询失败时不退回 GPT，显示错误并保留手动输入。旧模型不在列表时要求选择后应用，读取目录不改变会话模型。SSH 注入的模型查询与 TLS 源文件同步纳入打包。
- Python 全量 319 项中 315 通过、4 项平台检查跳过；随后新增的原 owner 应用 Gemini 模型专项测试通过，验证缺少推理强度元数据仍可应用且不触发消息。Node 115 项通过，覆盖网页选项、旧模型提示、应用请求与查询失败路径。
- macOS arm64 本地测试包重新构建，完整性签名、隔离 GUI 与包内工作进程启动通过；包内 Web 和 SSH 目录依赖与最终源码逐字节一致。证据在 `.tmp/account-switching/catalog-*.log`。
- 本轮范围为 Bridge 网页聊天模型选择器，没有修改官方 Codex 桌面应用。未使用真实账号、重启用户 Codex、替换安装、提交、推送或发布。用户自定义提供方的模型列表和 Responses 兼容性，以及 Windows/Ubuntu 实机仍待用户验收。

## API 路由、额度布局与 computer use（2026-10-03，本地试用，未发布）

- 参考 Cockpit 1.3.65 的认证与配置协同方式，切换 API 同时写入原生 `auth_mode=apikey` 认证、Responses 提供商和 `openai_base_url`，修正已存在的强制登录方式冲突。当前运行时禁止覆盖内置 `model_providers.openai`，因此使用其支持的顶层地址配置；回到官方账号时清除该覆盖，不修改历史数据库。
- `scripts/smoke-accounts-routing.py` 使用桌面内置 Codex 0.160.0、独立数据目录、虚构密钥和回环 HTTP 模拟服务，验证原生 API 登录状态、新建默认/显式 openai 聊天，以及恢复旧 openai 聊天，实际请求均命中指定 `/v1/responses` 并携带正确 Bearer。外部 HTTP(S) 连接由本地代理阻断；未发送真实模型请求。
- 两端当前接入置顶；重置卡数量紧邻名称，额度位于账号信息区域、操作按钮上方。网页侧栏统一固定入口，按接入类型显示“账号与额度”或“API 接入”。移除桌面问题反馈与贡献代码入口。
- 首次打开账号面板自动查询官方额度；随后面板可见时每五分钟更新，手动点击“查看剩余额度”立即查询并重置五分钟计时。隐藏/关闭页面停止查询，面板不可见时的列表或窗口焦点更新不触发首次额度查询。后台自动请求共享五分钟缓存，手动查询和重置后的额度读取绕过缓存。
- 对照本机桌面 computer use 卡片与原生 MCP elicitation 协议，网页传递用户选择的 `_meta.persist=session/always`；后端对照实时请求验证范围，拒绝过期请求、不支持的范围、拒绝操作附带持续授权及普通表单夹带元数据。保留桌面与网页同义的三个选项，不扩大“本次允许”的含义。
- Python 全量 312 项中 308 通过、4 项平台条件跳过；桌面/Web Node 113 项通过，新增虚拟时钟测试验证首次自动查询、手动查询重置计时与页面隐藏暂停。隔离 Electron 桌面交互、390px 中英文网页排版、固定入口位置与无隐式额度查询通过，截图已检查。
- 本地 macOS arm64 测试包已构建并完成签名、GUI 启动及包内网关检查；未替换现有安装，未登录/切换真实账号、重启用户 Codex、消费重置卡、提交、推送或发布。第三方真实 API、真实 computer use 持续授权、官方账号切换和 Windows/Ubuntu 实机仍待用户验收。证据在 `.tmp/account-switching/optimized-*.log` 与 `routing-after.log`。


## 账号切换修复与紧凑额度（2026-10-03，本地试用，未发布）

- 回归复现局域网 HTTP 缺少 `crypto.randomUUID()` 时切换请求未发出，增加 `getRandomValues` 请求 ID 兜底与可见错误；桌面 IPC 错误去除外层调用包装。
- 回归复现断开连接的旧运行状态、连接错误误阻塞切换，以及 idle 状态下待确认请求漏检。现在仅以已连接任务的运行/确认状态和排队/未知发送阻塞，并显示具体聊天。真实活跃任务仍阻止切换；仍要求用户确认所有桌面任务结束，未增加强制绕过。
- 根据原生有效配置与官方账号身份识别实际当前接入，匹配已保存账号后禁用切换、编辑和删除；隔离包内网关实测导入后识别当前 API，以及外部修改配置后的标记更新。无需先从 Bridge 切换一次。
- 官方账号列表显示额度进度条与重置卡数量；所有保存接入均可查看模型列表。后台使用账号私有凭据查询，缓存脱敏结果，当前官方账号优先使用正在生效的认证；API 不读取官方额度。新增详情 HTTP 路由保留登录、CSRF 和精确字段限制。
- 桌面“账户与额度”并入“账号与接入”，列表额度紧凑展示，当前账号完整恢复时间与重置卡操作折叠保留。Electron 实际窗口完成合成数据截图、当前按钮禁用与无横向溢出检查；没有消费真实重置卡。
- Python 全量 307 项中 303 通过、4 项条件跳过；桌面/Web Node 109 项通过。隔离 Electron 增删改、扫描导入、模型查询通过；macOS arm64 本地包启动、包内网关模型查询和当前接入识别通过。
- 未改动真实登录、重启当前 Codex 或发送模型推理；真实手机切换、官方账号 A/B、实际额度/模型权限，以及 Windows/Ubuntu 生命周期仍待用户验收。未提交、推送或发布更新。

## 本机配置导入与上游模型（2026-10-03，本地试用，未发布）

- 桌面端增加当前/指定 Codex 目录扫描，识别原生文件官方凭据、API Key、`model_providers` 和 `profiles`；选择后导入，不修改当前配置或自动切换。导入前校验源配置未变化，重复导入去重；系统凭据库、缺失环境变量、非 Responses 协议及额外认证参数有明确边界说明。
- 自定义 API 表单增加手动 `GET /models` 查询与模型选择，支持新填密钥、已有接入的保存密钥和扫描候选的后端凭据。返回值只含模型 ID；拒绝重定向，限制响应大小和请求等待，网络/权限/格式错误不返回上游正文，保留手动填写。异步结果不会填回已改变的 API 表单。
- Python 全量 298 项：294 通过、4 项平台条件跳过；桌面/Web Node 105 项通过。覆盖文件官方凭据与 profiles 导入、去重、源配置变化、缺失密钥、HTTP Bearer、空列表、重定向、脱敏错误和桌面专有路由边界。
- 真实 Codex 运行时在隔离目录确认提供商配置可被扫描、读取密钥并仅在后端使用，原配置保持不变。Electron 实测走通扫描、选择、查询本机模拟上游、选择模型后导入，以及已有 API 密钥留空时查询；未登录真实账号或调用推理。首次 UI 夹具缺少原生提供商必填的 `name`，补全夹具后通过。
- macOS arm64 本地测试包已重建并通过完整性签名验证；包内网关实测完成扫描、导入、模型查询和删除，源配置逐字节保留。测试网关与模拟上游均已停止。
- 仍不发布更新。真实账号和用户上游的可用性、Windows/Ubuntu 实机行为待用户验收；本轮没有扫描用户真实认证目录或向真实上游发送凭据。

## 多账号与 API 切换（2026-10-03，本地试用，未发布）

- Ubuntu 分支已在本地合入 `main`（`e5f1596`），账号功能在 `feature/account-switching` 开发。版本仍为 `1.2.2`，未推送、创建标签、发布 Release 或更新官网；须用户真实测试并明确批准后才可发布。
- 仅桌面私有控制通道可添加、修改、删除账号及发起官方登录；网页只读取脱敏列表并切换已保存接入。切换请求保留登录、同源、CSRF、精确字段与重复请求约束，免密网页禁止切换。凭据采用本机受权限保护的原生文件存储，并非额外加密保险库。
- 切换前阻止活跃/待确认任务和排队/未知结果消息，暂停聊天写入及后台发送；退出官方 GUI 后替换配置/认证，再启动核验，Bridge 网关保持运行。模拟覆盖退出时配置更新、令牌保留、失败回滚、中断恢复、恢复期间与额度操作互斥、原历史不变及旧 provider 保护。
- Python 全量 289 项：285 通过、4 项平台条件跳过；最后的恢复互斥调整后，账号专项 18 项复测通过。桌面/网页 Node 101 项通过；更新器 13 项通过、1 项 Windows 检查跳过。
- 真实 Codex 运行时在隔离目录完成 API provider 配置写入、删除及无关设置保留；未登录真实账号或发送模型请求。Electron 源码界面完成合成 API 添加、重命名、删除、密钥隐藏及中英文截图检查。Ego Browser 检查中英文 320/390/768/1280 布局、确认请求、切换期间禁用操作，网页无凭据输入控件。
- 本地 macOS arm64 测试包完成内置网关构建、ad-hoc 完整性签名验证、隔离 GUI 启动，以及包内网关启动和账号增删改查。未替换已安装 App；未使用 Apple Developer ID 签名或公证。
- 真实官方账号 A/B 切换、实际自定义 API 请求、Fast/额度/重置卡切换后的行为，以及 Windows/Ubuntu 真机进程退出启动仍待用户验收。现有 CI 配置与模拟测试不能替代这些实测。使用、存储与恢复边界见 [账号与接入](docs/account-switching.md)。

## Ubuntu 适配开发分支（2026-10-03，尚未发布）

- 基于 `0872436` 新建 `codex/ubuntu-support`。用户提供 Ubuntu 22.04 x64 / ChatGPT `26.930.31730` 安装信息：启动器 `/usr/lib/chatgpt/codex-launcher`、运行时 `/usr/lib/chatgpt/resources/codex`、`codex://` 关联 `chatgpt.desktop`。这仅确认安装布局，不代表 IPC 已联通。
- Windows 主机执行桌面 Node 测试 89 项、更新器 14 项，全部通过；平台相关 Python 测试 34 项中 32 通过、2 项平台检查跳过。新增 Linux 专项 8 项中 7 通过、POSIX 权限/符号链接检查跳过。Cloudflare 两种架构使用合成二进制验证校验、权限和安装路径，未下载运行真实 Linux 程序。
- 首轮全量 Python 回归 267 项：260 通过、5 跳过、2 个 HTTP 拒绝路径发生 Windows `ConnectionResetError / WinError 10054`。将本次修改的 Python 模块替换为 `origin/main` 原文（仅内存加载，不改工作区）后重复两个测试 25 轮，共 50 次中复现 6 次同类错误，确认主分支也存在该不稳定行为；未将其伪报为全绿或混入本次适配修复。
- 已新增 Ubuntu 22.04 x64 / ARM64 原生构建矩阵、`.deb` 安装与 AppImage 解包启动检查、架构/版本门禁、隔离 GUI/认证/通知/扫码/TLS 验证及截图产物。工作流 YAML、脚本语法和 diff 空白检查通过；尚未推送运行 CI，未生成已验收 Linux 安装包。
- 尚未直接登录虚拟机，也未验证真实桌面 IPC、真实会话交互、VMware 手机链路或 ARM64 真机。未操作真实聊天、修改认证或防火墙。Linux 暂不启用应用内更新，也不依赖托盘隐藏窗口。使用与验收边界见 [Linux 文档](docs/linux.md)。

## v1.2.1 消息操作与发布验收（2026-10-03）

- 网页新增完整 Markdown/代码复制、最近用户消息原生编辑重发、历史消息编辑后分支、按已完成轮次分支及来源会话返回。后台校验消息位置和内容版本，操作意图持久保存，未确认的请求不自动重放；分支创建成功但激活失败时保留编辑草稿。
- 本机 Codex 包静态确认 `thread-follower-edit-last-user-turn` v2（SSH 使用 v3），由原 owner 执行编辑。分支使用原执行主机的短生命周期运行时，显式保留模型与 provider，要求 `lastTurnId` 和 `deferGoalContinuation` 能力；不会向该辅助运行时发送 `turn/start`。
- 隔离的实际 Codex 运行时使用本地虚拟提供商和两轮合成历史完成定点分支，只保留第一轮，原始记录逐字节不变；未使用真实认证或发送模型请求。原生编辑发起、SSH 路由及错误路径采用 fixture 验证，未在真实用户会话中重新生成回答。
- Python 全量 236 项中 232 通过、4 项平台检查跳过，包含 HTTP 鉴权/CSRF/同源检查与消息操作 13 项测试。能力预检明确失败时可在升级 Codex 后重试同一分支请求，未确认的实际操作仍不重放。桌面/网页 Node 79 项通过，覆盖长正文分块、版本变化、切换取消、未知结果去重与编辑草稿恢复；更新器 13 项通过、1 项 Windows 专用检查跳过。
- Ego Browser 在隔离 HTTP 网关实际完成复制 18,641 字符回复、5,600 字符代码、自动复制不可用时选中全部文本、最新消息重发、历史编辑分支、仅保留前两轮的普通分支和返回来源。原会话历史编辑位置保持不变；390px 编辑/分支截图已查看，中英文 320/390/768/1280 布局无横向溢出。剪贴板自动写入使用受控接收器核对原文，手动兜底通过真实 DOM 选择检查。
- 同一浏览器通过 12 项 Markdown 渲染检查、18 项时间线检查与 11 项显示分类检查；官网新增内容与三类下载地址通过中英文 320/390/768/1280 布局检查。
- 首轮预构建的 Intel Mac 在测试脚本读取启动窗口时出现 `Execution context was destroyed`，升级尚未开始；正式流水线同平台完整复验通过。测试现通过有时限的就绪轮询处理初始页面上下文切换。首轮正式 Windows 升级检查出现 `gateway.stop` 的 `WinError 5`，发布被门禁阻止；停止记录先删除、双方再竞争清理停止文件的交接缺陷已由故障注入回归复现并修正。网关先清理请求再确认停止，收到确认的请求方不再删除；原生 Windows 安装包复验结果见后续记录。
- 修复提交 `fda4df9aa416b8961e1ccccbcec187ba9e5f1214` 的[正式签名发布](https://github.com/try2love/codex-mobile-bridge/actions/runs/37060857447)与[五组标签测试矩阵](https://github.com/try2love/codex-mobile-bridge/actions/runs/37060857297)全部通过。Apple Silicon、Intel Mac 与 Windows x64 原生 runner 均完成包内程序、安装、通知、登录、扫码和升级恢复验收。Windows 日志明确确认 `legacy-cwd`、`success`、`rollback` 三个场景通过，四份配置逐字节保留。
- [v1.2.1 Release](https://github.com/try2love/codex-mobile-bridge/releases/tag/v1.2.1)已公开并标记为最新正式版，8 个附件齐全。六个包的 GitHub SHA-256 与 `SHA256SUMS.txt` 一致；三个 ZIP 的大小和摘要匹配签名清单。以 App 内既有公钥验证 1.2.0、1.1.0、1.0.0、beta.7 到三平台的更新选择及签名，共 12 组通过。本机没有重新下载全部大型安装包，包内运行证据来自上述原生 CI。
- [官网部署](https://github.com/try2love/codex-mobile-bridge/actions/runs/37062046126)成功，公开 HTML 的 SHA-256 与源码一致。真实浏览器验证中英文新功能、三个 v1.2.1 下载入口及 320px 无横向溢出。三种安装包通过 GitHub 附件 API 的 HEAD 请求返回 HTTP 200，内容大小匹配发布记录；本机 curl/Node 直接访问大包 CDN 曾出现 TLS 失败或超时，改用官方附件接口完成核对。
- 版本和 lockfile 更新为 `1.2.1`，双语说明与下载文档同步；官网保留标注版本的 v1.2.0 演示，并补充 v1.2.1 消息操作。本轮未替换正在运行的本地 App、网关、配置或真实模型会话，未在用户实体手机上复验。Mac 仍为 ad-hoc 签名且未获 Apple 公证，Windows 无证书签名；更新清单沿用既有签名身份。

## v1.2.0 正式发布与官网更新（2026-10-03）

- 版本号与 lockfile 统一为 `1.2.0`，整合下文已验证的工作模式、目标栏与长模型显示、通知监控管理、多附件、会话状态标识和 Fast 设置；双语发布说明及下载文档同步更新。
- 发布前本地完整 Python 回归共 221 项：217 通过、4 项既有环境检查跳过；桌面/网页 Node 75 项全部通过；更新器 Node 共 14 项：13 通过、1 项平台条件跳过。版本一致性、新资源引用和 Git diff 空白检查通过。
- [发布前桌面构建](https://github.com/try2love/codex-mobile-bridge/actions/runs/37052529242)、[正式签名发布](https://github.com/try2love/codex-mobile-bridge/actions/runs/37053611646)和[版本标签测试矩阵](https://github.com/try2love/codex-mobile-bridge/actions/runs/37053610860)全部通过。正式流程在 Apple Silicon Mac、Intel Mac 和 Windows x64 原生 runner 上重新构建，完成包内运行时、Mac DMG/ZIP 安装、App 启动、通知、登录设备、扫码与升级/故障回滚验收。
- 首轮 Windows Python 3.13 在通知监控测试的临时目录清理时报 `WinError 32`，日志确认是测试夹具未关闭 SQLite 连接；连接上下文只管理事务。按现有测试模式使用 `contextlib.closing` 显式释放句柄，5 项监控定向测试与 Windows runner 复验通过。
- 修复后提交 `427080b` 的[五组 Python 测试矩阵](https://github.com/try2love/codex-mobile-bridge/actions/runs/37052529284)全部通过，覆盖 Windows/Ubuntu 的 Python 3.9、3.13 和 macOS Python 3.13。
- [v1.2.0 Release](https://github.com/try2love/codex-mobile-bridge/releases/tag/v1.2.0)已公开并标记为最新正式版，来源提交 `bf17c666d7e8e80468027a3c1c05c9b6bf7370e3`。8 个附件齐全；下载公开更新清单和校验文件，使用 App 内既有公钥验证 1.1.0、1.0.0、beta.7 到全部三个目标的版本筛选与签名，共 9 组通过。六个包的 GitHub SHA-256 与校验文件一致，三个 ZIP 的大小与摘要也匹配签名清单。本机未重新下载全部大型安装包，包内运行验收来自上述 CI。
- 官网及演示改为 v1.2.0 功能说明，下载指向正式发布的三个安装包。中英文 320/390/768/1280 宽度无横向溢出；语言记忆、链接、放大图和键盘导航通过。128.667 秒视频包含 9 章和各 23 条中英字幕，中段/末章播放和切换语言保留位置通过；最终抽帧及封面确认无旧版预览标记。视频、封面和字幕使用版本查询参数更新浏览器缓存。
- 本轮未替换正在运行的本地 App、网关、配置或真实模型会话，也未在用户的 Windows、Intel Mac 或真实手机硬件上复验。Mac 仍为 ad-hoc 签名且未获 Apple 公证，Windows 无证书签名；更新清单签名沿用既有身份。

## v1.1.0 正式发布与官网更新（2026-10-02）

- 版本号与 lockfile 统一为 `1.1.0`，中英文发布说明及使用文档覆盖移动端紧凑布局、输入区收起、内容显示开关、主题/字号设置和 Windows 更新目录占用修复。保留 Intel Mac DMG、Apple Silicon DMG、Windows Setup.exe 与三个 ZIP 更新包。
- 本地 Python 回归共 182 项：177 项首次通过、4 项平台条件跳过；发现既有 CSP 测试的脚本清单遗漏新增 `presentation.js`，更新清单后该项定向复测通过。前端/桌面 Node 52 项通过，更新器 Node 13 项通过、1 项 Windows 专属检查跳过，会话打开回归通过。前端实际浏览器验收见下文。
- [发布前桌面构建](https://github.com/try2love/codex-mobile-bridge/actions/runs/37022194960)、[正式签名发布](https://github.com/try2love/codex-mobile-bridge/actions/runs/37023188508) 与[版本标签测试矩阵](https://github.com/try2love/codex-mobile-bridge/actions/runs/37023187660)全部通过。正式流程在三个原生 runner 上重新构建，完成包内运行时、Mac DMG/ZIP 安装、App 启动、通知、登录设备、扫码与真实升级/故障回滚验收。
- [v1.1.0 Release](https://github.com/try2love/codex-mobile-bridge/releases/tag/v1.1.0) 已公开并标记为最新正式版，来源提交 `b88e895c6c2327293aa10cecc2a85b055d055ded`。8 个附件齐全；下载公开的更新清单和校验文件后，使用 App 内公钥验证全部三个更新目标，确认 1.0.0 / beta.7 的版本筛选与验签接受 1.1.0。六个包的 GitHub SHA-256 与校验文件一致，三个 ZIP 的大小与摘要也匹配签名清单，三个安装包下载入口实际返回 HTTP 200。本机没有重新下载全部大型安装包，包内运行验收来自上述 CI。
- [产品页部署](https://github.com/try2love/codex-mobile-bridge/actions/runs/37024449314)成功。官网更新版本号、三平台下载、Windows 旧版覆盖升级说明及四张新版手机截图，新增显示设置介绍。图片来自实际网页组件与合成演示数据；本地 1280px、390px 和 320px 预览无横向溢出，图片放大可用。浏览器访问公开官网，HTML 与全部 8 张图片的 SHA-256 和源码一致。

## 对话内容显示设置（2026-10-02，本地试用）

- 网页“显示设置”新增独立的思考摘要、执行过程开关，默认均开启，并沿用浏览器本地设置保存。执行过程包含工具、命令、文件变更及标记为 `commentary` 的进度说明；用户消息、最终回复、未标记阶段的旧回复、错误和待确认卡片继续显示。
- 开关即时作用于已有历史及实时新增/替换的记录；隐藏内容不触发新内容提示。滚动定位跳过隐藏记录，过滤后可继续回填历史回复，重新显示时保留展开状态。
- 52 项前端/桌面 Node 检查通过；Ego Browser 的 18 项既有时间线检查和 11 项新增分类/流式/历史检查通过。真实设置界面验证独立开关、刷新保存、待回应卡片保留、中英文和恢复默认；390px 手机、320px 窄屏、1280px 电脑界面无横向溢出。使用隔离示例数据，没有发送真实模型请求。
- 已构建、验证签名并备份替换本地 macOS arm64 App，实际网关的 HTML、时间线与显示设置脚本/样式和源码逐字节一致。保留 LAN 8787、原认证和登录会话、通知配置及关注聊天，所有外网连接关闭；未上传 GitHub 或公开发布。手机硬件效果由用户继续试用。

## 手机对话布局、输入区收起与外观设置（2026-10-02，本地试用）

- 手机对话详情隐藏品牌/语言顶栏，标题压缩为单行导航；完整标题、项目路径、运行设备和模型提供商移入可打开的聊天详情。模型、提醒和 Skill 仍保留在输入区工具栏。
- 工具栏新增手动收起/展开按钮，隐藏下方输入框、发送方式、发送/停止按钮和已选 Skill 标签；草稿与 Skill 选择保留，工具入口和待确认卡片继续可用。发送成功不自动收起；发送失败展开输入区显示错误。输入框随内容增高，上限 160px。
- 网页新增浅色/深色/跟随系统、预设及自定义强调色、正文 14–20px、代码 11–17px、三档阅读间距与恢复默认。设置按浏览器来源保存，调整即时生效；自定义颜色自动选择按钮文字颜色并调整链接文字对比度。
- Ego Browser 以同一隔离示例聊天、390×844 视口对照：旧消息区 521px，新版展开 639px，收起 735px，约占 61.7%、75.7%、87.1%；新版输入区从 152px 收起至 56px。实际网页截图保存在 `.tmp/mobile-refresh/`，使用示例对话，没有发送真实 Codex 消息。
- 浏览器验证草稿折叠保留、阅读位置保持、发送失败保留草稿、正常发送不自动折叠、折叠后的三个工具入口、聊天详情、待确认卡片、设置刷新保留、系统主题变化和恢复默认。320×568 的英文/大字号及列表、390×460 矮视口、1280×900 电脑布局均无页面横向溢出；矮视口发送按钮仍位于页面内。
- 52 项前端/桌面 Node 检查、会话打开回归和真实 HTTP 新增静态资源检查通过；HTML ID 唯一，脚本与样式均有对应路由，Git diff 空白检查通过。
- 经用户确认，已重建本地 macOS arm64 App 与内置网关，验证完整性签名后备份、替换并重启。新实例通过真实 HTTP 提供与源码逐字节一致的页面、脚本及样式，包括新增的 `presentation.js` 和 `presentation.css`；LAN 8787、原登录会话、认证、通知配置和关注聊天保持不变，外网连接全部关闭。未登录会话/账户接口返回 401，旧隧道 Host 返回 403，局域网认证状态接口返回 200。
- 本轮未推送 GitHub 或公开发布；未重新打开原生控制窗口，手机硬件与真实软键盘效果等待用户试用。

## Windows 更新目录占用修复（2026-10-02，源码已同步，尚未发布）

- beta.7 与已发布的 1.0.0 启动独立更新器时没有指定工作目录。隔离测试从安装目录启动旧方式的更新器，Windows 实际返回 `WinError 32`，阻止旧安装目录移到 `previous`。原打包测试从仓库目录启动，未覆盖此条件。
- 修复提交 `e0bed28` 让更新器从安装目录的父目录启动；该目录同时位于安装与事务目录之外，避免后续 App/网关继承会被替换或清理的目录。真实主进程安装交接测试在修复前失败、修复后通过。
- [桌面构建与测试](https://github.com/try2love/codex-mobile-bridge/actions/runs/37006940725) 的 Windows、Intel Mac 和 Apple Silicon Mac 全部通过。Windows 更新器 14 项检查通过；实际打包程序依次复现旧方式的目录占用、完成正常升级、完成故障回滚，三个场景均恢复网关并逐字节保留四份配置。两种 Mac 的升级与回滚检查通过。
- [跨平台 Python 矩阵](https://github.com/try2love/codex-mobile-bridge/actions/runs/37006940792) 全部通过。本地额外通过 49 项前端/桌面检查、13 项更新器检查（1 项 Windows 专用检查跳过）及 10 项 Python 更新事务检查。
- 证据来自隔离测试和 GitHub 原生 runner，未直接检查用户 Windows 电脑上的占用进程。修复未更新 v1.0.0 标签或公开安装包；受影响的旧客户端使用自身更新器，首次升级可停止网关并退出后用目标版本的 Setup.exe 覆盖安装，详见更新文档。

## v1.0.0 正式发布（2026-10-02）

- 版本号与 lockfile 统一为 `1.0.0`，发布说明、双语 README 和产品页明确提供 Intel Mac x64 DMG、Apple Silicon arm64 DMG、Windows x64 Setup.exe；三种架构保留 ZIP 更新包。
- 本地完整 Python 测试共 181 项：177 通过，4 项 Windows 专用检查跳过；前端/桌面 Node 49 项及更新器 Node 12 项通过。核对三个安装包入口、版本一致性及 Git diff 空白检查通过。
- [版本标签测试](https://github.com/try2love/codex-mobile-bridge/actions/runs/37004590211) 的 Windows/Ubuntu Python 3.9、3.13 与 macOS Python 3.13 矩阵全部通过；[正式发布流程](https://github.com/try2love/codex-mobile-bridge/actions/runs/37004590655) 的 Intel Mac x64、Apple Silicon arm64、Windows x64 构建及打包程序检查全部通过，包含 Mac DMG/ZIP 安装、实际 App 启动、通知、登录设备、扫码和升级/失败恢复。
- [v1.0.0](https://github.com/try2love/codex-mobile-bridge/releases/tag/v1.0.0) 已作为最新正式版公开发布，来源提交 `6e0c2191e73c09fda6d531883a49e4f6da72df73`。8 个附件齐全；6 个安装/更新包的 GitHub SHA-256 与公开校验文件一致，三个平台的更新清单均通过既有公钥验签，文件名、大小与哈希匹配。两份 README 和官网同步了三类安装包入口。
- 远端平台验证来自 GitHub 原生 runner，未重新在用户的 Intel Mac、Windows 或实体手机上复验；真实重置卡消费仍只做模拟路径检查。Mac 为 ad-hoc 签名且未获 Apple 公证，Windows 无证书签名。本次公开发布未替换本地试用安装或更改其局域网配置。

## 手机首屏账户加载与 API 状态（2026-10-02，本地试用）

- 旧界面在首次读取期间没有状态提示，读取失败后隐藏入口并等待一分钟轮询；故障注入复现了这一恢复缺口。真实账号一次只读检查耗时约 2.8 秒且成功，旧日志未记录手机当时的账户响应，无法确认那次操作究竟遇到延迟还是失败。
- 首屏立即显示登录状态读取提示，官方账号成功后自动显示额度入口；失败后分别在 2 秒、4 秒后自动重试，持续失败显示状态暂不可用。退出清除重试和旧结果，重新登录不再被旧的未完成请求阻塞。自动重试仅用于读取，不用于消费重置卡。
- 后端返回明确的官方账号、API、未登录或未知类型；API Key、自定义提供商和 profile 覆盖仍禁止读取官方额度与使用重置卡。手机端以不可点击的普通文字显示“API 接入”，未登录和读取失败有独立提示，支持中英文。
- 49 项 Node 前端/桌面检查、34 项 Python 账户/HTTP 检查通过。内置浏览器加载真实前端和隔离接口，验证延迟响应、首次 409 后自动恢复、API 普通文本、未登录及 320px 英文布局；测试未点击聊天列表刷新，未操作真实聊天或消耗重置卡。
- 已重新构建并签名检查 arm64 App，备份替换本地安装并重启 LAN 8787 服务；安装版页面资源与源码一致，真实官方账户只读查询成功。五个登录/连接/通知相关配置文件逐字节保持一致，外网连接关闭。按用户要求继续保持锁屏，桌面控制窗口未重开；未推送或公开发布。

## 手机顶部栏与滚动空间（2026-10-02，本地试用）

- 图标、名称与语言选择合并为全局顶部栏；移除重复品牌栏及预留空白。刷新移至聊天标题行，归档与显示方式同排，账户入口并入底栏；页面按剩余视口分配列表和聊天高度，手机输入框默认两行。
- 内置浏览器使用隔离的静态聊天样例检查实际 HTML/CSS：390×844 下列表滚动区从 446.7px（52.9%）增至 604.5px（71.6%），消息区从 506.5px 增至 520.7px。列表翻页后 scrollTop 为 584.5px，页面本身保持 0，底栏仍位于视口底部。
- 检查 320×568 的中英文列表、消息和登录页，以及 1100×760 桌面布局；无页面横向溢出，较长登录页可独立滚动。原有元素 ID 全部保留且无重复，13 项账户/通知界面回归通过。未模拟真实手机软键盘、浏览器地址栏与设备安全区，也未操作真实聊天。
- 重建并签名检查 arm64 beta.8 App，备份后替换本地安装并重启 LAN 8787 网关。实际 HTTP 返回的 HTML、CSS 与源码逐字节一致；认证、已有登录、通知及关注配置文件保持逐字节不变，Cloudflare 和其他外网连接均关闭。Mac 锁屏阻止重新打开桌面控制窗口；网关独立运行，手机页面可使用。本轮未推送或公开发布。

## 官方账号功能本地安装与局域网切换（2026-10-02）

- 重新构建 arm64 内置网关与 beta.8 App，核对打包后的账户界面、样式和私有 IPC 与源码一致，通过完整性签名检查后替换 `.local/apps/Codex Mobile Bridge.app`。旧 App 与原配置保存在 `.tmp/account-install/`，本轮未发布版本。
- 停止旧网关及其 Cloudflare 进程，停用所有外网连接并清空额外 HTTPS 源，以原端口 8787 启动局域网服务。账号密码、已有登录、通知配置与关注聊天保持一致；局域网访问正常，未登录的账户/聊天接口返回 401，旧外网 Host 返回 403。
- 新安装包的私有账户接口成功读取真实官方账号额度与重置卡，未消费卡片。App 进程已启动；安装后的原生窗口复查遇到 Mac 锁屏，未继续操作。此前源码版实际窗口验证仍见下节。

## 官方账号额度与重置卡（2026-10-02，源码验证）

- 电脑控制面板与手机网页共用账户面板；使用桌面内置运行时和同一 Codex 数据目录读取账号、有效配置及额度。仅官方 ChatGPT 登录且使用原生提供商时显示；API Key、第三方提供商、配置 profile 覆盖和未登录状态隐藏。
- 15 项账号后端测试、44 项桌面/通知/账号 Node 测试、50 项会话及 HTTP 回归测试通过。覆盖额度缺失、多额度窗口、重置卡详情缺失、权限关闭、账号切换、过期卡片、并发重复请求、结果不确定后的持久化重试，以及登录/CSRF/同源保护。
- 在隔离目录和临时回环端口运行实际 Electron 控制面板与 390px 手机视口，成功只读查询当前官方账号的额度和重置卡；截图检查无横向溢出。桌面重置授权关闭时按钮禁用，测试网关已停止。
- 消费路径使用模拟 RPC 验证，未消耗真实重置卡、修改登录或开启桌面授权。当前运行的安装版未替换；此项尚未重新打包、推送或公开发布。Windows 与 Intel 安装包未重新验收此功能。

## beta.8：Intel Mac 与双架构 DMG（2026-10-02，本地候选版）

- 分别构建 macOS arm64 和 x64 的完整 Electron App 与内置 Python 网关，生成对应的 DMG/ZIP。DMG 包含 Applications 快捷方式；两个 DMG 均实际只读挂载、复制 App 并卸载映像，再验证安装副本。
- 四个分发包均通过架构元数据、Electron/网关二进制架构、完整性签名和内置运行时 HTTPS 检查；将 arm64 App 作为 x64 检查时按预期拒绝。签名仍为 ad-hoc，没有 Developer ID 或 Apple 公证。
- Apple Silicon 本机运行 arm64，已有 Rosetta 运行 x64。两端实际 App 界面、内置 worker、登录持久化、登录撤销、IP 规则和模拟 Bark/ntfy 通知均通过；两端真实升级成功及人为制造的安装失败回滚均通过，配置文件保持逐字节一致。未操作真实聊天或发送手机通知。
- 36 项桌面/通知 Node 测试、12 项更新器 Node 测试通过。新增签名清单回归覆盖 Mac arm64、Mac x64、Windows x64 各自选择正确 ZIP，并拒绝缺少 Intel ZIP 的不完整发布。发布校验文件包含 DMG。
- Desktop builds 已配置 `macos-15`（arm64）、`macos-15-intel`（x64）和 Windows x64 三个目标，各自上传独立产物；修正验证脚本中写死的 arm64 路径。本轮尚未运行远端 CI，也未在原生 Intel 硬件或 Windows 上重测；Rosetta 结果不等同于原生 Intel 实机验证。尚未推送或发布 beta.8，公开下载仍为 beta.7。

## beta.7：GitHub 更新查询修复（2026-10-02，已发布）

- 对真实 GitHub Releases API 复现旧更新器 HTTP 415，响应明确指出版本列表不接受 `application/octet-stream`。原请求仍有 58 次配额，排除限流。
- 版本列表改用 `application/vnd.github+json`，下载资产仍使用二进制请求头；新增请求格式回归，Node 更新器 11 项通过。真实 API 已返回 HTTP 200；使用 App 相同的 Electron 网络传输及签名校验，分别按 Mac arm64 / Windows x64 平台识别到公开 beta.6。命令行 Node 直连 GitHub 下载域名曾超时，不能与 App 的系统代理传输结果混用。
- beta.5 / beta.6 的旧客户端需手动安装一次修正版。beta.6 安装包及功能验证仍有效；已发布标签和资产保持不变。
- [beta.7 签名发布流程](https://github.com/try2love/codex-mobile-bridge/actions/runs/36972301731) 的 Mac / Windows 构建及全部打包检查通过。公开资产完整，双平台清单签名与校验文件一致；修正版通过实际 Electron 传输读取并识别 beta.7。

## beta.6：手机通知、登录有效期与设备管理（2026-10-02，已发布）

- macOS 与 Windows 共用 Bark / ntfy 独立通知通道；每个关注聊天可选择成功完成提醒，默认关闭。真实 iPhone 已确认收到 Bark 测试通知；自动检查只发送到隔离本机服务。
- 新增可配置登录有效期、持久登录记录、电脑端登录设备列表、撤销登录和 IP 白/黑名单。记录代表浏览器登录，不使用硬件 MAC；IP 封禁影响共用该地址的设备。有限时长不随访问延长，0 无服务端到期时间；浏览器清理 Cookie、退出和域名变更仍需重新登录。
- Python 共 165 项：161 通过，4 项 Windows 专用检查在 Mac 跳过。桌面/手机 Node 36 项通过，更新器 Node 10 项通过。覆盖到期边界、重启保持、认证配置变更失效、撤销持久化、IP 优先级、伪造转发头拒绝和本机管理通道。
- PyInstaller 打包运行时已通过隔离端到端检查：登录、重启、撤销、封禁后重新登录拒绝、规则恢复、白名单、修改有效期失效；Bark / ntfy 的真实 HTTP 请求格式、密钥隐藏和独立错误处理通过。未发送模型请求或操作真实聊天。
- macOS 候选 App 的完整性签名、实际界面启动、设备规则保存及无横向溢出检查通过。
- [Python CI](https://github.com/try2love/codex-mobile-bridge/actions/runs/36970735722) 的 Windows/Ubuntu Python 3.9、3.13 和 macOS 3.13 矩阵全部通过；[Desktop builds](https://github.com/try2love/codex-mobile-bridge/actions/runs/36970735741) 的 Mac 与 Windows 均通过。Windows 检查真实打包 App 的登录有效期保存、设备页 IP 规则保存和双语布局；两个平台都运行打包通知、持久登录、封禁后登录拒绝及更新/恢复检查。
- [签名发布流程](https://github.com/try2love/codex-mobile-bridge/actions/runs/36971300975) 对提交 `cd39fa2098031d0be62ff95441fa30e8f5c1e7da` 再次完成双平台构建和检查，于 2026-10-02 发布 [v0.2.0-beta.6](https://github.com/try2love/codex-mobile-bridge/releases/tag/v0.2.0-beta.6)：macOS arm64 ZIP、Windows x64 安装 EXE / ZIP、SHA256SUMS 和签名更新清单齐全。
- Windows 证据来自 GitHub Windows runner 与真实打包程序，未在用户 Windows 电脑或真实手机上重新做端到端交互。新增设备规则测试使用隔离数据，未改变用户正在运行的网关设置。

## 点击自动连接与缺失 WAL 读取修复（2026-10-02，未发布）

- 01:00–01:02 的网关异常为 SQLite `unable to open database file`；macOS 系统日志精确记录该进程无法打开缺失的 `state_5.sqlite-wal`。现存 WAL/SHM 的创建时间为 01:02:13。仅一个候选会话数据库，未发现选错数据库的证据。
- 在本机 SQLite 3.43.2 的隔离、已 checkpoint 数据库上，删除无连接使用的测试 WAL/SHM 后，只读查询稳定重现相同异常；写连接建立辅助文件后恢复。真实数据库未做删除、checkpoint 或修复操作。新建聊天与 WAL 重建时间相符，未查明最初由哪个进程清理了 WAL。
- WAL 缺失时读取经过文件身份、大小、mtime/ctime 和 WAL 不存在检查的私有副本；并发变化则放弃副本。已有 WAL 时仍从原只读连接读取，验证后续提交可见；错误提示可重试，本地读取失败不会阻断其他主机列表。
- 打开手机会话同时发起渐进历史读取和带登录/CSRF 校验的原生 owner 激活。首次读取暂时失败会自动重试；切换会话取消旧请求并忽略迟到错误。轮询和通知监听继续只订阅，不独立激活聊天。
- Python 全量 121 项中 117 项通过、4 项平台跳过；随后新增的列表故障隔离和 HTTP 错误提示两项定向检查通过。5 项数据库测试含原文件不变、最新 WAL 提交可见和复制中并发写入拒绝。Node 桌面 22 项通过。
- 实际浏览器通过原渐进读取 18 项、双语 11 项、新自动连接 8 项检查；390px 手机视口无横向溢出并检查截图。实际打包运行时也用隔离数据库通过缺失 WAL 场景，原主文件哈希不变且未创建源 WAL/SHM。
- 本地 App 已重建、签名检查、备份替换并重启网关，四个配置文件哈希、LAN 8787 端口和两个通知关注保持一致。已安装网页实测点击既有联调聊天后自动连接，约 1.1 秒显示首批 20 条历史，没有发送模型请求、授权回应或通知。
- 本次未发布或推送 GitHub；Windows 实机与真实手机硬件未复验。临时 Cloudflare 地址随重启变化，以本机 App 当前显示为准。

## 本地冷会话读取与按需连接修复（2026-10-02，未发布）

- 初始版、桌面封装前版本与当前源码在同一 Codex App 环境中均重现冷会话 owner / 快照等待失败；不能据此将问题归因于 App 打包。当前适配环境为 Codex App `26.928.31416`、运行时 `0.159.2`。
- 阅读只发后台订阅，首次短等待后继续接受延迟快照。写操作和显式“连接以继续”才启用桌面深链接兜底；连接失败不产生提交记录或模型请求。新增冷 owner、延迟快照、读操作不导航、既有 owner 不导航、显式激活、SSH provider 继承、失败不发送、重连登录/CSRF 和分页历史保留回归。
- Python 共 116 项，112 项通过、4 项平台相关跳过；Node 桌面 22 项通过。JavaScript 语法、Git diff 空白检查及 Mac 打包完整性签名通过。
- 实际手机网页经隔离本机网关读取未加载的本机及 SSH 历史；点击“连接以继续”，本机联调聊天约 4.1 秒恢复快照和待回应卡片，已有 SSH 聊天约 7.6 秒连接成功。没有发送真实模型请求、授权回应或通知。390px 宽度检查无横向溢出。
- 本机长聊天的桌面分页快照只有最近 10 轮；修复后仍可显示保存的 45 轮，原生 patch 状态未被历史合并改写。完整快照仍覆盖展示层，以保留回退/删除语义。
- 一条旧测试聊天的桌面日志明确报 `Model provider ... not found`，该聊天自身无法 resume。没有更改其 provider；此类桌面配置错误仍需恢复原配置，不能视为自动连接成功。
- 本地 App 和内置网关已重建安装，保留四个配置文件的 SHA-256、两个通知关注和原 LAN 端口；实际 LAN 首页认证接口返回 200、未登录会话接口返回 401。打包网关登录后读取本机历史约 0.02 秒、SSH 历史约 0.72 秒（本机网络抽样，不代表手机端端到端耗时）。本轮 Mac 锁屏，原生控制面板未做新的视觉验收；Windows 实机、手机硬件和公网访问未重测。未推送 GitHub。

## 发布包 HTTPS 根证书修复（2026-10-01）

- 从 GitHub 下载的 beta.3 使用 Python 3.13 / OpenSSL 3，默认 CA 路径指向构建机的 Python 安装目录，用户机器上不存在；包内也没有根证书。隔离目录调用原包的 `check-entry`，稳定重现 `CERTIFICATE_VERIFY_FAILED`；仅为同一子进程指定有效 CA 文件即可通过，确认了根因。
- 打包依赖固定 `certifi==2026.7.22`，明确收集 Mozilla 根证书和许可证。二维码预检查、固定入口检测和 ntfy 复用有证书及主机名校验的 TLS context；保留系统及显式 CA 配置。源码运行仍仅依赖标准库。
- 新增真实回环 TLS 测试：模拟冻结运行时且默认 CA 不可用时，验证可信证书通过、错误域名及未知 CA 拒绝、缺失打包证书拒绝、ntfy 使用同一信任来源。108 项 Python 检查中 104 项通过、4 项平台相关跳过；22 项 Node 检查通过。
- 新增 `scripts/verify-https.py`：在隔离目录通过实际打包可执行程序检查公网 TLS、未知 CA 拒绝、自定义 CA 和域名匹配；不生成登录凭据或发送通知。旧下载包在公网 TLS 步骤失败，本地修复运行时通过；Mac ZIP 解压验证及 Windows 打包验证均加入此检查，避免只依赖构建机证书。
- 本机修复 ZIP 的完整性签名及包内 HTTPS 检查通过。用实际运行时对当前 Cloudflare 入口生成短期扫码凭据并立即撤销；原生 App 展开后能显示二维码和倒计时，随后收起撤销。更换桌面控制端前后四个配置文件的 SHA-256、网关 PID、8787 端口、连接地址及两个通知关注保持一致。没有发送真实通知或代替用户完成手机扫码。
- 修复提交 `e2a97d3` 的 [跨平台 Python 检查](https://github.com/try2love/codex-mobile-bridge/actions/runs/36884346124)和 [Mac / Windows 桌面构建](https://github.com/try2love/codex-mobile-bridge/actions/runs/36884346072)均通过，包含两端真实打包运行时的 HTTPS 检查。另下载 GitHub CI 生成的 Mac 包（Python 3.13），在本机重验签名、证书隔离场景及当前 Cloudflare 扫码生成，均通过，测试凭据已撤销。Windows 结论来自 CI，未在实体 Windows 电脑测试。

## Cloudflare 首次配置与一键安装（2026-10-01）

- 桌面新增中英文教程、官方入口、一键安装、已有程序检测、缺失依赖跳转、自动填写路径与未保存提示；临时隧道连接状态独立于网关状态，隧道日志进入运行日志。
- 安装请求仅来自本机桌面 IPC。下载限定 Cloudflare 官方 GitHub 发布及其 HTTPS 资产域名，逐跳检查，不发送账户 Cookie；使用 Release SHA-256 验证，校验通过后才执行版本检测。安装在网关数据目录，不覆盖既有不同程序、不修改系统 PATH 或安装系统服务。
- Mac 实测通过 Electron 网络栈下载官方 `cloudflared 2026.9.3` arm64 包，核对官方摘要并运行 `--version`；未启动公网隧道，测试文件保存在隔离目录。
- 105 项 Python 测试中 101 项通过、4 项平台相关跳过；22 项 Node 测试通过，含校验失败不执行、拒绝非官方跳转、只读取归档常规程序文件、保留已有程序和配置、安装后保留表单草稿。
- 实际 Electron 窗口验证入口、自动填路径、小红点、其他配置草稿保留、中英文切换及 820px 窗口无横向溢出。Windows 下载文件名和安装流程有模拟覆盖，真实 Windows 官方下载及手机公网访问未在本轮实测。

## macOS 下载包签名修复（2026-10-01）

- 用户下载的 `v0.2.0-beta.1` Mac ZIP 与 GitHub Release SHA-256 完全一致，ZIP 内部 CRC 全部通过；重新解压后 `codesign --verify --deep --strict` 和 `spctl --assess` 均报告 `code has no resources but signature indicates they must be present`。确认是发布包签名问题，不是下载传输损坏。
- 原构建显式设置 `mac.identity: null`，跳过最终包签名；改为 `"-"` 生成 ad-hoc 完整性签名。它不提供 Developer ID 身份信任或 Apple 公证，浏览器下载后的首次打开仍可能需要用户手动允许。
- 新增 `scripts/verify-macos.py`，对实际 ZIP 重新解压并检查包、嵌套代码和内置运行时。旧 Release 稳定失败，本地 `beta.2` 构建通过。
- 新增 `scripts/smoke-macos.cjs`，实际启动打包 App，验证渲染器与内置 worker 初始化、隔离数据目录、Node 隔离以及网关保持停止。本地检查通过；没有连接真实聊天、启动正式网关或发送通知。两个检查均加入 macOS CI。
- 18 项 Node 桌面测试通过。新版包包含统一的手机与编程符号图标；README、英文说明与介绍页增加首次打开步骤。Windows 安装和运行的既有验证继续由 Windows CI 执行。

## 可折叠扫码登录与预发布版（2026-10-01）

- 在整合分支实现每个入口独立的可折叠扫码区域：展开生成、刷新替换、收起撤销、5 分钟过期、单次使用、源绑定、重启失效；手动密码登录与 12 小时网页登录保持原规则。签发仅由本机控制通道提供。
- Mac 本地 103 项 Python 检查中 99 项通过、4 项平台相关跳过；18 项 Node 检查通过。包含并发扫码仅一次成功、错误源拒绝、重放/过期/撤销、HTTPS Cookie、私有控制文件清理、固定入口实例核对及真实 PNG 解码。
- `npm run test:pairing` 在隔离网关与实际 Chromium 390px 手机页面验证自动登录、清除 URL 片段、同页重新扫码、重复扫码拒绝、密码回退、收起撤销、双语与轮询保留展开状态、无横向溢出。没有发送真实模型请求或 ntfy 通知。
- 手机相机硬件、iOS Safari、手机蜂窝网络和用户自有固定域名/NAS 的扫码路径未实测；浏览器自动测试不等同于这些环境验收。版本为未签名预发布构建。

## Mac / Windows 整合基线（2026-10-01）

- `integration/desktop-cross-platform` 基于 Windows 分支 `d293fe1`；该提交已包含桌面/手机分支 `339324b`，通过 Git 祖先关系确认两边改动完整纳入，无需再做有冲突的内容合并。保留 Windows 托盘、NSIS 安装包、ZIP、语言记忆及手机和 Mac 的并行连接功能。
- 在 Mac 上重新运行整合代码：96 项 Python 检查中 92 项通过、4 项平台相关检查跳过，17 项 Node 桌面测试通过；Mac App 本地构建完成，内置运行时使用隔离数据目录和端口完成启动、双语网页资源检查及停止。
- Windows 原分支同一代码基线的 [跨平台 Python 检查](https://github.com/try2love/codex-mobile-bridge/actions/runs/36856184998)和 [Mac / Windows 桌面构建](https://github.com/try2love/codex-mobile-bridge/actions/runs/36856185018)均已在 GitHub 成功。Windows 工作流包含实际打包 App 的启停、托盘恢复及手机双语检查；不等同于安装、升级、卸载或真实公网链路验收。
- 本轮只整合代码和构建入口，当前在用的网关配置与局域网端口未修改。这是整合基线时的状态；后续扫码登录与发布验收见本文顶部。

## Windows 同步最新桌面分支（2026-10-01）

- 将远程 `feature/desktop-ntfy` 从 `b00b503` 到 `339324b` 的四次提交合入 `codex/windows-desktop-app`：手机新建聊天、固定域名部署向导、并行连接、桌面/手机共用双语及最新日志优先显示。保留 Windows 托盘、安装包、ZIP 与旧语言偏好。
- Windows 新建聊天辅助运行时使用隐藏控制台，系统 `codex://` 链接通过已注册处理程序打开；合成运行时与模拟 URL handler 检查通过，没有为测试创建真实聊天或发送模型请求。
- Python：96 项中 94 项通过、2 项跳过（符号链接权限、POSIX 网卡枚举）。桌面 Node：17 项通过。手机 `runI18nTests()` 在实际 Chromium 页面执行 11 项检查通过，包括消息草稿、问题答案与已提交状态保留，切换语言不发送请求；仅用 Node 加载该文件不算执行浏览器测试。
- 重新构建 PyInstaller 内置网关、Windows NSIS 与 ZIP。实际打包 App 在中文/空格的隔离数据目录中验证三种连接项展示、保存与停用、服务器和 NAS 配置及 ZIP 生成、仅回环地址启停、未登录保护、手机本地资源、双语切换、重启语言记忆及托盘恢复。测试启动服务前停用所有合成外网连接，不连接示例 SSH 或 NAS 地址。
- 五个英文页面在 820×640 检查无横向溢出，首页、网络和通知截图已人工查看。语言入口统一到右上角，桌面和手机语言独立保存，共用远程翻译表，Windows 仅另保留托盘专属文案。
- 测试使用隔离目录，未迁移或启动用户原部署。真实外网、SSH 回程、NAS 反代、手机蜂窝网络、新建真实聊天、安装/升级/卸载尚未实测。构建未签名；本分支未推送，不能据本机结果声称远程 CI 已通过。

## Windows 桌面 App（2026-10-01）

- 新增桌面简体中文/英文切换与偏好持久化。14 项 Node 测试通过；实际打包 App 验证中英往返切换保留未保存主题、状态与按钮翻译、完整退出重启后恢复英文，原启停与托盘流程仍通过。五个英文页面以 820×640 CSS 像素检查无横向溢出并留存本机测试截图；运行日志保留原文。此项不代表手机网页已双语化。

- 分支 `codex/windows-desktop-app` 基于远程 `feature/desktop-ntfy` 的 `b00b503`；在独立工作目录开发，未替换原命令行部署或修改原聊天数据。
- 环境：Windows 10 build 19045 x64、Node.js 24、Electron 44.5.1、electron-builder 26.15.3、CPython 3.9.13、PyInstaller 6.20.0。
- 已本机构建 NSIS 当前用户安装包 `Codex-Mobile-Bridge-0.2.0-Windows-x64-Setup.exe` 和完整 ZIP 解压版。未使用 Windows 签名证书；安装、升级和卸载流程尚未实测。Windows 11、ARM64 和本分支 Mac 实机未验证。
- `npm run test:windows-app` 对实际 `win-unpacked` App 验证通过：中文与空格数据路径、从 PATH 移除 Python/Node 后使用内置运行时、渲染器无法访问 Node require、一键启停、运行时锁定网络字段、未登录聊天接口 401、页面及 Markdown/公式资源 200、通知配置保存且保持关闭。
- 同一检查使用 Windows 原生关闭消息验证收起到托盘后网关仍在线，第二次启动恢复原窗口，再从窗口正常停止网关。连接、通知及运行配置页面已截图检查，无横向溢出。测试使用隔离目录与端口，结束后停止测试网关并退出测试 App。
- 自动化启动 GUI 不能使用 `windowsHide:true`，否则 Windows 不暴露可关闭的主窗口；后台网关仍使用隐藏控制台。隐藏窗口时 Chromium 调试端口可能暂停，不作为网关存活信号；恢复后复用原调试连接验证窗口保留。
- `npm run test:desktop`：11 项通过，新增托盘 URL 优先级、重复操作保护、停止失败不退出、仅退出控制器及资源清理检查。Python 全量回归：70 项中 68 项通过、2 项跳过（符号链接权限、POSIX 网卡枚举）。一次复测曾出现认证测试的 WinError 10054；单项及完整复测均通过，未定位为稳定可复现问题。
- 本次没有向真实聊天发送测试任务或发布 ntfy 消息，也未重新验收真实手机、公网 HTTPS 或 SSH 链路。原 Windows 命令行外网验证见下方历史记录，不能替代本版 App 的真实外网验收。
- Windows 打包工作流已加入实际 App 冒烟检查；本分支尚未推送，不能据本机通过声称远程 CI 已通过。
## 并行连接与中英文界面（2026-10-01）

- 连接配置改为独立条目；支持局域网、一个临时 Cloudflare 入口及多个固定服务器 / NAS 入口同时启用。旧单入口配置读取时迁移，保存前不改写原文件。额外 HTTPS 地址补充用途、适用条件和自动允许列表说明。
- Mac 完整 Python 回归 95 项：92 项通过，3 项 Windows 专属测试跳过；9 项 Node 桌面检查通过。新增覆盖多入口保存/停用、端口冲突、旧配置迁移、允许源管理、日志倒序及多行堆栈、两个 SSH 转发与临时隧道同时运行、隧道等待不阻塞服务、关闭与进程创建竞争时清理。
- 真实 Electron 渲染器连接隔离 Python worker，验证三个连接条目保存、ZIP 导出、检测前置条件、未保存红点、双向语言切换及 820 像素窗口无横向溢出。截图检查了中英文网络页和英文通知教程；没有连接真实 SSH 服务器或发送通知。
- 手机浏览器 390×844 检查英文登录、聊天列表、审批卡片、消息输入、Markdown 和公式。11 项双语回归通过，覆盖草稿、选择项、自定义回答、自由回答及正文保留，已提交的审批在切换语言后保持禁用，语言切换不发送网络请求。英文模式下 18 项渐进加载回归通过。浏览器检查脚本为 `tests/browser/i18n.browser.js` 和 `tests/browser/timeline.browser.js`，使用合成聊天，不代表手机硬件实测。
- 中英文 README、架构说明及导出 ZIP 的英文部署说明已补齐。日志按来源展示，各来源内最新记录在上方，错误堆栈内部顺序保留；原始日志和聊天内容不翻译。
- Mac App 已完成本地打包；包内桌面语言与连接配置资源存在，独立端口的打包网关可提供手机页面和语言资源。此轮自动检查时 Mac 锁屏，未完成安装后原生窗口目视复核。真实服务器/NAS 的公网并行链路及 Windows 新界面仍需相应环境验收。

## 固定入口配置向导（2026-10-01，本地验证）

- 新增自有服务器 SSH 回程、NAS / Docker 入口表单；生成含实际配置的 ZIP 和部署 Agent 文本，固定源自动管理，通知可自动选择固定 URL。原局域网端口不会自动变化。
- 90 项 Python 回归中 87 项通过，3 项 Windows 专属测试跳过；9 项 Node 桌面测试通过。新增覆盖配置迁移、源管理、运行中禁止换入口、输入拒绝、通知地址优先级、SSH 状态/退避与停止、固定入口实例核对。
- 用独立数据目录运行真实 Electron 渲染器与 Python worker：保存服务器与 NAS 配置、未保存红点、导出 ZIP、未启动时拒绝检测均通过；1100 像素窗口截图已检查，820 像素最小宽度无横向溢出。未向真实服务器发出 SSH 连接、未发送通知。
- Mac App 已打包并安装到原位置；网关在原 8787 端口恢复运行，局域网 `/api/auth` 为 200 并包含新实例标识。`config.json`、`desktop.json`、`notifications.json`、`notification-watches.json` 的前后 SHA-256 相同，保留 2 个关注聊天。安装后的原生窗口确认新连接方式选择器、账号密码模式及原端口。
- 生成的两种 Compose 文件通过 `docker compose config -q`。当前没有真实服务器/NAS/域名配置，Docker daemon 未运行，未执行 Caddy/Nginx 容器、证书签发或手机蜂窝网络端到端验收。SSH 转发只做了模拟测试；Windows 新向导尚待实机验证。


## NAS 入口与新建聊天（2026-10-01）

- 新建聊天与 NAS 文档已推送 `feature/desktop-ntfy`，提交 `d7cb302`；GitHub Python 检查及 Mac/Windows 打包已通过，未合并主分支。
- 已发布的上一批通知教程、未保存红点与启动状态修复为 `b00b503`，GitHub Python 测试及 Mac/Windows 桌面构建均通过。用户确认手机收到 ntfy 通知，点击可进入对应聊天。
- Mac 79 项 Python 回归中 76 项通过、3 项 Windows 专属检查跳过；7 项 Node 桌面回归通过。新增覆盖登录/CSRF、只接受已保存项目、创建去重及重启后恢复、结果未知不重发、桌面打开失败保留 ID、远端主机与参数隔离、空聊天创建辅助进程不调用模型回合。
- 用户授权的 Mac 本机空聊天创建后，在原 App 打开并经真实 IPC 确认为 `connected=true`、`idle`、0 轮消息；provider 沿用本机配置。首次持久化探测留下的不可恢复空记录已通过 App 归档，修正后验证通过。未试发模型任务。
- 390×844 手机视口检查新建弹窗、本机/SSH 项目选择、失败提示、重试复用请求 ID、成功自动打开聊天；无横向溢出。浏览器交互使用独立模拟服务器，真实空聊天接管另行验证。
- Docker Compose 配置通过本机 `docker compose config`；HTTP 回归验证公网 Host/Origin、Secure Cookie 及未配置 Host 拒绝。当前 Docker daemon 未运行，没有运行 Nginx 容器，也没有 NAS、公网域名或手机蜂窝网络实测；教程交付不等于用户 NAS 已部署。
- 本地 Mac App 已更新；使用原配置重启后仍在 8787 提供服务，账号密码、网络设置、ntfy 配置及 2 个关注聊天的配置文件哈希保持一致。生产地址新页面与项目接口验证通过：未登录项目接口 401，登录后可读取 20 个项目（其中 5 个 SSH 项目）。未更改公网入口。
- Windows 新建和真实 SSH 新建未做实机验证；空聊天持久化及深链接接管仍依赖实际 Codex App/运行时版本。

## 桌面 App 与 ntfy 实验验证（2026-10-01）

- 通知页新增首次接入步骤、随机主题生成、测试提示词及故障排查；未保存状态用侧栏和保存栏红点提示。Mac 原生窗口使用独立临时配置验证了修改、跨页保留、保存成功清除、失败保留、改回原值清除，并检查教程排版。自动验证未向公共主题发送测试通知；用户随后确认真实手机成功收到 ntfy 通知，点击后可直接打开对应聊天。该实收反馈未指定手机系统，不代表 iOS 与 Android 均已逐一实测。
- 修复启动提示条停留在“正在启动网关”的问题：提示随就绪、停止、端口占用及启动超时更新，且不覆盖较新的保存结果。7 项 Node 检查通过；Mac 独立端口启动后，原生窗口确认提示自动变为“网关已启动，正在运行”，跨页一致。
- 独立 `feature/desktop-ntfy` 分支；正式局域网服务未被实验测试替换，仍在原 8787 端口运行。
- macOS 本地 70 项 Python 检查中 67 项通过、3 项 Windows 专属检查跳过；3 项 Node 控制器检查通过。
- 新增检查覆盖原配置与密码保留、Token 不返回界面、运行期间网络配置锁定、参数独立传递、重复启动复用、通知认证与 CSRF、无网页访问时持续关注、请求去重与重启去重、合并、失败重试、已处理请求不再重试、异步提问和本机 HTTP 推送格式。
- 真实 Electron 窗口在独立测试目录/端口完成：启动网关、配置保存、网络字段锁定、切换通知页面、停止网关、窗口截图检查。渲染页面无法访问 Node require。
- Mac arm64 `.app` 已构建；包内 Python 网关执行文件在源码目录之外作为独立进程完成配置读取、启动、重复启动复用、通知能力识别和协作停止。
- ntfy 默认关闭。用户尚未配置接收端；推送验证只使用本机模拟 HTTP 服务，没有向公共 ntfy 主题发送真实工作信息。不能据此声称 iPhone/Android 锁屏实收通过。
- Windows portable 与 Mac ZIP 均已构建并上传到 [Desktop prototype Actions](https://github.com/try2love/codex-mobile-bridge/actions/runs/36817237101)，对应代码提交 `de58b19`；[跨平台 Python 检查](https://github.com/try2love/codex-mobile-bridge/actions/runs/36817236968)也已通过。Windows 桌面 GUI 仍需实机验收。
- 当前 App 未进行 Developer ID/Windows 证书签名及 Mac 公证，作为实验构建交付。桌面模型认证、原 App 数据库与执行 owner 未被修改。
- 打包命令显式关闭自动发布，不需要 Release Token。长轮询测试等待请求线程完成清理，延迟清理的定向复现通过；POSIX 配置读取优先枚举网卡，避免主机名 DNS 阻塞，已覆盖回归测试。


## 渐进加载验证（2026-10-01）

- 默认首批 20 条、后台补足 100 条；距顶部 10 条预取更早 100 条。页面按条数与约 192 KiB 消息体预算分页，日志正文按 16000 字符分段读取。
- 后端使用游标与增量投影；原会话状态与执行路径不变。电脑端首次冷读仍需读取原始 rollout/桌面快照，分页优化的是手机传输与渲染，并未改变桌面存储格式。
- macOS：54 项 Python 测试中 51 项通过，3 项 Windows 专属测试跳过。新增检查覆盖分页连续性、追加消息、流式覆盖、正文完整读取、游标失效/跨会话隔离、认证及真实模拟 IPC 元数据。
- 浏览器：18 项渐进加载交互检查通过，包括首屏/后台补齐、并发去重、上翻锚点、阅读历史时的新消息提示、切换取消、旧响应丢弃、失败重试、历史末尾与按需正文。既有 12 项 Markdown、11 项公式检查仍通过。
- 390×844 浏览器实测长聊天及公式聊天；公式会话显示 9 处公式，其中 2 处为展示公式，页面无横向溢出。该检查使用桌面浏览器的手机尺寸，不能替代实际手机硬件验收。
- 原局域网 `http://10.21.229.139:8787/` 保持不变，原账号密码配置哈希未变。重启后验证登录、首批 20 条、再读 80 条及唯一性；新进程约 6 秒就绪。
- 新临时 HTTPS 入口经实际网络请求验证登录、分页与已连接状态。一次温缓存读取：20 条压缩约 3.2 KB / 0.55 秒，追加 80 条约 9.2 KB / 0.64 秒；内容和网络变化会影响结果。
- 本次未向真实工作聊天发送测试任务或改动模型、授权策略。Windows 渐进界面实机与真实手机蜂窝网络尚未验证；发送/授权沿用现有路径，并通过已有 IPC 回归。


验证环境：macOS、Python 3.9，桌面内置 Codex 运行时 `0.158.0-alpha.2.1`。以下为首次开源版本的验证范围；其他 App 版本需要重新验证。

本文件只记录结果与边界，不包含真实聊天 ID、私人路径、主机别名、账号凭据或聊天截图。

## 真实环境验证

| 检查 | 结果 |
| --- | --- |
| App 原生会话读取 | 收到 owner 快照及订阅后的实时 patches |
| 同会话发送 | 专用测试聊天收到网页消息，并返回预期标记 |
| 自定义 provider | 沿用已有 provider；不把模型认证复制到手机 |
| 手机问题卡片 | 回答成功进入同一 App 聊天，助手返回预期结果 |
| 模型切换 | 临时更换测试聊天的模型与推理强度，两次设置均由快照确认，随后恢复原值 |
| Skill | 手机选择已安装 Skill，App 收到原生 Skill 附件并返回预期结果 |
| SSH 历史与实时同步 | 现有远端聊天返回正确主机、工作目录、模型、provider 和历史；同一 owner 的完整历史请求成功 |
| 本地/SSH 目录 | 分别读取对应主机的模型与已安装 Skill |
| 列表交互 | 最近交互排序、项目聚合、展开/收起和主机标签经过浏览器验证 |
| HTTPS 隧道 | 真实公网入口未登录访问聊天返回 401；登录成功，Cookie 带 Secure；SSH 快照和长轮询返回正确结果 |
| 手机尺寸界面 | 390×844 CSS 像素下检查聊天、模型设置、Skill 和项目列表，截图经人工查看 |

没有为验证而修改真实工作聊天的 provider、权限策略或原始数据库。模型与 Skill 写操作仅在专用测试聊天进行。

## 自动测试

在仓库根目录执行：

```sh
python3 -B -m unittest discover -s tests -v
```

当前包含 **42 项测试**。它们使用合成会话、模拟原生 IPC 和临时本机 HTTP 服务，不调用真实模型，也不读取使用者的聊天。Windows 使用真实本机命名管道作为模拟桌面服务；macOS/Linux 使用 Unix socket。Windows 可运行 `python -B -m unittest discover -s tests -v`。

覆盖：

- 同一会话路由、provider 继承、重复消息去重及未知结果不重放。
- 增量 revision 失配恢复、历史规范化和数组 patch。
- 队列撤回与空闲时调度。
- 命令审批、过期请求拒绝、用户问题及 App 异步问题格式。
- 模型设置、Skill 原生输入及非法路径标识拒绝。
- SSH hostId 与帧版本、模型和审批目标、跨主机快照隔离。
- 项目归属、最近交互排序、跨主机合并分页与不可达主机提示。
- 登录/退出、未登录拒绝、CSRF、Host/Origin 校验、显式免密。
- HTTPS Cookie、长轮询及文件路径范围。
- 不提供任意 RPC 或私有配置下载接口。
- 旧版/来源为空的 App 聊天可见，子代理及 CLI 来源仍被排除。
- 自由输入问题的 `options: null` 能显示并向同一 owner 提交回复。
- owner 响应延迟时先显示历史，并避免重复后台连接；只读超时不宣称已提交操作。
- 非 UTF-8 重定向环境中的中文帮助、启动日志和正常停止；HTTP 启动不依赖反向 DNS。

## 2026-09-30 问题回归

- 对照 App 会话元数据确认旧来源过滤导致聊天缺失；项目中两条缺失聊天恢复可见，另有来源为空的旧桌面记录也纳入兼容。
- 将真实历史中的自由输入问题恢复到未回答状态，重现 `NoneType` 遍历异常；使用同结构的合成 IPC 卡片覆盖修复及回复路径。
- 未加载的本地/SSH 聊天原先分别等待约 7 秒/8.7 秒才返回历史。修复后的本机 HTTP 抽样中，两条本地聊天的历史返回约 0.01–0.16 秒，另一条 SSH 聊天约 0.76 秒。该数据衡量历史可读时间，不代表冷聊天已获得实时执行 owner，也不保证公网或其他环境的相同延迟。

## 验证边界

### Markdown、公式与大响应修复（2026-10-01）

- macOS 本地回归：45 项 Python 测试中 42 项通过，3 项 Windows 专属测试跳过。
- 浏览器检查：12 项 Markdown 和 11 项公式检查通过，覆盖代码保持原样、危险 HTML/TeX、文件链接、流式片段、表格与公式在窄屏内滚动。
- 390px 浏览器实测真实聊天：最后一条回复中的 9 处公式正确显示，本机提供的字体全部成功加载。
- 真实临时 HTTPS 入口：修复前约 6 MB 聊天响应被截断；启用 gzip 后传输约 1.63 MB，本次完整读取约 3.6 秒。该结果不保证其他网络的相同延迟。
- 浏览器样例位于 `tests/browser/markdown.browser.js` 和 `tests/browser/math.browser.js`，可在已加载网关页面的开发者控制台运行；这些前端检查未接入 GitHub Actions。

### Windows 适配验证（2026-09-30）

环境：Windows 10 build 19045、CPython/Anaconda 3.9.13、Codex App `26.928.1915.0`、桌面内置运行时 `0.159.0`。

实机只读检查：

- 连接 `\\.\pipe\codex-ipc`，完成原生 `initialize` 握手。
- 读取原桌面会话数据库，并通过 owner 订阅取得已连接的真实会话快照。
- 自动发现桌面运行时，读取模型目录与已安装 Skill 目录。
- 验证 Windows 启动入口能在 `py` 未配置解释器时回退到 PATH 中的 `python`。
- 独立后台实例通过 HTTP 验证：首页 200、未登录会话接口 401、账号密码登录 200、登录后列表可读且原桌面会话快照为已连接。
- 使用官方 `cloudflared 2026.9.3` Windows amd64 程序（SHA-256 与发布摘要一致），以 `--lan --tunnel` 建立 HTTP/2 临时 HTTPS 入口。通过公网域名验证：首页 200、密码登录及 Secure Cookie、未登录会话接口 401、登录后的会话列表与原桌面快照、长轮询接口 200。局域网 IP 的认证状态接口也返回 200。

本机完整测试结果：`Ran 40 tests`，`OK (skipped=1)`，即 39 项通过、1 项因缺少符号链接权限跳过。另通过前端 JavaScript 语法检查与 Git diff 空白检查。测试期间曾出现一次本机 HTTP 连接中止（WinError 10053），单项及完整复测均通过，尚未稳定复现。

自动测试增加：大尺寸 Unicode IPC 帧、重连、取消阻塞读取、缺失端点、Windows 路径大小写与最长前缀匹配、远端路径大小写隔离、UTF-8 历史与配置、带中文/空格的目录、真实子进程启动/未登录 401/正常停止、旧实例停止令牌拒绝、批处理入口及解释器回退。

Windows 不允许当前用户创建符号链接时，仅符号链接逃逸测试跳过；普通目录外文件拒绝测试仍执行。CI 已配置 Windows、macOS、Linux，其中 Windows/Linux 覆盖 Python 3.9 与 3.13；上述 Windows 实机验收未包含其他平台，当前 CI 结果见 [GitHub Actions](https://github.com/try2love/codex-mobile-bridge/actions/workflows/tests.yml)。

未向真实工作聊天发送测试消息或更改模型、权限；发送、审批、补充与队列使用命名管道模拟服务验证。Windows 真实 SSH 及手机硬件/蜂窝网络访问尚未实测；外网 HTTPS 检查由本机访问公网域名完成，不能代替手机网络验收。macOS 的既有验证记录不等同于这些 Windows 链路已通过。

### 其他边界

- 真实 SSH 工作聊天没有用于试发任务或人为制造人工审批；相应发送与授权路由使用模拟 IPC 验证。
- 真实命令/文件/临时权限审批未通过更改 auto-review 策略来强制触发；不能把模拟通过等同于所有真实审批类型都已验证。
- 停止、运行中补充和队列调度有自动测试；未为每种组合增加真实模型请求。
- 未穷举真实手机硬件、蜂窝网络、官方账号登录及所有自定义 provider。
- 一个实测环境的代理路径曾关闭隧道域名 TLS 连接，而直连及另一台主机正常；网络路径可能影响入口可达性。
- 尚不支持云聊天、SSH 文件下载及部分特殊请求。冷聊天的历史阅读不切换桌面；实际操作时可按需通过原 App 加载，但原 App 自身配置错误仍会阻止恢复。

## 2026-10-02：App 内更新（beta.5 发布前验证）

- Node：桌面和更新器共 34 项通过，包括版本顺序、签名篡改/错误密钥、平台不匹配、损坏/截断下载、来源限制、重复安装、草稿过滤、失败重试及未保存配置阻止安装。
- Python：全量 133 项，129 通过、4 个既有环境条件跳过；新增更新器 10 项覆盖解压路径/链接、真实目录替换、父进程未退出、网关实例变化、应用/网关启动失败的恢复与停止状态保持。
- macOS arm64：构建实际 ad-hoc 签名 App/ZIP。在 `.tmp/update-smoke-*` 隔离目录通过打包 App、复制的内置运行时与临时端口执行正常安装及人为破坏新版可执行文件后的回滚。两条链路均恢复网关，`config.json`、`desktop.json`、`notifications.json`、`notification-watches.json` 字节保持不变；更新页面无横向溢出，已查看截图。
- 集成测试的 Release 网络响应使用内存中的测试签名清单；安装包是实际构建 ZIP。测试验证真实替换/重启事务，未发布或下载 GitHub 上的正式新版本，不代表远程发布链路已经启用。
- 发布签名脚本已用本地受保护私钥及 App 内公钥验证两个平台清单；两个工作流 YAML 可解析。私钥未提交；发布前经授权加密保存为仓库 Actions Secret。
- Windows x64 与 macOS arm64 的打包 App 均通过 GitHub Actions 的真实升级、失败回滚和配置保留测试。运行使用合成网关数据，不向真实 Codex 聊天发送消息。

### 跨平台发布门槛

- [桌面构建与升级回滚验收](https://github.com/try2love/codex-mobile-bridge/actions/runs/36906401249)：Mac 和 Windows 均通过，包括桌面 Node 测试、更新签名/下载测试、PyInstaller/Electron 打包、真实 App 启动、HTTPS 信任验证、二维码检查、更新和回滚。
- [Python 回归检查](https://github.com/try2love/codex-mobile-bridge/actions/runs/36906401361)：Windows/Linux Python 3.9 与 3.13、macOS Python 3.13 均通过。
- 发布前修复了 Windows ZIP 路径规范化导致的测试差异，并拒绝原始路径中被 ZIP 读取器改写的名称；构建元数据显式使用 UTF-8，避免 Windows 默认编码读取中文 package.json 失败。

### 已发布的 beta.5

- [签名发布工作流](https://github.com/try2love/codex-mobile-bridge/actions/runs/36907311316) 已通过：校验版本与签名身份、重建两个平台并重复验收、生成清单、上传草稿后发布。
- [v0.2.0-beta.5 Release](https://github.com/try2love/codex-mobile-bridge/releases/tag/v0.2.0-beta.5) 为公开预发布版，含 macOS arm64 ZIP、Windows x64 Setup/ZIP、`bridge-update.json` 和 `SHA256SUMS.txt`。
- 从 Release 下载更新清单及校验文件，以 App 内置公钥验签成功。两个平台的签名版本、文件名、长度和 SHA-256，与 GitHub 对三个已上传安装包计算的摘要及校验文件一致。此核对使用 GitHub 资产摘要，没有在本机重新下载全部大文件；最终安装包启动和升级/回滚验收已由该发布工作流完成。

## 2026-10-02：网页开启计划与目标模式

- Python 全量 198 项，194 通过、4 项既有环境条件跳过；新增模式测试 16 项覆盖原 owner/SSH 路由、模型和推理强度继承、排队模式、计划执行/修改、过期请求拒绝、幂等重试、原生目标确认及未确认状态。目标确认记录持久化后，桌面清除已完成目标也不会重新显示旧的待确认请求；最后一次修改后重跑 16 项模式测试通过。
- Node 模式、通知和账号入口定向测试 14 项通过。完整桌面套件 57 项中 56 通过，二维码测试因本工作区未安装 `qrcode` 依赖而无法运行；未将该套件记为全通过。
- 浏览器合成交互 16 项通过，覆盖工作模式入参、SSH 主机路由、失败保留草稿、重试标识、计划执行/修改、重复点击及中英文状态。390×844 视口检查模式入口、计划卡片和目标状态；这不是手机硬件或蜂窝网络验收。
- 经用户明确授权，仅在已有“Codex 手机网关联调”聊天进行固定标记测试。原生计划模式完成后，网页显示计划卡片；点击执行后切回 `default`，清除待确认卡片并回复 `MOBILE_PLAN_MODE_OK`。
- 同一测试聊天从网页选择目标模式后，原生目标状态记录确认为 `complete`，objective 与提交内容一致，回复 `MOBILE_GOAL_MODE_OK`。网页显示“目标已完成”，Token 用量 1213。测试仅允许原生目标管理工具，不请求文件操作或外部访问。
- 真实测试环境为 macOS、Codex 桌面 26.928.31416（12553），沿用原会话 `gpt-6-sol` / `openai`。目标开启通过原聊天请求原生 `create_goal`，没有使用第二个 agent 或直接修改桌面数据。工具不可用时只显示未确认，不将消息送达当作目标启动成功。
- 真实发送使用独立 loopback 预览网关。未向真实 SSH 工作聊天发送任务，未修改正式网关配置、安装包或发布版本；目标暂停、恢复和预算管理未新增网页专用控件。

### 本地安装验收

- 用户随后授权本地安装。复用已有锁定版本的构建依赖后，完整桌面 Node 测试 57 项全部通过，前述 `qrcode` 缺失已解决。
- 重新构建 macOS arm64 网关和 App，检查本地签名并安装到原 `.local/apps/Codex Mobile Bridge.app`，旧包保留在忽略提交的 `.tmp/modes/` 下。没有公开发布。
- 原 8787 网关已停止并从新安装包恢复，实例标识已变化；局域网访问成功，新版 `index.html`、`app.js`、`modes.js`、`i18n.js`、`presentation.css` 的 HTTP 响应与源码逐字节一致，未登录聊天接口仍返回 401。桌面控制面板已启动。
- `config.json`、`desktop.json`、`notifications.json`、`notification-watches.json` 安装前后 SHA-256 一致。安装过程未新增模型测试消息。

## 2026-10-03：发送栏紧凑布局

- 工作模式下拉框移至发送方式与发送按钮之间，移除独立模式行；模式说明保留为悬停提示和无障碍描述。
- 320/390 像素、中英文、空闲/运行中共 8 种布局均保持同一行、顺序正确且无横向溢出；已查看手机尺寸截图。模式与显示定向测试 8 项通过。
- 重新打包并安装到原本地 App，8787 网关恢复运行；新版静态资源响应与源码一致，四份配置摘要保持不变。未发送模型测试消息或公开发布。

### 目标栏隐藏与长模型名

- 目标栏支持隐藏，并由发送键旁的“目标进度”恢复；窄屏使用目标图标。浏览器会按聊天、主机与具体目标保存当前标签页的隐藏状态，刷新和状态更新保持隐藏，新目标默认显示。隐藏与恢复不调用后端、不改变目标状态。
- 模型按钮将名称与推理强度分开，名称超长省略、推理强度保持完整。悬停可查看完整文本，原模型设置面板新增完整模型 ID，可换行阅读。
- 完整桌面 Node 测试 59 项通过，浏览器合成交互 22 项通过。320/390/900 像素、中英文、空闲/运行中共 12 种布局检查通过；另验证真实整页刷新保持隐藏、新目标默认显示，以及模型面板完整 ID。已查看目标栏、恢复按钮、窄屏长模型和完整 ID 面板截图。
- macOS arm64 新包完成签名检查并替换原本地安装，原 8787 网关和桌面面板已恢复；静态资源响应与源码一致，登录、网络、通知和关注配置摘要保持不变。未新增真实模型请求或公开发布。

### 桌面管理会话通知监控

- 桌面“手机通知 → 已关注聊天”显示会话标题、设备、目录和 ID，支持即时切换完成通知、删除监控；新增入口仍仅在手机端。运行中的修改通过现有私有本机控制通道交给同一通知管理器；停止状态可修改保存的监控，不连接或激活远程聊天。
- Python 通知、桌面、监控管理、配对与认证定向测试 58 项通过，完整桌面 Node 测试 64 项通过。覆盖按主机区分同 ID 会话、不能新增监控、离线管理、实时完成基线、取消失败重试、删除与扫描并发、过期刷新、重复点击、失败回退及切换数据目录。
- 独立数据目录中的真实 Electron 窗口通过私有 IPC 验证标题读取、开关落盘、只删除所选设备的监控、会话 SQLite 文件保持不变、保留未保存的设置草稿与空列表提示。中英文在 1100/820 像素窗口均无横向溢出，已查看截图。未向真实聊天发送模型请求或测试手机推送。
- 已构建并安装 macOS arm64 App，旧包留存于 `.tmp/watch-management/`。新包内 8 个桌面源文件与源码一致；原 8787 网关及桌面控制面板恢复运行。登录、运行及通知配置摘要保持不变，原有 5 条监控的会话、主机和完成通知开关保持不变；标题与目录允许正常补充缓存。局域网 `/api/auth` 可访问，未登录会话接口仍返回 401。

### 多附件上传与会话运行标识

- 网页发送方式左边增加附件入口，支持多选、移除、失败重试、逐聊天草稿；每条最多 10 个、单个 20 MiB、总计 100 MiB。普通文件以原始路径交给原会话，PNG/JPEG/GIF/WebP 走原生 `localImage` 输入。远端附件使用已有 SSH 别名落到远端私有目录；保留原 owner、主机及模型设置。
- 列表以绿点表示运行中，蓝点表示正常完成未查看，橙点表示失败/停止，已知运行中但断连时为灰点。打开聊天清除完成标识；刷新保留，首次历史不批量标记未读；显示设置可关闭。只被动订阅列表已发现会话，不自动导航桌面，也不为列表加载完整历史。修复订阅重试间隔推迟进入聊天后历史加载的问题，覆盖已连接与冷会话两种情况。
- Python 定向 103 项通过，完整桌面 Node 71 项通过。覆盖二进制上传认证/CSRF、文件大小与路径约束、按主机/会话隔离、同 ID 上传重试、send/queue/steer、目标原文保留、发送结果未知时不重放、状态变更、离线、未读基线和进入聊天后历史加载。远端上传使用模拟 SSH 验证脚本和路径路由。
- 独立网关中的真实浏览器通过原始 HTTP 上传两个文件；发送失败保留正文与附件，同一提交 ID 重试成功后清空草稿。验证两台模拟主机草稿隔离、单独移除、绿点转蓝、整页刷新、开关保存及进入聊天清除。禁用 `crypto.randomUUID` 后仍能上传，复用支持普通 HTTP 页面的现有 `getRandomValues` UUID 实现（[MDN](https://developer.mozilla.org/en-US/docs/Web/API/Crypto/getRandomValues)）。
- 320/390/900 像素、中英文、空闲/运行中共 12 种布局均无横向溢出，底部控件中心对齐，包含隐藏目标后的恢复按钮。已查看附件、列表状态、320 像素英文运行中和显示设置截图。临时记录位于 `.tmp/uploads-activity/`。
- 本轮未发送真实模型请求、手机推送或真实 SSH 文件上传；原生协议由隔离 IPC fixture 验证，模型实际读取附件、真实手机文件选择器和 Windows 实机仍待用户试用。上传副本保留在网关/远端数据目录，当前不自动清理。
- 已构建、签名检查并安装 macOS arm64 本地 App；旧包备份在 `.tmp/uploads-activity/previous-app-20261003-015127.app`。原端口 8787 恢复，新运行时 PID 37240、桌面面板 PID 37257。8 个网页资源与源码一致，登录/运行/通知配置摘要以及 5 条监控的主机、会话和完成开关保持不变。局域网接口可访问，未登录会话接口仍为 401；工具返回后独立检查进程与接口仍正常。已关闭隔离测试浏览器和预览服务，未提交或公开发布。

### 官方登录 Fast 模式

- 模型面板根据聊天所在主机的官方登录、模型 serviceTiers、工作区限制显示 Fast 开关。保存前刷新能力；开启使用模型提供的 wire ID，关闭明确发送 `default`。未操作开关时省略速度字段，保留原有速度档位。
- 设置通过原 owner 的 `thread-follower-update-thread-settings` 写入下一轮设置，保留账号、provider、工作目录及权限；网页读取真实 `latestThreadSettings.serviceTier`，并接收桌面状态变化。没有额外模型任务或全局配置写入。
- Python 定向回归 100 项、完整桌面 Node 测试 75 项通过。覆盖登录与服务提供商限制、模型与工作区限制、旧运行时降级、显式标准速度、未操作时保留 Ultrafast、远端路由、HTTP 类型校验、原生拒绝和状态确认。
- 本机真实运行时只读查询得到 8 个模型及 Fast 能力；当前官方登录可用，wire ID 为 `priority`。浏览器使用隔离的本地/远端 IPC fixture，验证开启、关闭、整页刷新回读、桌面外部改动同步、保存失败保留选择、权限收回、远端账号隔离、运行中下一轮设置、重复提交及切换聊天竞态。
- 320/390/900 像素中英文共 6 种布局无横向溢出；已查看 390 像素中文和 320 像素中英文截图。测试证据位于 `.tmp/fast-mode/`。
- 未改变真实聊天的 Fast 设置，未运行真实付费模型任务；实际速度与额度消耗、真实 SSH Fast 请求及 Windows 实机未验证。
- macOS arm64 本地包构建和签名检查通过，已原位安装；旧包备份 `.tmp/fast-mode/previous-app-20261003-021529.app`。原 8787 网关 PID 57374、面板 PID 57404，局域网可访问；9 份网页资源和远端注入用 catalog.py 与源码一致。配置摘要、5 条监控保持，未登录会话接口返回 401；工具返回后独立存活检查通过。隔离浏览器和预览已关闭，未提交或公开发布。


## PR #8 本地修订验收（2026-10-04，未发布）

- 隔离 fixture 覆盖连续两次暂停/恢复、同名重建后关闭、未知写入不重放、sent 重启恢复、暂停撤销排队启动、原生读取失败不派发、修改后保持暂停与保留预算、陈旧网页操作拒绝及语言切换重试。
- 附件覆盖纯桌面图片预览标识/路径移除，以及读取时上传目录符号链接逃逸的拒绝。
- 当前安装的桌面 Codex 运行时使用独立 CODEX_HOME 验证 get/set/clear、修改 objective、状态和预算；未发送模型 turn，未操作现有聊天。
- 真正的桌面 owner 持续执行、手机操作、provider/审批归属和跨平台安装验收仍须人工确认；不能将隔离测试等同于完整实机验收。此修订仅本地测试，未推送或发布。

本轮验证：Python 全套 375 项通过（其中 4 项平台条件跳过），最后补充的 Goal/HTTP/RPC 定向 21 项通过；桌面/前端 124 项通过。合成网页验证了手机尺寸下暂停、编辑保存、连续恢复与关闭。macOS arm64 临时 App 已构建，签名完整性、包内网页源码一致性及独立目录 snapshot 已验证；窗口自动化读取超时，真实聊天联动交由用户验收。


### PR8 用户验收反馈优化（2026-10-04，本地待验收）

- 完整 Python 回归 383 项，379 通过、4 项平台相关跳过；随后追加冷会话 Goal 暂停测试，13 项 Goal 生命周期回归通过；保存历史与快速 owner 快照并发的 2 项回归通过。Node 桌面/网页测试 127 项通过，包含计划意见不能被执行按钮忽略、最近排序与独立通知选择。
- 合成 2,000 轮约 40.5 MB 的 rollout：全量读取和 timeline 投影约 128 ms；近期 20 轮约 4.6 ms，缓存读取约 0.9 ms。注入 500 ms 历史等待的 Goal 暂停夹具，从约 512 ms 降至 0.6 ms，且原生状态确认通过。该结果不代表真实网络、SSH 或旧聊天的端到端时延。
- ego-browser 在 390×844 检查真实网页资源与隔离 HTTP/假桌面 IPC：v1.3 首页分组和归档复选框；三个发送方式和三个工作模式；主页快捷入口隐藏后仍可从设置打开；全局及单会话通知保存；计划意见使执行按钮禁用、修改按钮突出，并按修改路径发送；旧会话立即排到最近列表顶部。手机截图无横向溢出。
- 临时测试 App 与其 18788 网关已停止；正式 8787 网关保持运行。新 arm64 临时包仅供下一轮验收，不推送、不合并、不替换正式安装。
- 未向真实模型会话发送任务或向 PushPlus/Bark/ntfy 发送通知。真实 Goal 调度联动、真实旧会话体感、远端 SSH 与手机通知实收仍待用户验收。


## Local connection setup preview — 2026-10-05

Local implementation based on v1.3.3, not published. New configurations enable address notifications; saved opt-outs remain unchanged. Desktop builds include a locked, SHA-256-verified cloudflared binary for each target architecture. New profiles support SSH host/user/port, password/private-key/agent authentication, host-key confirmation, Ubuntu/Debian Caddy deployment, and remotely managed Cloudflare tunnels. Existing OpenSSH aliases remain supported.

Validation:
- Python suite: 417 tests run, 4 skipped; later affected-path regression: 54 tests passed.
- Desktop suite: 131 tests passed.
- Loopback Paramiko server: unknown-host rejection before password authentication, explicit trust, changed-key rejection before authentication, encrypted private-key authentication, actual bytes over loopback reverse forwarding, and shutdown.
- Native-vault adapter: isolated mock checks for credential separation, errors without plaintext fallback, and secrets excluded from ordinary configuration. The user's real system credential store was not modified.
- Named-tunnel runner: token absent from command arguments/status files, passed only in the child environment; provider output is not persisted. No real Cloudflare account or tunnel was used.
- Real source and packaged Electron windows: clean-data defaults, bundled executable/version detection, SSH fields, fixed-domain form, Chinese/English rendering, private IPC, and isolated gateway start/stop. Screenshots inspected under `.tmp/`.
- Final affected-path checks after export/vault adjustments: 41 Python tests and 44 desktop tests passed. Packaged Paramiko/cryptography completed an actual loopback SSH host-key exchange before authentication.
- Apple Silicon package: native executable architecture, deep ad-hoc signature integrity, cloudflared execution, bundled HTTPS roots and rejection of untrusted certificates. No notarization claim.

One-click deployment is implemented, with shell syntax checking and local tests of configuration guards/result semantics. It has not been exercised against a real Ubuntu/Debian server or a live DNS/certificate authority deployment. Windows, Linux and Intel Mac build paths were updated but not executed in this local run. End-to-end phone access, OS credential-store permission prompts and actual fixed Cloudflare reconnection require user-environment validation. No GitHub push, release or existing-install replacement was performed.

## Local preview feedback fixes — 2026-10-06

- Reproduced the reported SSH-password error with an enabled Cloudflare profile whose default `sshAuth` was `password`. Startup now checks SSH passwords only for server profiles. Regressions cover Cloudflare alone, disabled/deleted SSH profiles, and saved-password SSH preflight followed by mixed-profile startup.
- Validation returns a field and connection ID over private IPC. The renderer switches tabs, opens enclosing details, scrolls and focuses the exact field. Short-lived results use a dismissible fixed toast with a 10-second progress bar; gateway status stays persistent. SSH preflight results remain in the relevant card alongside current tunnel status.
- Saved connection and notification credentials remain masked, with a reveal button. They are read through an authorized private IPC call, excluded from ordinary snapshots, and unchanged displayed secrets are not resubmitted to a new notification destination. Session-only credentials survive renderer reload and clear actions empty the fields. New gateway login passwords remain in the current renderer session; legacy one-way password hashes cannot be recovered after restart. The existing initial-login file remains readable when present.
- SSH key selection requests `showHiddenFiles` and defaults to the user's `.ssh` directory, per current Electron documentation. The native dialog options were verified through the real IPC handler with a stubbed dialog; no personal private key was read.
- Verification: 57 affected Python tests passed; 131 desktop tests passed; real source Electron workflow verified focus, progress duration, manual dismissal, expiry, masked/revealed credential retention, renderer reload, clear actions and Cloudflare-only launch. Loopback SSH authentication used a synthetic password with a mocked native vault and preflight command output; no real server configuration was changed.
- The rebuilt macOS arm64 preview passed actual packaged UI/IPC validation, retained-token and Cloudflare-only start/stop tests, bundled cloudflared version checks, architecture/signature checks and HTTPS trust checks. A no-op local connector was used for enabled-tunnel launch tests; these are not evidence of live Cloudflare connectivity.
- Final DMG: 165,393,840 bytes. Local artifact: `dist/local-preview/Codex-Mobile-Bridge-1.3.3-macOS-arm64.dmg`. No GitHub push, publication, installation replacement, DNS change or real native-vault write. Real Cloudflare/phone access and remote deployment remain unverified.

## Fixed-domain onboarding and runtime settings — 2026-10-06 (local)

- The user confirmed their Cloudflare fixed tunnel is now accessible. This is user-reported live acceptance of that route, not a new end-to-end network test performed in this change.
- Added a complete domain-to-phone guide in `docs/fixed-domain.md`, a six-step expandable App guide and a bilingual product-site Cloudflare route. The instructions cover registrar nameservers, Active status, the connector token, the local HTTP route, DNS creation and separate desktop/mobile-data verification.
- Clarified that ordinary SSH users can maintain a high-port loopback reverse tunnel; root/sudo is required only for the existing system-level HTTPS installation. No changes were made to existing servers, SSH accounts, DNS or active tunnels.
- Runtime settings now lead with startup/data controls and the bundled Cloudflare status. Custom paths, IPC overrides and installer/repair actions remain available in collapsed advanced sections. Removed the fixed-entry label that incorrectly implied every fixed domain needs server deployment.
- Validation: 44 existing desktop tests passed; real Electron UI with an isolated data directory checked collapsed/reachable repair controls, six guide steps and English translations. Chinese runtime/guide screenshots inspected. The local product page was checked in ego-browser: the new route switches correctly, all six steps render, English translation is complete, and there is no horizontal overflow at the tested desktop viewport. No real token or remote server was used for these UI checks.
- Built a separate macOS arm64 preview at `dist/domain-guide-preview/mac-arm64/Codex Mobile Bridge Preview.app`. Ad-hoc signature verification passed; packaged UI files match the updated source. An isolated packaged launch verified the guide, collapsed advanced controls and bundled cloudflared 2026.9.3 execution without starting a gateway. No GitHub push or website publication was performed.

## Local SSH setup with manual administrator steps (2026-10-06)

- Replaced automatic server installation with three stages: manual server preparation, SSH sign-in check, and connection plus fixed-entry verification. Removed sudo controls and the remote installation implementation; both desktop IPC and backend reject the former deployment action before opening an SSH connection.
- SSH inspection authenticates and resolves DNS locally without executing remote commands. Successful sign-in explicitly leaves forwarding permissions and HTTPS access unverified. Existing saved SSH settings remain usable; obsolete per-connection sudo settings are discarded when saved.
- Added `docs/server-ssh.md` and updated the App, product page, READMEs, and generated references. Server setup copy instructs the user to perform administrative commands manually; it no longer requests automated Agent deployment. Public examples use `try2love` and the explicitly illustrative domain.
- Validation: 47 Python tests passed for connection setup, desktop settings and fixed entries; 44 desktop Node tests passed. Isolated loopback SSH tests exercised authentication and real byte forwarding. Tests cover removed-action rejection, sign-in without remote commands, configuration migration and manual export instructions.
- Rebuilt the local macOS arm64 preview, verified its signature and packaged UI/source consistency, and launched it with isolated temporary data. Verified Chinese/English setup steps, absence of sudo/deploy controls, rejection by both packaged IPC and backend, and manual export text. Inspected the Chinese screenshot. No real server or public HTTPS deployment was tested in this change; the test App did not start a gateway.
- No GitHub push or publication was performed.

## Local login security and setup usability (2026-10-06)

- Web sign-in now defaults to a seven-day remembered login using an HttpOnly cookie, without storing the plaintext password. Unchecking it uses a browser-session cookie; the existing standard server lifetime and QR lifetime remain available. Remembered expiry is absolute and does not slide on refresh.
- Five consecutive failed passwords from the same canonical client IP cause a durable automatic block and revoke that IP's sessions. Counts survive restart; successful sign-in resets the count. Concurrent requests cannot hash more than five guesses before blocking. The web UI shows remaining attempts and blocked state; only private desktop device management can unblock/reset. Existing trusted-proxy address handling is retained and tested against direct header spoofing.
- Security alerts use the existing enabled phone channels, with a default-on independent switch, delivery deduplication and retry. Notification tests use mocked senders; no real phone notification was sent during this verification.
- Reproduced a saved disabled SSH profile's check button remaining disabled, with no pending edits or busy operation. Removed the enablement requirement for inspection in both renderer and backend, while keeping connection startup disabled. Added a clipboard-only, read-only server inspection prompt, including current non-secret settings and explicit no-sudo/no-mutation instructions.
- Fixed the missing exact PushPlus English translation and changed dismissible desktop feedback/progress to five seconds. Added the product-page Cloudflare walkthrough link and local deep-link handling; the online site remains unpublished.
- Tests: 97 targeted Python tests plus 29 existing HTTP/pairing regressions passed; 44 desktop Node tests passed. Real isolated desktop UI checks covered disabled-profile inspection, prompt copying (mocked clipboard), English PushPlus text, dismiss/expiry timing and the website target (mocked external opening).
- Real isolated mobile-page and desktop-window checks passed for remaining counts, blocked reload, desktop unblock, seven-day cookie, restart persistence, unchecked session cookie and narrow-screen overflow. Repeated against the packaged gateway runtime. Screenshots inspected for the blocked phone view and desktop unblock controls. No real Codex chat, remote server, DNS setting or production gateway was changed.
- Updated the local macOS arm64 preview; no commit, push, Release or website publication.


## Local v2 preview integration of PRs #15 and #16 — 2026-10-07

- Base: `29bb1c5` (`2.0.0-preview.1`), local branch `local/pr15-16-preview`. No version bump, commit, push, remote merge or publication.
- PR #15 by `qybgh`, source `f1e9aa298e18c3a63f7791e3b99f657ed66f7390`: adapted controller handoff and packaged UI regression. Only a matching helper-ready token permits immediate `app.exit(0)`; a pending snapshot no longer blocks exit. The unconditional two-second exit was omitted. Missing/malformed/wrong-token readiness, slow readiness and helper failures have controller tests. The packaged test increments preview versions correctly, uses project-local temporary files, and defaults to a local gateway; real Quick Tunnel testing is opt-in with `--quick-tunnel`.
- PR #16 by `702165405`, model discovery contribution from `5154bd2`: adopted `models/slug` responses and hidden-model filtering while preserving OpenAI `data/id` and array responses. Both formats produce the same public catalog. Web, Android and iOS share that gateway/catalog and web interface, so no native UI, mobile package, credential store, update source or notification behavior was changed.
- The independent Compose client and its background session polling were not imported. APK self-installation and credential storage changes remain deferred because they require a separate cross-platform design and device acceptance. This is selective local integration, not a claim that all of PR #16 is merged. Preserve the upstream author attribution when creating the eventual commits/PR.
- Before fixing, controller regressions reproduced stalled-snapshot and non-immediate-exit behavior; upstream `models/slug` tests failed. After fixing: updater suite 24 passed, one Windows-only skip; catalog suite 21 passed; native effective-config/loopback model discovery passed for both upstream formats without real credentials or inference.
- Real packaged macOS arm64 UI update handoff passed with the gateway stopped and with the local gateway running: install button -> helper ready -> old controller self-exit -> bundle replacement -> new version acknowledgement; gateway running state was restored. Synthetic candidate version: `2.0.0-preview.2`. No real Cloudflare tunnel was started.
- Java and Swift URL tests each passed 28 checks; both native release-selection suites passed. Shared UI/clipboard checks: 55 passed, one existing text-equality failure caused by clipboard-script indentation. Its test and both native sources are byte-identical to the base commit; all seven clipboard behavior checks passed. Android/iOS real-device interaction and Windows packaged handoff were not run locally.
- Manual-test package: `dist/pr15-16-preview/mac-arm64/Codex Mobile Bridge PR Preview.app`, with separate bundle identity and project-local data under `.tmp/pr15-16-integration/user-data`. Existing phone apps can connect to this gateway without reinstalling. Detailed build/test logs and selective-integration artifacts remain under `.tmp/pr15-16-integration/` and are not committed.
- Final manual-test bundle passed ad-hoc signature verification and packaged controller/model-parser source matching. The separate App was launched, its gateway reported running on port 8793, and the local health endpoint returned HTTP 200. Existing Android/iOS apps were not reinstalled; manual device acceptance remains pending.

## v2.0.0-preview.2 release preparation — 2026-10-07

- User accepted the targeted automated verification in place of manual regression and authorized publication. The integration commits credit qybgh and 702165405 with GitHub-linked co-author trailers; the release notes link both contributors and describe the partial scope of PR #16.
- Desktop, Android and iOS release identifiers are synchronized to 2.0.0-preview.2; Android and iOS build numbers advance from 20 to 21. Native client behavior is unchanged.
- Post-bump updater and native release-selection tests passed. Android APK signature verification and unsigned iOS Release compilation passed; final multi-platform builds and publication use the existing signed release workflow.
