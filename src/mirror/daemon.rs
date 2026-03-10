use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use notify::{RecursiveMode, Watcher};
use tracing::{info, warn};

use crate::mirror::reconcile::Pair;
use crate::mirror::scan;

pub fn run(root: PathBuf, debounce: Duration) -> anyhow::Result<()> {
    if !root.exists() {
        bail!("root 不存在: {}", root.display());
    }
    if !root.is_dir() {
        bail!("root 不是目录: {}", root.display());
    }

    info!(root = %root.display(), "启动扫描");
    let mut pairs = HashMap::<PathBuf, Pair>::new();
    // exclude_root_itself=true 排除主目录本身（避免同步工具自身的配置目录）
    for project_root in scan::discover_project_roots(&root, true).context("初次扫描失败")? {
        let pair = Pair::open_or_create(project_root.clone())?;
        pairs.insert(project_root, pair);
    }
    info!(count = pairs.len(), "初次扫描完成");

    let (tx, rx) = mpsc::channel::<notify::Result<notify::Event>>();
    let mut watcher = notify::recommended_watcher(move |res| {
        let _ = tx.send(res);
    })
    .context("创建文件系统 watcher 失败")?;
    watcher
        .watch(&root, RecursiveMode::Recursive)
        .with_context(|| format!("watch root 失败: {}", root.display()))?;

    info!(debounce_ms = debounce.as_millis(), "开始监听");

    let mut pending = HashMap::<PathBuf, Instant>::new();

    let tick = std::cmp::min(debounce, Duration::from_millis(200));

    loop {
        match rx.recv_timeout(tick) {
            Ok(res) => {
                let event = res.context("watcher 返回错误事件（拒绝继续运行）")?;
                if should_rescan_all(&event) {
                    let now = Instant::now();
                    for project_root in pairs.keys() {
                        pending.insert(project_root.clone(), now);
                    }
                    continue;
                }

                let now = Instant::now();
                for path in event.paths {
                    if let Some(project_root) = scan::project_root_from_path(&path) {
                        pending.insert(project_root, now);
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                process_pending(&mut pairs, &mut pending, debounce)?;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                bail!("watcher 通道断开（拒绝继续运行）");
            }
        }
    }
}

fn should_rescan_all(event: &notify::Event) -> bool {
    matches!(event.kind, notify::EventKind::Other)
}

fn process_pending(
    pairs: &mut HashMap<PathBuf, Pair>,
    pending: &mut HashMap<PathBuf, Instant>,
    debounce: Duration,
) -> anyhow::Result<()> {
    let now = Instant::now();
    let mut ready = Vec::<PathBuf>::new();
    for (project_root, ts) in pending.iter() {
        if now.duration_since(*ts) >= debounce {
            ready.push(project_root.clone());
        }
    }
    for project_root in ready {
        pending.remove(&project_root);

        // 检查是否在排除列表中
        if scan::is_excluded_project_root(&project_root) {
            continue;
        }

        // 检查是否还有需要同步的内容（.claude 目录或 md 文件）
        let has_claude_dir = project_root.join(".claude").exists();
        let has_claude_md = project_root.join("CLAUDE.md").exists();
        let has_agents_md = project_root.join("AGENTS.md").exists();

        if !has_claude_dir && !has_claude_md && !has_agents_md {
            if pairs.remove(&project_root).is_some() {
                warn!(project_root = %project_root.display(), "同步目标已不存在，停止管理该工程");
            }
            continue;
        }

        if let Some(pair) = pairs.get_mut(&project_root) {
            pair.reconcile()?;
            continue;
        }

        info!(project_root = %project_root.display(), "发现新工程，初始化同步");
        let pair = Pair::open_or_create(project_root.clone())?;
        pairs.insert(project_root, pair);
    }
    Ok(())
}
