# HarmonyOS 客户端

这是独立安装身份的鸿蒙客户端：扫码或输入完整网关地址，或登录云账号后选择已配对电脑，在 ArkWeb 中使用共享工作台。地址列表支持重命名，只保存规范地址，一次性配对片段不写入地址列表。返回电脑列表或查看离线记录会保留工作台 WebView；打开另一地址或重新配对前提示确认。

公网地址仅接受 HTTPS；HTTP 限本机回环、localhost 和私有 IPv4。支持网关根地址及精确 `/d/<32 位设备 ID>` 前缀，页面导航限制在所选 origin 与前缀内。证书错误取消加载。列表移除仅删除地址记录，不注销网关设备或清除 WebView Cookie。

## 原生界面

首页、电脑卡片、云服务与设置沿用 Android 的信息层级、图标与深浅色配色。构建时从 Android 资源生成鸿蒙图标、色板和共用文案；标题栏、按钮、表单和设置行统一使用 `PhoneUi`，聊天仍由共享 ArkWeb 工作台呈现。

电脑按最近一次成功连接排序，首页可隐藏未配对云设备，云管理页仍保留配对入口。在线状态和 Agent 未读数来自当前认证的只读摘要；刷新受前台生命周期、凭据和请求代际约束。重命名、管理、单设备移除分别提供直接入口；移除本机云配对不删除其他云账号、电脑端、聊天缓存或草稿。

聊天右上角菜单可返回电脑列表、打开账号与接入、通知收件箱、外观与显示、手机设置、刷新页面和切换底部 App 图标。进入原生设置不会重建聊天 WebView。

## 已接入的能力

- 共享手机布局、原生复制、语言、字号、主题与输入框配置保存；状态栏随页面颜色调整。网关可识别 App 版本、构建号、设备型号和系统版本。
- 原生系统文件选择上传；同网关附件、图片、工作区文件与诊断下载，显示进度和速率，完成后由用户选择保存位置。凭据请求不跟随重定向，不开放任意 URL 下载。
- 登录 Cookie 由 ArkWeb 管理。已核验的绑定令牌另存入仅设备解锁时可用的 Asset Store；恢复前访问原网关验证，主动退出清除该路线的备份。不会保存账号密码；跨地址复用只限通过同设备 challenge 证明的自部署信道。
- 加密 RDB 按电脑与登录身份隔离保存记录、正文块和附件，首屏按索引分页读取；完整历史传输使用原生二进制分块、哈希核验、断点复用及持久化任务。联网阅读和导入共用记录层，长内容不拼成整会话 JSON。自动预取限前台、无计费 Wi-Fi/以太网；蜂窝传输须由网页明确确认，确认绑定当前网络。
- “保存的离线记录”使用随 App 打包的完整只读页面，可看已保存正文、中间过程和附件，并可清除该电脑的本机记录。离线页禁止网络回退。已退出或过期账号查看前验证设备屏幕锁；被撤销或身份不明的记录须先用原账号重新连接。
- 云账号支持官方/自定义服务、扫码或粘贴配对码、电脑重命名、退出和移除；原生 Rust 云协议与 Android/iOS 共用。账号 JSON 通过 Asset Store 中的设备密钥加密保存，不向 ArkWeb 暴露管理接口。
- 云连接先打开本地页面；有匹配且有效的本机档案时先显示只读缓存，实时认证成功后进入在线状态。同一云电脑复用当前页面，通知目标在首次导航中携带；网络变化取消旧云连接并重建，云服务不参加自部署自动选线。
- 任务通知总开关可在登录前设置；已验证的直连电脑与已配对云电脑有独立来源开关。设置提供系统通知权限入口和 10 秒本地测试通知。前台接收器按稳定电脑与账号身份共用游标，首次连接及事件流重置不重放旧提醒，回到后台立即取消接收。
- 通知收件箱按电脑读取网关历史，关闭提醒仍可查看。清空需二次确认、当前身份与 CSRF 核验；只确认用户看到的游标范围。历史阅读不改变提醒游标，也不占用已投递通知的路由容量。通知点击验证保留的账号与电脑身份，不接受外部 Want 中的任意地址。
- DSH Mobile 支持添加完整链接、重命名、最近使用排序和移除。链接中的凭据只存 Asset Store，首页只显示 origin；独立无痕 ArkWeb 不注入网关原生接口、不共用网关 Cookie。允许同源导航，用户点击外链先确认再交给浏览器，证书错误拒绝加载。
- 离线缓存支持多电脑和原始提问日期范围清理。清理前确认，保留绑定、草稿和待发送内容，不删除其他电脑的记录。
- 独立 reviewtest 构建可复制有界云连接诊断，只记录阶段和耗时，不记录凭据与聊天正文。

- 自部署按已认证目录竞速，使用每地址派生凭据和 HMAC challenge 证明；优先可用局域网，LAN 失败可转公网，不自动在公网入口之间跳转。可切手动模式、禁用具体信道；切换保留当前聊天页面和草稿，云服务不参与。
- 普通附件支持暂停、显式继续和进程重启后恢复已验证分块。Range/强 ETag/长度及原账号核验通过才续传；文件变动须重新下载。后台自动暂停，单任务最多 1 GiB，完成后由系统文件选择器保存。旧网关不支持 Range 时支持完整流式下载，中断不能无条件续接。
- 首页和手机设置可检查应用更新，沿用稳定/预览版本边界；用户选择后交给应用市场系统升级弹框。该接口以当前应用身份匹配更新，不指向正式包；需要对应签名和应用市场分发配置。未签名 HAP 不能直接更新安装，也不使用 Android 的 GitHub APK/网关代下载接口。

Huawei 后台推送与 UU 远控原生入口仍未对齐；实验 bundle 不与 Android/iOS 的本机数据库互导。DSH Mobile 原生页面不提供网关专用下载和离线归档接口。

Release 中的未签名 HAP 和源码 ZIP 的使用方式见[签名与安装说明](INSTALL.md)。

## 构建

先从仓库根目录运行：

```sh
python3 -B scripts/prepare-harmony.py
```

该命令从 Android 资源生成原生 UI 资源，并从 `mobile/shared/web/` 生成原生注入资源，并通过既有构建器生成离线资源白名单。生成目录已忽略，不提交；网页或共享脚本变动后需重新生成。不要加入 Android 专用 `mobile-session.js`。

云连接还需要现有 Rust 工具链的 `aarch64-unknown-linux-ohos` 标准库。先构建共享库：

```sh
python3 -B scripts/build-mobile-cloud-prototype.py harmony \
  --ohos-native /path/to/command-line-tools/sdk/default/openharmony/native \
  --output-dir .tmp/harmony-cloud
export CMB_CLOUD_LIBRARY="$PWD/.tmp/harmony-cloud/aarch64-unknown-linux-ohos/libcmb_cloud.a"
```

脚本不自动安装 Rust、标准库或 SDK。若标准库放在隔离 sysroot，可设置 `CMB_CLOUD_RUST_SYSROOT` 指向该目录。

再使用支持项目配置 `6.0.1(21)` SDK 的 DevEco Studio 打开本目录，等待工程同步，选择 `entry/default`，在 IDE 中配置自己的设备签名后构建。仓库不含签名证书、密码或本机路径。

也可使用官方 Command Line Tools 构建。macOS arm64 已使用 Command Line Tools `6.0.1.268`、SDK `6.0.1.112`（API 21）、Hvigor `6.21.3`、OHPM `6.0.1`、随包 Node `18.20.1` 和已有 JDK 17 完成未签名 Debug HAP 编译。

按官方工具说明配置 `JAVA_HOME`、`DEVECO_NODE_HOME`、`DEVECO_SDK_HOME` 和命令路径后，在工程根目录执行以下命令。

```sh
ohpm install
hvigorw assembleHap --mode module -p product=default -p module=entry@default -p buildMode=debug --no-daemon
```

Hvigor 拒绝含中文的工程路径。需要先将生成资源后的 `mobile/harmony/` 复制到英文路径，排除 `.hvigor/`、`build/` 和 `oh_modules/`，再安装依赖并构建。工具目录可保留在原路径。产物位于 `entry/build/default/outputs/default/entry-default-unsigned.hap`。

该版本的工具链约占 5.8 GiB。工程包含原生 C++/Rust 云桥，Hvigor 要求 SDK 中存在 `ets`、`js`、`native`、`previewer` 和 `toolchains` 组件。下载压缩包和临时工程在产物保存后可以清理。签名和真机安装需另外配置设备证书与 Profile。

实验 bundle 为 `io.github.try2love.codexbridge.harmony.experimental`，版本与根目录 `package.json` 保持一致，不会覆盖其他平台或旧贡献版应用。安装与真实设备扫码、Cookie 持久化、系统返回、键盘、TLS、页面重载行为均待真机验收。

## 验证范围

`npm run test:desktop` 自动发现 `tests/harmony-*.test.cjs`。测试执行生产服务逻辑，使用真实 SQLite 验证分页、长 Unicode 正文、全部过程读取、导入和清理；平台接口用替身覆盖绑定核验、原生网络、通知、令牌/点击/导航代际与资源白名单。

API 21 的 ArkTS/ArkUI 编译可生成未签名 HAP。鸿蒙专项测试覆盖共享页面、离线记录、设备绑定、文件选择与下载、通知和网络状态；新增云入口、稳定档案作用域、页面凭据限制、旧回调拒绝与通知具体聊天路由测试。Rust 主机测试验证加密库读写、错误密钥与篡改拒绝。网络测试按 SDK 的 callback 注册/注销接口覆盖注册失败、停止后的迟到回调和缺少网络能力字段，Cookie 测试约束 API 21 的实际参数数量。

本轮 API 21 Mac ARM64 模拟器验证原生页面、深浅色、中英文、隔离网关的连接/卡片/返回，以及覆盖安装后的设置保留。云管理页面另用独立安装身份与合成账号目录验证，不代表真实云账号登录或配对已验证。

HAP 真机签名与 ArkWeb 真机运行仍待验证。Cookie/Asset Store 生命周期、RDB 加密与物理回收、屏幕锁、通知权限、系统选择器、键盘和布局仍需设备验收。本目录保持实验身份。

## 来源

工程骨架与最初客户端贡献来自 [Aplier 的 PR #248](https://github.com/try2love/codex-mobile-bridge/pull/248)，源提交 `bda256624c9e2eabc7ba171e57b64aa10efce5ff`。本地适配将其收敛为上述实验范围，使用共享网关网页；保留原作者归属，整体遵循仓库 AGPL-3.0-only 许可及第三方各自许可。

本轮独立 Test 的已完成范围、尚未实现项和真机验收项见 [0604 鸿蒙验收清单](../../docs/harmony-parity-test-0604.md)。
