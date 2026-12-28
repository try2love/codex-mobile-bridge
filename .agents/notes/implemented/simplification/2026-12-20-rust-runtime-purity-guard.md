# Agent Note: Rust 客户端运行时纯度护栏

Status: implemented

## Problem

Rust/Tauri 客户端已经不调用 Python Gateway，但 Cargo 依赖树仍可能在后续迁移中
悄悄加入 Python、Node native 或 Electron runtime crate。仅扫描 Rust 源码无法发现
这种间接运行时依赖；一旦进入安装包，新客户端又会依赖旧运行时，违背 Python
退役目标。

## Decision

扩展 `scripts/check-rust-boundaries.cjs`：除现有模块依赖、CLI 桌面库隔离、Python
调用和 Bridge 管理 IPC 检查外，读取锁定的整个 workspace Cargo tree，拒绝
`pyo3`、`python-*`、`node-sys`、`electron-*` 和 `neon-*` runtime crate；同时递归
扫描 Tauri 打包的 `rust/desktop/frontend` HTML、JavaScript、CSS 和 JSON，拒绝
Python/Electron、旧 Direct Codex、旧 worker 和 Bridge Gateway 标记；在生成目录尚
不存在的全新 checkout 中，按打包白名单回退扫描对应的 `desktop/` 与 `web/` 源文件，
避免 CI 首次运行因生成目录缺失而跳过护栏。该护栏只约束 Rust/Tauri workspace，不
扫描仍处于迁移期的旧 Electron/Python 目录；旧链仍可作为行为对照，但不能成为 Rust
包或 Tauri 资源的间接依赖。

## Alternatives considered

只检查 Windows/Linux 包文件名无法发现链接进 Rust 二进制的 native runtime；只做
人工审计也会在新增 crate 后失效。删除全部 Python/Electron 源码会破坏尚未迁移的
Claude、ZCode、Hosted Desktop 和账号功能，因此先对新运行时建立自动失败门禁，
按能力迁移完成后再退役旧链。

## Consequences

Rust workspace 不能通过 Cargo 依赖重新引入 Python/Node/Electron runtime；需要
相应能力时必须实现 Rust provider 或明确记录迁移边界。构建工具本身仍可在 CI 使用
Node，护栏只禁止它进入客户端运行时依赖树。

## Testing

- `node scripts/check-rust-boundaries.cjs` 通过，当前 12 个 workspace package 的
  依赖方向、无 Python 调用、无 Bridge 管理 IPC、runtime crate 纯度及 Tauri 前端
  资源扫描均通过；生成目录和 fresh-checkout fallback 均扫描到 46 个资源文件且
  没有禁用标记。
- 该检查与 Windows/Linux Rust 打包工作流共享，不改变已安装客户端的功能或资料目录。
