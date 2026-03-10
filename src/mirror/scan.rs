use std::collections::BTreeSet;
use std::env;
use std::path::{Path, PathBuf};

use anyhow::Context;
use walkdir::WalkDir;

/// 需要跳过的目录名（这些目录及其子目录不会被扫描）
const SKIP_DIRS: &[&str] = &[
    // 版本控制和构建产物
    ".git",
    "node_modules",
    "target",
    "__pycache__",
    ".venv",
    "venv",
    // Rust/Cargo
    ".cargo",
    ".rustup",
    // 系统目录
    "Applications",
    ".Trash",
    // IDE 和编辑器
    ".vscode",
    ".idea",
];

/// Library 下需要跳过的子目录（除 "Mobile Documents" 外的大部分目录）
const SKIP_LIBRARY_SUBDIRS: &[&str] = &[
    "Application Support",
    "Caches",
    "Containers",
    "Cookies",
    "Group Containers",
    "HTTPStorages",
    "Keychains",
    "Logs",
    "Mail",
    "Messages",
    "Preferences",
    "Safari",
    "Saved Application State",
    "WebKit",
];

/// 发现需要同步的项目根目录
/// 包括：有 .claude/ 目录的项目，以及有 CLAUDE.md 或 AGENTS.md 文件的目录
pub fn discover_project_roots(root: &Path, exclude_root_itself: bool) -> anyhow::Result<Vec<PathBuf>> {
    let excluded_roots = excluded_project_roots()?;
    let mut roots = BTreeSet::<PathBuf>::new();
    let mut walker = WalkDir::new(root).follow_links(false).into_iter();

    while let Some(result) = walker.next() {
        let entry = match result {
            Ok(e) => e,
            Err(err) => {
                // 权限错误等，跳过该目录
                if let Some(path) = err.path() {
                    tracing::debug!(path = %path.display(), "跳过无法访问的路径");
                }
                continue;
            }
        };

        let name = entry.file_name().to_string_lossy();

        if entry.file_type().is_dir() {
            // 跳过不需要扫描的目录
            if SKIP_DIRS.contains(&name.as_ref()) {
                walker.skip_current_dir();
                continue;
            }

            // Library 目录特殊处理：只跳过特定子目录
            if name == "Library" {
                // 不跳过 Library 本身，但会在遍历其子目录时检查
                continue;
            }
            // 检查是否是 Library 的需要跳过的子目录
            if let Some(parent) = entry.path().parent() {
                if parent.file_name().map(|n| n == "Library").unwrap_or(false) {
                    if SKIP_LIBRARY_SUBDIRS.contains(&name.as_ref()) {
                        walker.skip_current_dir();
                        continue;
                    }
                }
            }

            if name == ".claude" {
                if let Some(parent) = entry.path().parent() {
                    let is_excluded = is_path_excluded(parent, &excluded_roots);
                    if !is_excluded && (!exclude_root_itself || parent != root) {
                        roots.insert(parent.to_path_buf());
                    }
                }
                walker.skip_current_dir(); // 不进入 .claude 内部
            } else if name == ".codex" {
                walker.skip_current_dir(); // 不进入 .codex 内部
            }
        } else if entry.file_type().is_file() {
            // 发现 CLAUDE.md 或 AGENTS.md 文件
            if name == "CLAUDE.md" || name == "AGENTS.md" {
                if let Some(parent) = entry.path().parent() {
                    let is_excluded = is_path_excluded(parent, &excluded_roots);
                    if !is_excluded && (!exclude_root_itself || parent != root) {
                        roots.insert(parent.to_path_buf());
                    }
                }
            }
        }
    }

    Ok(roots.into_iter().collect())
}

fn excluded_project_roots() -> anyhow::Result<Vec<PathBuf>> {
    let home = env::var_os("HOME").context("无法确定当前用户家目录：缺少 HOME 环境变量")?;
    let home = PathBuf::from(home);
    Ok(vec![
        home.join(".codex"),
        home.join(".claude"),
        home,
    ])
}

fn is_path_excluded(path: &Path, excluded_roots: &[PathBuf]) -> bool {
    excluded_roots.iter().any(|excluded| path == excluded)
}

/// 检查路径是否在排除列表中
pub fn is_excluded_project_root(path: &Path) -> bool {
    excluded_project_roots()
        .map(|excluded_roots| is_path_excluded(path, &excluded_roots))
        .unwrap_or(false)
}

pub fn project_root_from_path(path: &Path) -> Option<PathBuf> {
    // 如果路径本身是 CLAUDE.md 或 AGENTS.md，返回其父目录
    if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
        if name == "CLAUDE.md" || name == "AGENTS.md" {
            let parent = path.parent()?.to_path_buf();
            // 检查是否在排除列表中
            if is_excluded_project_root(&parent) {
                return None;
            }
            return Some(parent);
        }
    }

    // 检查路径中是否包含 .claude 或 .codex 目录
    let mut cur = path;
    loop {
        let name = cur.file_name().and_then(|s| s.to_str());
        if matches!(name, Some(".claude" | ".codex")) {
            let parent = cur.parent()?.to_path_buf();
            // 检查是否在排除列表中
            if is_excluded_project_root(&parent) {
                return None;
            }
            return Some(parent);
        }
        cur = cur.parent()?;
    }
}

#[cfg(test)]
mod tests {
    use super::is_excluded_project_root;
    use std::env;
    use std::path::Path;

    #[test]
    fn excludes_current_user_home_and_agent_dirs() {
        let home = env::var("HOME").expect("HOME should exist during tests");

        assert!(is_excluded_project_root(Path::new(&home)));
        assert!(is_excluded_project_root(Path::new(&format!("{home}/.claude"))));
        assert!(is_excluded_project_root(Path::new(&format!("{home}/.codex"))));
        assert!(!is_excluded_project_root(Path::new("/tmp/not-excluded")));
    }
}
