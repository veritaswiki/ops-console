# Ops Console v1.1.0（Rust 单二进制重构版）

[English](README.md)

面向个人多机 VPS 与自托管基础设施的**单二进制、SSOT 驱动、只读优先**运维控制面（`axum` + `rusqlite` + `rust-embed`）。

> 旧版 v0.4.0 Node.js 代码完整保留在 Git Tag `v0.4.0-legacy`。

## 第一性原理重构要点

1. **砍掉 ~90% 非运维冗余**：移除与主力 AI 工具高度重叠的 A2A 编排、Linear 看板、自进化 PR、插件热更新与重型动效前端。
2. **微内存 VPS 友好 + 根治重连风暴**：`ops-console` 单二进制内嵌 5 视图前端（常驻内存 < 30 MiB）；`ops-probe` 面向 512 MiB 内存边缘节点，内置**指数退避上限**，控制面停服时绝不制造重连风暴。
3. **实测暴露面真源**：直接解析 `tailscale serve status --json`，显式区分 **PUBLIC FUNNEL（公网可达）** 与 **TAILNET ONLY**，避免文档与现网脱节。
4. **直击真实运维刚需**：原生覆盖多机 VPS 规格余量、systemd（system + user）与 HTTP 探活、云主机 CPU 限频 `steal%` 与 1 秒只读自旋探针、远端保活守望、A/B/C 分级磁盘审计，以及面向 AI Agent 的 `GET /api/snapshot` / `--snapshot-once` 单次体检接口。
5. **仅正式版增量自更新（Delta + 全量兜底）**：`ops-console` 与 `ops-probe` 内置纯 Rust `bsdiff40` 二进制差分自更新（`self-update`），仅跟踪 GitHub 正式版 Release（自动忽略 Draft / Pre-release），支持 SHA-256 严格校验、差分失败自动回退全量包、同目录原子替换、`.bak` 备份与重启失败自动回滚。

## 快速开始

```bash
# 1. 构建并测试内嵌前端
npm --prefix web ci && npm --prefix web test && npm --prefix web run build

# 2. 校验并编译 Rust 工作区
cargo test --workspace
cargo build --release --workspace

# 3. 准备本地配置（已加入 .gitignore）
cp ops-console.example.yaml ops-console.yaml

# 4. 启动控制面（默认监听 127.0.0.1:4320，只读模式）
./target/release/ops-console --config ops-console.yaml

# 或单次输出结构化 JSON 体检快照
./target/release/ops-console --config ops-console.yaml --snapshot-once
```

## 正式版增量自更新与定时任务

`self-update` 仅通过本地 CLI 或 systemd Timer 触发（Web/HTTP API 严格保持只读，绝不暴露远程更新端点）：

```bash
# 检查是否有新的正式版 Release（显示 delta 增量或 full 全量传输大小）
ops-console self-update --check
ops-probe self-update --check

# 执行正式版升级并重启服务（若重启失败将自动从 .bak 回滚）
sudo /usr/local/bin/ops-console self-update --restart-service ops-console.service
sudo /usr/local/bin/ops-probe self-update --restart-service ops-probe.service

# 手动回滚至上一版本备份
sudo /usr/local/bin/ops-probe self-update --rollback --restart-service ops-probe.service
```

仓库 `deploy/` 目录同时提供带随机抖动（`RandomizedDelaySec`）的 `ops-console-update.{service,timer}` 与 `ops-probe-update.{service,timer}`。
