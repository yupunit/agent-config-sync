# agent-config-sync

在工程目录里自动保持 `.claude/` 与 `.codex/` 双向严格一致的同步工具。

[English README](README.en.md)

## 你要的功能（按流程描述）

1. **触发条件**：某个工程目录下存在 `.claude/`。
2. **期望结果**：在同级自动创建/维护 `.codex/`，并保证两者**严格一致**（双向同步）。
3. **严格失败（Hard Failure）**：
   - 发现冲突（两侧同一路径同时修改且内容不同）→ 直接报错退出，不做任何合并/兜底。
   - 启动时若 `.claude/` 与 `.codex/` 已不一致 → 直接报错退出，要求你先手动对齐。

## 使用方式

### 1) 构建/安装（全局命令）

在你的 `$PATH` 里放一个 `agent-config-sync` 即可（推荐 `~/.local/bin`）：

```bash
cd ~/tools/agent-config-sync
cargo build --release
mkdir -p ~/.local/bin
cp target/release/agent-config-sync ~/.local/bin/agent-config-sync
```

### 2) 手动运行（前台）

你必须显式指定要扫描/监听的根目录（例如只管 `~/Work`）：

```bash
RUST_LOG=info agent-config-sync run --root /path/to/workspace
```

### 3) 自检（不监听）

```bash
agent-config-sync doctor --root /path/to/workspace
```

## 同步规则（精确定义）

- **创建规则**：只要工程目录存在 `.claude/`，但同级缺少 `.codex/`，就会以 `.claude/` 为源创建 `.codex/`。
- **运行中双向同步**：
  - 任何一侧的新增/修改/删除都会被复制到另一侧，最终两者完全一致。
  - `.codex/` 整体被删除时：会以 `.claude/` 重新创建 `.codex/`（因为 `.claude/` 是触发锚点）。
- **不支持**：符号链接（遇到即失败退出）。

## 全局后台（launchd）

仓库提供了一个通用示例文件 `launchd/com.yupunit.agent-config-sync.plist`。

把它复制到：

`~/Library/LaunchAgents/com.yupunit.agent-config-sync.plist`

只需要按你的实际情况修改 `--root` 后面的监听目录，例如 `/path/to/workspace`。

这个示例会通过 shell 自动读取 `$HOME`，因此下面这些路径不需要手动写成你的用户名：

- `agent-config-sync` 可执行文件：默认按 `$HOME/.local/bin/agent-config-sync` 查找
- 日志文件：默认写到 `$HOME/Library/Logs/agent-config-sync.out.log` 和 `$HOME/Library/Logs/agent-config-sync.err.log`

启用/停用：

```bash
launchctl unload -w ~/Library/LaunchAgents/com.yupunit.agent-config-sync.plist || true
launchctl load -w  ~/Library/LaunchAgents/com.yupunit.agent-config-sync.plist
launchctl kickstart -k gui/$(id -u)/com.yupunit.agent-config-sync
```
