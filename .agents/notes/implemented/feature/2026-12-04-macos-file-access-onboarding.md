# Agent Note: macOS 首次文件访问引导与独立 Test 验收

Status: implemented

## 问题

Issue #291 报告文件页或新建会话选目录时才触发 macOS 授权，远程操作容易停在宿主机等待。完整磁盘访问需要用户在系统设置中授权，Electron 没有可代替用户授予此权限的 API。

## 决策

打包的 macOS 应用在首次主动打开控制面板后显示一次原生引导，说明文件浏览和选择目录的用途，提供“打开系统设置”和“稍后”，并明确列出当前应用包的绝对路径。菜单栏图标保留“文件访问权限…”入口。引导可以跳过，不阻止网关启动，不扫描受保护目录来制造系统弹窗，不把引导标记解释为已获得授权。设置打开失败可重试。后台登录启动与更新交接不自动弹出引导；之后主动打开窗口仍可完成首次引导。

授权后的说明要求停止网关并退出后重开，以覆盖独立运行的网关进程。用户数据目录仅保存是否已显示引导，沿用中英文翻译；源码启动、Windows 和 Linux 不显示此 macOS 引导。

本轮本机 Review Test 使用独立产品显示名、包内 productName、bundle ID、Electron 用户数据、网关资料和 8799 端口。包内 name 保留已有 Test 更新能力边界，允许检查、浏览和下载，禁止用官方安装包自动覆盖 Test 身份。不同 productName 必须同时写入包内 metadata；仅修改构建器显示名仍会复用旧 Test 的 Electron 资料目录，首次成品检查已发现并纠正此问题。

## 备选方案

自动遍历文稿、桌面和下载目录可提前触发部分文件夹弹窗，但不能得到完整磁盘权限，也会在没有文件访问意图时探测私人目录，因此不采用。等待每次文件操作再提示最贴近当时用途，却保留 Issue #291 的远程阻塞，所以提供可跳过的首次引导与常驻入口。伪造“已授权”状态或修改 TCC 不属于应用可承担的授权流程。

## 影响与验证

新增四项引导测试覆盖首次跳过不重弹、显式重新打开、并发去重、设置打开失败可重试，以及非 macOS/开发环境不写标记。前端全量 2255 项，2254 通过、1 条件跳过。会话分组 30 项、独立运行时 6 项通过；旧适配器更新保护另行定向核验。

真实 arm64 打包与安装使用 `/Applications/Codex Mobile Bridge Review Test.app`，bundle ID 为 `io.github.try2love.codexmobilebridge.reviewtest`。已验证签名完整性、二维码依赖封装、首次原生引导可跳过、重开后不重复、8799 网关独立运行、官方更新元数据与版本目录可读取。Test 用户数据为 `~/Library/Application Support/Codex Mobile Bridge Review Test`，网关资料为本工作树 `.local/review-test-8799`；未迁移正式或既有 Test 资料。

安装后的网关通过真实 HTTP 会话接口将原会话及本次续接会话均显示为“想法”，包括原会话位于工作树的 cwd。真实冻结网关从保留副本运行时，隔离安装目录替换后仍由同一进程响应，依赖变化创建新的版本目录且保留旧版本。Test 更新预检通过；正式版仍从旧安装目录运行的 Codex 适配器正确阻断更新，没有退出或重启用户 Codex。

正式应用完整文件树摘要前后相同，正式网关 PID 保持 65697；UI 分支仍为 `47e43f3a695e2ef12fcd023995f9de3a82c43dae` 且工作区干净。独立 Test 为本地 ad-hoc 签名，未公证、未发布；自定义 bundle ID 不属于 ZCode 发布组件身份，未验收 ZCode 原生接入。未授予系统完整磁盘权限，未执行签名官方包到 Test 的完整安装事务；运行时目录替换验收不冒充原生 Codex 活动会话跨升级验收。

## 关联决定与来源

[桌面主题与 Test 下载管理](2026-11-22-desktop-controls-and-test-updates.md)部分重叠，保留 Test 禁止官方安装覆盖的约束。[更新权限归属](../bug-fix/2026-11-10-macos-update-accessibility-attribution.md)部分重叠，保留用户授权与进程归属；[本地签名](../process/2026-11-14-local-macos-signing.md)部分重叠，本验收包仅覆盖本轮 Codex 与网关，不声称拥有完整 ZCode 发布身份。其余命中的云登录、WSL、Linux daemon 和 CLI 记录与磁盘首次引导无关；未命中同范围未决提案。

依据 [Apple 文件访问说明](https://developer.apple.com/documentation/security/accessing-files-from-the-macos-app-sandbox#Request-full-disk-access-to-use-all-files-on-a-Mac)及 Apple Design 的 privacy/onboarding/alerts 指引：用户自行选择系统权限，首次引导可跳过且可以再次找到。构建配置、成品摘要及验收日志保存在工作树 `.tmp/`，不进入提交。
