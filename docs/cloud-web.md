# 通过云账号访问 Linux 网关

从 Linux CLI 包启动 `bridge-cli`，保留包中的 `resources/vnt/`。本机要有 `libsecret-tools` 和可用且已解锁的 Secret Service 会话。按 **C** 进入云账号，按 **A** 输入账号服务的精确 HTTPS 来源、登录名和密码。地址只含协议、主机及必要的非默认端口。

登记成功后核对账号、电脑标识和网页地址，按 **W** 和 **Y** 授权，再按 **R** 读取在线状态。浏览器打开服务返回的网页地址并登录，选择已授权的电脑。网关重启时只连接已开启的账号。**W** 可关闭访问，**L** 为已关闭的电脑重新登录，**X** 清除本机令牌并请求云端退出。登记结果未知时，先检查云账号目录，重新登录时选择已保存的电脑。

账号、电脑、两处来源和访问状态保存在网关的私有资料目录。设备密钥与令牌保存在系统密钥环。浏览器会话独立于本机登录和手机配对。关闭访问会先停用当前连接，再保存设置。若保存失败，应在重启前修复文件权限并重试。

此入口由浏览器通过 HTTPS 访问云端，再通过当前网页会话独立的 VNT 可靠流连接桌面；VNT 自动使用直连或 VNTS 中继，认证入口复用 HTTPS 443。云服务器会处理 Web 内容明文。手机使用独立 VNT 作用域，并继续采用 Noise 加密和手机身份批准。网页会话不会变成手机设备，也不会批准手机身份；旧业务 WebSocket 入口返回 426。

## 网页复用

`rust/gateway/src/cloud/forward.rs` 适配固定资源、CSP、manifest 和认证响应，将路径限定在 `/d/{gateway_id}/`。`web/hosts/cloud-web.js` 处理网页入口和存储作用域。

进入电脑后，聊天列表底部的「账号管理」「第三方通知」「应用管理」沿用网关的面板与显示偏好。浏览器中的「返回电脑列表」回到同站云目录，保留登录；在完成原生布局注入的 App 中，该入口仍返回 App 的原生电脑列表。旧共享中继的账号与通知限制不变。

原项目 Android/iOS App 通过此网站下载宿主机文件，需要客户端包含账号 Web 下载适配。原生下载器从当前电脑页面识别下载范围，使用云网页登录凭据，再交给 App 的下载面板和系统文件保存入口；切换聊天不改变进行中的下载。移除保存的云网站会取消该网站的下载，并清除这次网页登录。通过 App 云服务面板配对的电脑仍使用各自的设备授权。旧 App 只识别直连与旧共享中继，更新桌面网页无法单独修复其下载行为。

账号 Web 的启动器先完成样式，再维持最多四个脚本预加载请求；脚本仍按依赖顺序执行。HTTPS/HTTP2 可以同时发起大量请求，全部脚本一起预加载会超过每会话八路限制并触发 429，不能依赖 HTTP/1.1 的浏览器连接上限来控制流量。普通网页与原生宿主保留原有调度。

HTML 与 Mermaid 沙箱仍保持隔离。Mermaid 壳通过随机 CSP nonce 内嵌桌面的两个固定脚本，避免跨沙箱子资源 Cookie 缺失；用户提供的预览内容不参与脚本适配。终端采用已有的 HTTP 轮询，聊天支持 SSE。

`rust/gateway/src/cloud.rs` 在设备控制通道收到通知后申请作用域。VNT 助手仅能连接随机端口的私有回环监听器。接受业务流时再次核对在线授权、来源、设备、代次与浏览器会话。内部请求进入同一 Rust 路由，身份仅在内存中有效，本机管理命令保持禁用。

## 验证与部署

`node tests/browser/cloud-transport.cjs` 使用固定版本的 VNTS、带 `test-fixture` 的本机 VNT 助手和服务端的 `internal/webproxy/testdata/fixture.go`。按工作流在 `.tmp/cloud-acceptance/` 准备二进制，并为 `BRIDGE_TEST_DATABASE_URL` 提供隔离的回环 PostgreSQL。测试使用本机临时证书和合成账号。

驱动等待两台设备的控制连接就绪，再检查 Chromium 和 WebKit 宽窄屏的登录、安装清单、预览、跨电脑存储隔离和注销。设备专项通过账号 API 核对登录、登记、重新登记后的令牌轮换和退出撤权。另从 Linux CLI 发行包进入控制台，使用隔离 Secret Service 和测试账号核对重复添加、同一设备重登、重启恢复和退出清除令牌。详见[网关登记和恢复约束](../.agents/notes/implemented/architecture/2026-12-31-rust-linux-cloud-web.md)。

服务端部署见服务端仓库 `docs/web-client.md`。

历史上，独立 Web 端口上线时曾用现有云账号在 Edge 验证真实聊天列表和当前聊天读取。该记录不证明新域名或手机真机已经验收。

决定和替代方案见 [云账号网站记录](../.agents/notes/implemented/feature/2026-11-07-cloud-web-proxy.md)与[网页授权记录](../.agents/notes/implemented/feature/2026-11-08-cloud-web-access-switch.md)。

当前承载、关闭回收及同步升级规则见 [VNT 架构记录](../.agents/notes/implemented/architecture/2026-12-02-vnt-cloud-transport.md)。网页流关闭后回收本地 helper 和私有监听器；未建立业务连接的准备作用域在 60 秒后回收，下一次请求重新在线核验。
