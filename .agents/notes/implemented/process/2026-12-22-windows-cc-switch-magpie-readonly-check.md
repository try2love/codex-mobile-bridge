# Agent Note: Windows CC Switch/Magpie 只读兼容复核

Status: implemented

## Problem

合成测试已经覆盖 Codex app-server 中活动 CC Switch/Magpie profile 的配置读取、原生模型目录请求和 UI 脱敏，但这些测试不证明当前 Windows 主机安装的 provider 能工作，也不证明 Tauri 读到了匹配的 Codex owner。用户要求检验 CC Switch 与 Magpie 兼容性，结论必须区分 provider 自身可访问和当前 Rust/Tauri owner/provider 端到端成功。

## Decision

本轮仅对本机 provider 进程与 Magpie 模型目录执行只读检查。进程枚举发现 Magpie，但没有发现匹配名称的 CC Switch 进程；只向 `127.0.0.1:3425/v1/models` 发送 GET，不带用户凭据、不发送会话数据、不写配置。响应为 HTTP 200、28 个模型条目、23,633 字节。该结果只证明 Magpie 的本机模型列表端点在检查时可读，不证明 Tauri 的 Codex app-server owner、活动 profile 或 Magpie catalog action 已通过真实联调。

安装的 Rust/Tauri Bridge 窗口和 EXE 哈希已用进程与文件清单复核，但桌面 UI 自动化桥当时未能枚举原生窗口，返回 `Native apps: Error: codex app-server exited before returning response`；没有点击模型目录按钮或读取真实 Codex profile。虽然进程枚举看见 Codex 相关进程，也未将其与当前 Bridge 能核验的 app-server owner 绑定。CC Switch 因未发现进程，当前无法做真实 profile 联调。

本地合成 UI 回归[模型目录展示测试](../../../../tests/rust-tauri-model-catalog-ui.test.cjs)仍断言 CC Switch/Magpie 来源与 Unicode 路由可显示、endpoint/header/API key canary 不进入页面；Rust app-server 模型目录测试继续覆盖 `config/read` 与 `model/list`。这些证据不替代真实 owner 验收。此前授权主机 `10.17.24.100` 的 Magpie endpoint 只读结果及其限制见[授权主机检查](2026-12-21-windows-rust-cc-switch-magpie-live-read.md)。

后续修复 Windows AF_UNIX socket leaf 身份表示后，Rust 只读 probe 已对当前 Codex runtime 通过 owner admission，并成功执行 `config/read` 与 `account/read`。探针只输出分类和布尔标记：identity 为 external、profile 使用 Magpie model source、provider 非 OpenAI；`ownerVerified=true`、`readOnly=true`、`tokenAccessed=false`、`configWrite=false`。当前 profile 未被识别为 CC Switch（布尔值 false），所以不能宣称 CC Switch 活动 profile 已完成现场验证。该 probe 直接调用 Rust Codex runtime，并非 Tauri UI action 的端到端验收。

## Alternatives considered


- **只用 HTTP 200 宣告 Magpie 已兼容** — 可快速得到正向结果，但该请求绕过 Codex app-server、Tauri command、profile owner 和界面，不能证明用户要求的 Bridge 集成，因此拒绝这种结论。
- **强制启动或重启 CC Switch、Codex 或 Magpie 后联调** — 会改变用户应用及会话状态，超出只读检查范围；也不能在没有可核验 Tauri owner 的情况下证明 profile 归属，因此未执行。

## Consequences

记录了 Magpie endpoint 与当前 Codex app-server owner/profile 两层真实只读证据：Magpie 端点可读，Rust owner admission 和 Magpie profile/model-source 识别成功。Tauri command → UI 的完整现场链路、CC Switch 活动 profile 和登录/Relay provider 仍待验收。没有连接真实 ZCode Relay、发送聊天、切换账号、修改配置或读取凭据。

## Verification

- Xterminal SSH 主机 10.17.24.100 新探测：Linux x86_64、Codex CLI 不在 PATH、配置存在并含 Magpie provider assignment，未发现 CC Switch/OpenAI 同名 assignment。默认 Codex app-server socket 缺失；进程名筛选找到候选但无可连接 socket 或 owner 证明；remote-helper cache 计数为 0。结果不足以开始真实 catalog 检查，不能把配置标记当成活动 profile 兼容通过。未部署 helper、启停进程、读会话/历史或凭据、改配置或联系上游。
- 本机 `GET http://127.0.0.1:3425/v1/models`：HTTP 200、28 条、23,633 bytes；不记录模型名或响应正文。
- 进程枚举：发现 Magpie；未发现 CC Switch 匹配进程；Rust/Tauri Bridge 窗口进程可响应。没有通过桌面自动化绑定 UI 或确认 Codex owner。
- `tests/rust-tauri-model-catalog-ui.test.cjs`：合成 DTO 展示及秘密字段脱敏测试通过；它不是现场验收。
- Rust app-server 只读 probe：owner verified、`config/read` ready、`account/read` ready；identity/profile read ready，Magpie model source true，CC Switch profile false；token/config write false。没有读取或输出账号值、模型名、credential、profile 字符串或响应正文。
- Rust owner/path 回归：`cargo test --locked --offline -p bridge-codex` 136 passed、2 ignored；`cargo test --locked --offline -p bridge-desktop` 101 passed；strict Clippy 与格式检查通过。该结果不代表 Tauri UI action 端到端或 CC Switch 活动 profile 已验证。
- 后续真实 Rust catalog reader 只读 probe 执行 config/read 与 model/list；前后 owner 均 verified，返回 Magpie source、28 个模型且无 catalog error。没有读取凭据、输出模型名/配置值或写入配置。再次检查时未发现 CC Switch 进程，也没有 cc-switch CLI；所以 Magpie app-server catalog 现场兼容通过，CC Switch 活动 profile 仍未验收。
- 又用桌面 action 调用的 `Codex::latest_model_catalog()` 做现场只读验证：Catalog 返回 Magpie source、28 个模型、无错误；调用前后独立 owner snapshot 相同，SQLite 以 read-only flags 打开。不读取凭据、不输出模型名或配置值、不写入用户资料。该验证覆盖 Tauri action 实际调用的 Rust method，但没有驱动 WebView 点击，UI action end-to-end 仍待验收。
- 仓库 ignored live smoke 捕获的脱敏事实为 `{"activeCcSwitchProfile":false,"magpieManaged":true,"modelCount":28,"ownerVerified":true}`，命令返回 1 passed；本次未有活动 CC Switch profile可供实机测试。
