# Agent Note: 局域网明文会话绑定登录地址与 ATS 收窄

Status: implemented

## 问题

iOS 端原先用 `NSAllowsArbitraryLoads` 全局关闭 ATS，才能加载局域网 HTTP 网关。代价是应用同时放开了所有公网明文地址。局域网 HTTP 下发的登录 cookie 没有 `Secure` 属性，同一 Wi-Fi 内的其他主机嗅探到 cookie 后，换一个来源地址也能继续使用该会话。

## 决策

iOS 的 ATS 只保留 `NSAllowsLocalNetworking`，允许局域网明文直连；公网 HTTP 继续由应用的 `GatewayURL` 校验拒绝。

网关在创建会话时记录来源。只有 `source=direct` 且登录地址不是回环地址的会话写入持久化字段 `lanBound: true`，并保留登录时的 `ip`、`peer`、`source`。HTTPS、可信代理转发和回环地址建立的会话不标记，手机换网、走隧道或代理时继续正常漫游。

`Auth.get()` 收到未绑定的普通 cookie 且来源 IP 与 `lanBound` 会话的登录 IP 不同时，立即删除该会话并落盘，避免被嗅探的局域网 cookie 在另一台主机上继续有效。

已登记的派生路由凭据（`cmbroute1_...`）经 `ConnectionDiscovery.resolve_cookie()` 验证目标地址和父会话绑定后，以 `RouteToken` 进入 `Auth.get()`。这是手机在已发布 HTTPS 或私有入口之间切换地址的正常交接：网关允许该请求认证，但保留父会话的 `ip`、`peer`、`source`，不把代理或公网地址写回 `lanBound` 会话。父会话及其全部路由绑定因此保持有效，原局域网登录不会因地址选择被误删。

## 验证

`tests/test_auth.py` 覆盖局域网直连会话同地址可用、换地址被拒绝并删除，以及 HTTPS、代理和回环会话跨地址仍可用。`tests/test_connection_discovery.py` 覆盖局域网会话经派生路由 cookie 在转发地址完成交接后，父会话仍只有一个且登录地址保持不变，原局域网 cookie 仍可认证，其他路由仍可解析；从另一台主机重放明文局域网 cookie 仍会被拒绝并撤销。

## 备选方案

保留 `NSAllowsArbitraryLoads` 的改动最少，但会把公网明文入口一并放开；仅在应用层拒绝公网 HTTP 不能替代 ATS 的传输层限制，因此收窄到 `NSAllowsLocalNetworking`。

对所有会话绑定来源 IP 实现简单，但会破坏手机在 Wi-Fi、蜂窝网络和 HTTPS 隧道之间切换地址的既有信道设计；只绑定明文直连的非回环会话才能针对局域网嗅探风险。

在派生路由交接时直接拒绝或删除父会话可以避免跨地址认证，但会让手机选择已发布的 HTTPS 地址时吊销健康绑定，且原局域网登录一起失效；路由凭据已经按目标和父会话校验，保留绑定身份并允许交接才能维持地址选择流程。

## 影响

局域网直连建立的会话在持久化文件中多出 `lanBound` 字段；旧版本已存在的会话没有该字段，继续按原规则工作。代理或隧道后的手机仍可切换入口，但被嗅探的原始局域网 cookie 无法从其他地址直接重放。派生路由凭据继续沿用现有信道绑定和撤销语义，撤销父会话会同时使所有派生凭据失效。
