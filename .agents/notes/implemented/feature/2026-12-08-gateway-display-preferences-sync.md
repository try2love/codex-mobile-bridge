# Agent Note: 同一网关跨地址同步显示设置

Status: implemented

## 问题

浏览器按 origin 隔离 localStorage。同一网关从局域网、公网或云服务打开时，原生手机已经核验的电脑身份不能替普通浏览器突破这个边界，因而外观和工具栏排列仍可能不同。

## 决策

主网关持有一个 `DisplayPreferences` 实例，保存于数据目录的 `display-preferences.json`。共享 HTTP listener 和各云 listener 复用该实例与更新 broker；云登录、Cookie、CSRF、历史、草稿及配对权限继续独立。稳定显示身份沿用主网关的 `displayPreferences.gatewayId`，不使用云账号设备 UUID 或地址相等推断身份。

已认证 `/api/auth` 的 `displayPreferences` 在 `version: 1` 与 `gatewayId` 之外声明 `sync: true`。只有声明该能力的网关启用服务端同步。已认证 GET `/api/display-preferences` 返回 `{gatewayId, revision, values}`，POST 接收 `{key, value, ifAbsent?}` 并返回相同结构。`appearance` 与 `composer-preferences` 接受 JSON 对象，空对象是有效的已保存值。

网关另用 `sessionLists: true` 声明[会话列表偏好](https://github.com/try2love/codex-mobile-bridge/issues/336)。`list-source:<客户端 ID>` 和 `list-mode:<客户端 ID>` 各保存一个 `{value}`，同一客户端的来源与显示方式可以分别更新。默认和独立配置使用客户端列表中的完整 ID。来源只接受对应客户端的筛选项，显示方式只接受 `recent` 和 `project`。搜索、归档条件、会话、滚动位置不进入偏好。用户选中即保存，不依赖列表缓存。列表暂缺该来源时只回退当前显示，数据恢复后沿用原选择。打开 WSL 链接临时定位来源，不改写默认 Codex。

旧 Codex 的 `codex-source-filter` 和 `list-mode` 仅在同一网关或首次绑定时尝试填空。旧桌面列表快照仅用于本机显示回退。旧网关没有会话列表能力时，本机仍按已知网关身份保存，不向旧接口提交新键，也不把这些键交给只支持外观和工具栏的原生存储。

写入在同一锁内合并单个键、校验总大小、原子替换文件、递增 revision，再唤醒订阅。持久化后的整个 JSON 不超过 64 KiB；拒绝非有限数字、非法 Unicode 和超过 16 层的值。保存失败保留原文件、内存及 revision。已有存储格式无效时初始化明确失败，且不先启动其他网关资源。内存模式只用于无数据目录的调用者和隔离测试。

`ifAbsent: true` 仅供首次导入：锁内发现该键已经存在就返回现有值，不覆盖、不递增 revision。明确保存按服务端收到并成功写入的顺序生效。更新主题 `display-preferences` 只允许固定主题，不接受用户指定路径或会话；来源直接等待 store 的 condition，同一个 broker 合并订阅，无新增网络轮询。

传统 shared-relay 的端点白名单仅增加精确、无查询的 GET/POST `/api/display-preferences`。原生云 Noise/P2P 继续经过既有的相对 HTTP 路径、方法和长度校验，以及当前配对权限核验；不新增转发目的地址，不扩大通知专用 view 的能力。共享 Rust 手机云层使用既有通用请求通道，无需新增 FFI 或绕过授权。

网页 `display-preferences.js` 绑定已认证 proof 后才读写。旧 localStorage 与原生显示缓存只通过 `ifAbsent` 填充服务端空值；服务端同步启用后，迟到的原生或离线恢复不能覆盖远端。明确保存的待发送值按 gatewayId 留存，在连接恢复后重试；revision 拒绝迟到旧快照，地址切换不能把另一个网关的待保存值带入。预览与取消不产生保存。此协议不传输登录凭据、聊天草稿或历史缓存，也不授予发送和原生任务权限。

读取期间收到的失效通知合并为一次收尾追读，不能因首次绑定或前台恢复已经在读就丢弃通知。POST 明确回执先清除并持久化对应待保存项；若更高 revision 的读取先到，迟到 POST 不能回滚可见值，也不能让已确认的旧值在重载后重新发送，须再读当前值。不同键与连续编辑仍只合并各自的最新明确保存。

冷启动离线归档时，宿主返回列表后才能确定编辑权限。此时单独恢复输入工具栏偏好，沿用已有的编辑及远端同步保护。归档不会触发登录成功事件，避免启动在线更新或把离线资料视为认证证明。

## 既有笔记审计

- [扫码后复用显示与工具栏偏好](../bug-fix/2026-11-23-mobile-display-preference-reuse.md)部分重叠：其稳定原生身份、旧值保留及授权隔离继续有效；普通浏览器跨源同步的能力边界由本篇新增的网关存储取代，双方互链。
- [Android 主题](../bug-fix/2026-10-28-android-app-theme.md)与 [iOS 主题](2026-10-28-ios-theme-and-foreground-notifications.md)描述原生外壳主题选择，不合并账号或凭据，与本次显示存储范围互补。
- 关键词检索命中的过程展开、云快捷栏、云设备移除和额度工具笔记仅消费既有显示设置，不定义跨地址存储；无须吸收或废弃。

## 备选方案

保留纯 localStorage 最简单，也继续适用于旧网关，但无法满足同一网关不同地址共享的要求。把浏览器设置全局合并会混合不同网关，且 URL 不能证明设备身份。复用原生目录关联能够覆盖手机 App，却无法覆盖普通浏览器，因此以已认证网关内的有限键存储补足。

定时读取可以发现远端修改，但会新增静默请求；已有更新流支持共享来源，所以复用 condition 通知。把首次导入当成普通保存更直接，却可能让另一个入口的旧值覆盖用户刚保存的新设置，因此采用锁内只填空语义。

## 影响

同一网关的已授权客户端共用显示设置。不同网关的数据目录与显示身份相互隔离。请求保留现有认证、Origin 和 CSRF 校验。退出一个云或直连登录不会注销其他通道，网关设置本身继续保留。旧网关没有 `sync` 能力时，原有按地址及原生已验证电脑分区的行为保持。

Rust Gateway 在组装入口时绑定主网关的显示 ID，响应认证和读写设置时复用该值。浏览器回归使用 `rust/gateway/src/api/tests/display_browser.rs` 测试目标开三个回环端口，调用生产路由、认证、持久化与订阅。两个入口共享显示 ID、存储和更新源，各自签发合成会话，第三个入口使用独立资料。就绪信息只经测试子进程标准流传递，关闭输入即释放监听和临时目录。保留一套模拟存储与订阅会让生产回归绕开浏览器检查，因此移除该副本。Rust 的认证响应与存储曾遗漏 `sessionLists` 和客户端键，导致页面只在本机保存筛选。`rust/storage/src/preferences.rs` 现在在打开文件、首次导入和后续写入时共用同一验证，独立配置只接受完整的小写十六进制标识。Windows Chromium 和 WebKit 的 390、1280 视口共通过 12 项，覆盖会话来源、按项目显示、外观、工具栏、跨地址同步、独立网关隔离及 Cookie、CSRF、Origin 拒绝。见 `.tmp/rust-release-validation/r7-display.log`。重启持久化、并发首次导入、原子写失败与 SSE 见 Gateway 生命周期和存储测试。真实云链路与手机验收另行执行。
