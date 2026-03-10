# agent-config-sync

A small sync tool that keeps `.claude/` and `.codex/` strictly mirrored inside project folders.

[中文 README](README.md)

## What It Does

1. **Trigger**: a project contains a `.claude/` directory.
2. **Expected result**: create or maintain a sibling `.codex/` directory and keep both sides exactly in sync.
3. **Hard failure**:
   - If the same path is changed differently on both sides, the tool exits with an error instead of merging.
   - If `.claude/` and `.codex/` are already inconsistent when the tool starts, it exits and requires manual alignment first.

## Usage

### 1) Build and install

Put `agent-config-sync` on your `$PATH` (for example `~/.local/bin`):

```bash
cd ~/tools/agent-config-sync
cargo build --release
mkdir -p ~/.local/bin
cp target/release/agent-config-sync ~/.local/bin/agent-config-sync
```

### 2) Run in the foreground

Specify the root directory you want to scan and watch:

```bash
RUST_LOG=info agent-config-sync run --root /path/to/workspace
```

### 3) Run a one-time check

```bash
agent-config-sync doctor --root /path/to/workspace
```

## Sync Rules

- **Create rule**: if a project has `.claude/` but no sibling `.codex/`, the tool creates `.codex/` from `.claude/`.
- **Two-way sync while running**:
  - Any add, change, or delete on either side is mirrored to the other side.
  - If `.codex/` is removed entirely, it is recreated from `.claude/`.
- **Not supported**: symbolic links. The tool exits on sight.

## macOS launchd Example

The repository includes a generic example file: `launchd/com.yupunit.agent-config-sync.plist`.

Copy it to:

`~/Library/LaunchAgents/com.yupunit.agent-config-sync.plist`

Only the watched root after `--root` needs to be changed, for example `/path/to/workspace`.

The example uses shell expansion with `$HOME`, so you do not need to hardcode your username for:

- the binary path: `$HOME/.local/bin/agent-config-sync`
- the log files: `$HOME/Library/Logs/agent-config-sync.out.log` and `$HOME/Library/Logs/agent-config-sync.err.log`

Enable or restart it with:

```bash
launchctl unload -w ~/Library/LaunchAgents/com.yupunit.agent-config-sync.plist || true
launchctl load -w  ~/Library/LaunchAgents/com.yupunit.agent-config-sync.plist
launchctl kickstart -k gui/$(id -u)/com.yupunit.agent-config-sync
```
