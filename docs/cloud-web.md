# 从云账号网站访问桌面

> **旧版 Electron/Python 客户端说明：** 本文描述旧桌面 Gateway 的云网页代理，不适用于 Rust/Tauri 桌面。Rust/Tauri 桌面不启动 Gateway 或 HTTP 服务；当前只有 Linux `bridge-cli` 提供 Gateway 服务。

登录桌面云账号后，支持网页访问的服务器会在该账号和网关没有已保存选择时默认启用网页访问。升级、刷新状态和切换页面不会自动更改授权；手动关闭后重新登录也保持关闭。网页访问开关位于「网络访问 → 云服务」的服务有效期这一行右侧。启用后，可在「概览 → 连接入口」或「网络访问 → 云服务」复制、打开或扫描服务器公布的网页地址。使用多云配置时，在「云服务」点击对应账号旁的设置按钮，即可查看该账号的开关和网页地址。用同一云账号在浏览器登录并选择在线电脑。托管账号仍需要有效服务天数，入口只提供云连接。

开关按精确服务器、账号和本机身份保存，重启保留；关闭会断开已有网页连接并销毁网页本地会话，手机连接权限独立。若关闭状态保存失败，本次网关运行继续拒绝网页访问，界面提供重试保存关闭入口；重启前应修复存储问题并保存。已执行的写入不会撤回，未知结果不重放。

电脑必须运行包含 account-Web 通道的新桌面版本，并登录同一云账号。网页、脚本、样式、字体、API、文件和预览来自电脑当前的网关 HTTP 服务。更新桌面网页后刷新浏览器即可，不需要向云端复制聊天页面。电脑离线时无法打开它的网站。

此入口由浏览器通过 HTTPS 访问云端，再通过当前网页会话独立的 VNT 可靠流连接桌面；VNT 自动使用直连或 VNTS 中继，认证入口复用 HTTPS 443。云服务器会处理 Web 内容明文。手机使用独立 VNT 作用域，并继续采用 Noise 加密和手机身份批准。网页会话不会变成手机设备，也不会批准手机身份；旧业务 WebSocket 入口返回 426。

## 网页复用

`bridge/api/cloud_web.py` 适配现有固定资源、CSP、manifest 和认证响应，将路径放入 `/d/{gateway_id}/`。`web/hosts/cloud-web.js` 在原网页启动前提供现有 URL 钩子，将草稿与偏好按账号和电脑隔离。同一电脑的多标签页仍能同步偏好，其他电脑的存储事件被过滤。原网站的会话和客户端控制逻辑继续使用。

进入电脑后，聊天列表底部的「账号管理」「第三方通知」「应用管理」沿用网关的面板与显示偏好。浏览器中的「返回电脑列表」回到同站云目录，保留登录；在完成原生布局注入的 App 中，该入口仍返回 App 的原生电脑列表。旧共享中继的账号与通知限制不变。

原项目 Android/iOS App 通过此网站下载宿主机文件，需要客户端包含账号 Web 下载适配。原生下载器从当前电脑页面识别下载范围，使用云网页登录凭据，再交给 App 的下载面板和系统文件保存入口；切换聊天不改变进行中的下载。移除保存的云网站会取消该网站的下载，并清除这次网页登录。通过 App 云服务面板配对的电脑仍使用各自的设备授权。旧 App 只识别直连与旧共享中继，更新桌面网页无法单独修复其下载行为。

账号 Web 的启动器先完成样式，再维持最多四个脚本预加载请求；脚本仍按依赖顺序执行。HTTPS/HTTP2 可以同时发起大量请求，全部脚本一起预加载会超过每会话八路限制并触发 429，不能依赖 HTTP/1.1 的浏览器连接上限来控制流量。普通网页与原生宿主保留原有调度。

HTML 与 Mermaid 沙箱仍保持隔离。Mermaid 壳通过随机 CSP nonce 内嵌桌面的两个固定脚本，避免跨沙箱子资源 Cookie 缺失；用户提供的预览内容不参与脚本适配。终端采用已有的 HTTP 轮询，聊天支持 SSE。

`bridge/features/network/cloud_web.py` 使用注入的私有回环监听器与 API 回调，禁止导入 API 层或接受任意本地地址。按 Web 会话创建临时内部授权；退出、换账号、撤销、到期和断线都会清理。会话内请求不改变原来的 provider、host、owner、账号或工作目录；读取不启动编码会话；未知结果的写入不重放。

## 验证与部署

Python `test_cloud_web.py` 覆盖实际私有 HTTP、通用方法与正文透传、业务鉴权、实时资源版本和会话清理。云账号网页的接口是否存在和是否允许执行由网关 HTTP 处理器判断。`tests/browser/cloud-web.spec.cjs` 使用真实 Go/Python 代理及生产网页，在 Chromium/WebKit 的宽、窄视口验证登录、底栏与面板读取、返回云目录、资源、图表、HTML 预览、PDF 模块、跨电脑和多标签存储、退出。

先启动固定版本 VNTS 和服务端仓库的 `internal/webproxy/testdata/fixture.go`（需隔离 PostgreSQL），再运行 `python -B tests/browser/cloud-web-fixture.py <fixture.json>` 和 `playwright test -c tests/browser/cloud-web.config.cjs`。夹具的 `BRIDGE_VNT_FIXTURE_CERT`、`BRIDGE_VNT_FIXTURE_KEY` 指向回环 HTTPS 证书；`BRIDGE_VNT_FIXTURE_TARGET`、`BRIDGE_VNT_FIXTURE_UPSTREAM_CA` 指向回环 VNTS 和它的证书；`BRIDGE_VNT_FIXTURE_HELPER` 指向带 `test-fixture` 特性的独立 helper，并用 `BRIDGE_VNT_TEST_CERT_SHA256` 固定测试证书。测试 helper 不可打进交付包。这些测试使用合成账号和客户端列表，不代表生产或真实编码客户端已验收。

测试 HTTP2 和慢转发时，为 Go 夹具设置 `BRIDGE_WEB_FIXTURE_CERT`、`BRIDGE_WEB_FIXTURE_KEY`（仅本机测试证书，绑定仍为 127.0.0.1），Python 夹具追加 `--request-delay-ms 500`，Playwright 设置 `CMB_CLOUD_WEB_TLS=1`。浏览器必须报告 h2 并保持所有资源成功；此设置只对固定回环测试地址忽略测试证书错误，不用于生产 HTTPS。

服务端仓库 `docs/web-client.md` 包含官方 443 和自建 Nginx 配置。必须同时升级桌面和服务端；仅发布云端不能使旧桌面具备 Web 透传能力。

历史上，独立 Web 端口上线时曾用现有云账号在 Edge 验证真实聊天列表和当前聊天读取。该记录不证明新域名或手机真机已经验收。

决定和替代方案见 [云账号网站记录](../.agents/notes/implemented/feature/2026-11-07-cloud-web-proxy.md)与[网页授权记录](../.agents/notes/implemented/feature/2026-11-08-cloud-web-access-switch.md)。

当前承载、关闭回收及同步升级规则见 [VNT 架构记录](../.agents/notes/implemented/architecture/2026-12-02-vnt-cloud-transport.md)。网页流关闭后回收本地 helper 和私有监听器；未建立业务连接的准备作用域在 60 秒后回收，下一次请求重新在线核验。
