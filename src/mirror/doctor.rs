use std::path::PathBuf;

use anyhow::{Context, bail};
use tracing::info;

use crate::mirror::manifest::{build_manifest, build_file_entry};
use crate::mirror::scan;

pub fn run(root: PathBuf) -> anyhow::Result<()> {
    if !root.exists() {
        bail!("root 不存在: {}", root.display());
    }
    if !root.is_dir() {
        bail!("root 不是目录: {}", root.display());
    }

    // exclude_root_itself=true 排除主目录本身
    let project_roots = scan::discover_project_roots(&root, true).context("扫描失败")?;
    info!(count = project_roots.len(), "发现需要同步的工程数量");

    for project_root in project_roots {
        // 检查目录同步
        let claude_dir = project_root.join(".claude");
        let codex_dir = project_root.join(".codex");
        if claude_dir.exists() {
            if !codex_dir.exists() {
                bail!(
                    "一致性校验失败：存在 .claude/ 但缺少 .codex/: {}",
                    project_root.display()
                );
            }
            if !codex_dir.is_dir() {
                bail!(".codex/ 不是目录: {}", codex_dir.display());
            }

            let claude = build_manifest(&claude_dir).context("构建 .claude/ 清单失败")?;
            let codex = build_manifest(&codex_dir).context("构建 .codex/ 清单失败")?;
            if claude != codex {
                bail!(
                    "一致性校验失败：.claude/ 与 .codex/ 不一致: {}",
                    project_root.display()
                );
            }
        }

        // 检查 md 文件同步
        let claude_md = project_root.join("CLAUDE.md");
        let agents_md = project_root.join("AGENTS.md");
        let claude_md_entry = build_file_entry(&claude_md).context("读取 CLAUDE.md 失败")?;
        let agents_md_entry = build_file_entry(&agents_md).context("读取 AGENTS.md 失败")?;

        match (&claude_md_entry, &agents_md_entry) {
            (Some(_), None) => {
                bail!(
                    "一致性校验失败：存在 CLAUDE.md 但缺少 AGENTS.md: {}",
                    project_root.display()
                );
            }
            (None, Some(_)) => {
                bail!(
                    "一致性校验失败：存在 AGENTS.md 但缺少 CLAUDE.md: {}",
                    project_root.display()
                );
            }
            (Some(a), Some(b)) if a != b => {
                bail!(
                    "一致性校验失败：CLAUDE.md 与 AGENTS.md 内容不一致: {}",
                    project_root.display()
                );
            }
            _ => {}
        }
    }

    info!("所有工程一致性校验通过");
    Ok(())
}
