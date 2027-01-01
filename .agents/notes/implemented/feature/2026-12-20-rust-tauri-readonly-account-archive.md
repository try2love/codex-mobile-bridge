# Agent Note: Tauri 只读展示旧账号档案元数据

Status: implemented

## Problem

Windows Tauri 账号页只能显示当前 Codex app-server 身份，旧 Bridge 账号档案完全不可见；直接迁移 Python 账号管理会同时引入凭据复制、profile 切换、桌面重启、额度查询和未知结果恢复，容易覆盖 CC Switch/Magpie 的配置所有权。旧 `accounts/index.json` 只包含可展示的档案元数据，但同目录下的 `auth.json`、`api.json` 含有 OAuth 和 API 密钥，不能因列表读取而打开。

## Decision

Tauri 在启动时沿用已核验的旧资料位置，只读解析旧 `accounts/index.json`，并把经过长度、字符、ID、类型、数量和文件身份校验的 `id`、`name`、`kind`、`email`、`planType`、`model` 投影为 `saved:true`、`readOnly:true` 的档案行。缺少索引返回空列表；符号链接、非普通文件、超大文件、并发替换、损坏 JSON 或非法行均 fail closed。活动身份不读取旧索引的 `activeId`，列表不返回 `baseUrl`、密钥、token、owner 或其他未知字段。

列表随后按[只读核验旧保存凭据结构](2026-12-21-rust-tauri-saved-credential-status.md)对每个已保存行调用对应的精确 ID storage reader，并只追加 `verified` 或 `unavailable` 状态。该状态不改变活动身份，不向 renderer 暴露凭据，也不访问外部 provider 配置；这部分替代本篇原先“读取过程不访问任何账号子目录”的限制。列表字段白名单、只读 UI 和活动身份来源保持不变。

当前活动账号仍完全来自现有 Codex app-server owner 身份查询；旧索引中的 `activeId` 不参与当前身份判断，也不会改变 `canSwitch:false`。桌面页面只展示已保存档案的安全元数据，不显示切换、导入、删除、重命名、额度或凭据控件；任何账号写操作、profile/provider 切换和额度请求仍不可用。Tauri 不启动 Gateway、不访问管理 IPC，Linux CLI 的账号 HTTP 合同不因该切片扩展。

## Alternatives considered

直接复制旧账号目录可以立即恢复完整列表，但会复制 OAuth/API 凭据并可能与旧客户端同时写入，拒绝。读取并信任旧 `activeId` 可以少一次原生查询，但不能证明当前 Codex owner，拒绝。现在实现完整导入/切换事务可以覆盖更多旧 UI，却需要迁移凭据存储、原生退出、回滚和未知写入语义，并会改写 Magpie/CC Switch 所有的配置，拒绝；先提供受限的元数据与凭据结构状态。

该列表不返回 `activeId`、`baseUrl`、密钥、token、owner 或其他未知字段。ChatGPT/API reader 在 Tauri 中只用于核验本地保存凭据结构，且只回传状态；具体消费边界见[只读核验旧保存凭据结构](2026-12-21-rust-tauri-saved-credential-status.md)。

## Consequences

Windows 用户可以看到旧账号档案名称、类型、邮箱、套餐和模型摘要，以及独立的本地凭据结构核验状态；这些行仍只读，当前身份不会被旧缓存伪造。旧凭据、资料和配置保持原地不变，桌面关闭仍结束整个 Tauri 进程。代价是仍不能在 Tauri 中导入、保存、删除、切换账号或查询额度；这些能力必须在后续逐项建立 owner、凭据和回滚边界后迁移。该切片不改变 Linux CLI Gateway 或旧 Python 行为对照。

## Verification

- `bridge-storage` 测试覆盖空索引、安全字段投影、密钥字段省略、非法记录、大小/数量上限及 Unix 符号链接拒绝。
- `bridge-desktop` 测试确认旧档案行追加不改变活动身份；档案 reader 只回传核验状态且账户操作仍拒绝管理字段。
- `tests/accounts-ui.test.cjs` 覆盖只读档案显示及无切换、删除、重命名、修改控件；后续全 workspace Rust、边界、笔记和 Windows 安装验证记录在对应 Windows 过程笔记中。
