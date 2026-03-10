use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use tracing::{info, warn};

use crate::mirror::manifest::{Entry, EntryKind, Manifest, build_manifest, build_file_entry};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Side {
    Claude,
    Codex,
}

#[derive(Clone, Debug)]
struct Action {
    src: Side,
    dst: Side,
    rel: PathBuf,
    desired: Option<Entry>,
}

pub struct Pair {
    project_root: PathBuf,
    // 目录同步（可选，只有存在 .claude/ 目录时才启用）
    dir_sync: Option<DirSync>,
    // CLAUDE.md <-> AGENTS.md 文件同步
    claude_md: PathBuf,
    agents_md: PathBuf,
    synced_md: Option<Entry>,
}

struct DirSync {
    claude_dir: PathBuf,
    codex_dir: PathBuf,
    synced: Manifest,
}

impl Pair {
    pub fn open_or_create(project_root: PathBuf) -> anyhow::Result<Self> {
        // 目录同步（可选）
        let claude_dir = project_root.join(".claude");
        let dir_sync = if claude_dir.exists() {
            ensure_is_dir(&claude_dir)
                .with_context(|| format!(".claude 不是目录: {}", claude_dir.display()))?;

            let codex_dir = project_root.join(".codex");
            if !codex_dir.exists() {
                info!(
                    project_root = %project_root.display(),
                    "检测到 .claude/ 但缺少 .codex/，将以 .claude/ 为源创建镜像"
                );
                copy_tree(&claude_dir, &codex_dir).context("创建 .codex/ 镜像失败")?;
            }
            ensure_is_dir(&codex_dir)
                .with_context(|| format!(".codex/ 不是目录: {}", codex_dir.display()))?;

            let claude = build_manifest(&claude_dir).context("构建 .claude/ 清单失败")?;
            let codex = build_manifest(&codex_dir).context("构建 .codex/ 清单失败")?;
            if claude != codex {
                bail!(
                    "启动前一致性校验失败：.claude/ 与 .codex/ 内容不一致（拒绝自动合并，请先手动对齐）: {}",
                    project_root.display()
                );
            }

            Some(DirSync {
                claude_dir,
                codex_dir,
                synced: claude,
            })
        } else {
            None
        };

        // CLAUDE.md <-> AGENTS.md 文件同步
        let claude_md = project_root.join("CLAUDE.md");
        let agents_md = project_root.join("AGENTS.md");
        let claude_md_entry = build_file_entry(&claude_md).context("读取 CLAUDE.md 失败")?;
        let agents_md_entry = build_file_entry(&agents_md).context("读取 AGENTS.md 失败")?;

        let synced_md = match (&claude_md_entry, &agents_md_entry) {
            (Some(_), None) => {
                info!(
                    project_root = %project_root.display(),
                    "检测到 CLAUDE.md 但缺少 AGENTS.md，将复制创建"
                );
                fs::copy(&claude_md, &agents_md).context("复制 CLAUDE.md -> AGENTS.md 失败")?;
                claude_md_entry
            }
            (None, Some(_)) => {
                info!(
                    project_root = %project_root.display(),
                    "检测到 AGENTS.md 但缺少 CLAUDE.md，将复制创建"
                );
                fs::copy(&agents_md, &claude_md).context("复制 AGENTS.md -> CLAUDE.md 失败")?;
                agents_md_entry
            }
            (Some(_), Some(_)) => {
                // 不一致时以 CLAUDE.md 为准，覆盖 AGENTS.md
                info!(
                    project_root = %project_root.display(),
                    "CLAUDE.md 与 AGENTS.md 不一致，以 CLAUDE.md 为准覆盖"
                );
                fs::copy(&claude_md, &agents_md).context("覆盖 AGENTS.md 失败")?;
                claude_md_entry
            }
            _ => claude_md_entry, // 两者相同或都不存在
        };

        Ok(Self {
            project_root,
            dir_sync,
            claude_md,
            agents_md,
            synced_md,
        })
    }

    pub fn reconcile(&mut self) -> anyhow::Result<()> {
        // 同步 .claude/ <-> .codex/ 目录（如果启用）
        if let Some(ref mut dir_sync) = self.dir_sync {
            Self::reconcile_dirs(&self.project_root, dir_sync)?;
        }

        // 同步 CLAUDE.md <-> AGENTS.md 文件
        self.reconcile_md_files()?;

        Ok(())
    }

    fn reconcile_dirs(project_root: &Path, dir_sync: &mut DirSync) -> anyhow::Result<()> {
        if !dir_sync.claude_dir.exists() {
            bail!(
                ".claude/ 已不存在，无法继续同步: {}",
                project_root.display()
            );
        }
        ensure_is_dir(&dir_sync.claude_dir).context(".claude/ 不是目录")?;

        if !dir_sync.codex_dir.exists() {
            warn!(
                project_root = %project_root.display(),
                ".codex/ 消失，将以 .claude/ 重新创建镜像"
            );
            copy_tree(&dir_sync.claude_dir, &dir_sync.codex_dir).context("重建 .codex/ 失败")?;
        }
        ensure_is_dir(&dir_sync.codex_dir).context(".codex/ 不是目录")?;

        let claude = build_manifest(&dir_sync.claude_dir).context("构建 .claude/ 清单失败")?;
        let codex = build_manifest(&dir_sync.codex_dir).context("构建 .codex/ 清单失败")?;

        let actions = plan_actions(&dir_sync.synced, &claude, &codex)
            .with_context(|| format!("规划同步动作失败: {}", project_root.display()))?;
        if actions.is_empty() {
            return Ok(());
        }

        apply_actions(&dir_sync.claude_dir, &dir_sync.codex_dir, actions)
            .with_context(|| format!("执行同步动作失败: {}", project_root.display()))?;

        let claude2 = build_manifest(&dir_sync.claude_dir).context("同步后构建 .claude/ 清单失败")?;
        let codex2 = build_manifest(&dir_sync.codex_dir).context("同步后构建 .codex/ 清单失败")?;
        if claude2 != codex2 {
            bail!(
                "同步后校验失败：仍不一致（拒绝继续运行）: {}",
                project_root.display()
            );
        }
        dir_sync.synced = claude2;
        Ok(())
    }

    fn reconcile_md_files(&mut self) -> anyhow::Result<()> {
        let claude_md_entry = build_file_entry(&self.claude_md).context("读取 CLAUDE.md 失败")?;
        let agents_md_entry = build_file_entry(&self.agents_md).context("读取 AGENTS.md 失败")?;

        if claude_md_entry == agents_md_entry {
            // 两者相同（包括都不存在），无需同步
            self.synced_md = claude_md_entry;
            return Ok(());
        }

        match (&self.synced_md, &claude_md_entry, &agents_md_entry) {
            // CLAUDE.md 变化，AGENTS.md 未变
            (synced, a, b) if b == synced && a != synced => {
                match a {
                    Some(_) => {
                        info!(
                            project_root = %self.project_root.display(),
                            "CLAUDE.md 变化，同步到 AGENTS.md"
                        );
                        fs::copy(&self.claude_md, &self.agents_md)
                            .context("复制 CLAUDE.md -> AGENTS.md 失败")?;
                    }
                    None => {
                        info!(
                            project_root = %self.project_root.display(),
                            "CLAUDE.md 被删除，同步删除 AGENTS.md"
                        );
                        if self.agents_md.exists() {
                            fs::remove_file(&self.agents_md).context("删除 AGENTS.md 失败")?;
                        }
                    }
                }
                self.synced_md = claude_md_entry;
            }
            // AGENTS.md 变化，CLAUDE.md 未变
            (synced, a, b) if a == synced && b != synced => {
                match b {
                    Some(_) => {
                        info!(
                            project_root = %self.project_root.display(),
                            "AGENTS.md 变化，同步到 CLAUDE.md"
                        );
                        fs::copy(&self.agents_md, &self.claude_md)
                            .context("复制 AGENTS.md -> CLAUDE.md 失败")?;
                    }
                    None => {
                        info!(
                            project_root = %self.project_root.display(),
                            "AGENTS.md 被删除，同步删除 CLAUDE.md"
                        );
                        if self.claude_md.exists() {
                            fs::remove_file(&self.claude_md).context("删除 CLAUDE.md 失败")?;
                        }
                    }
                }
                self.synced_md = agents_md_entry;
            }
            // 两者都变化且不同，冲突
            _ => {
                bail!(
                    "检测到冲突：CLAUDE.md 与 AGENTS.md 同时修改且内容不一致（拒绝自动合并）: {}",
                    self.project_root.display()
                );
            }
        }

        Ok(())
    }
}

fn plan_actions(
    synced: &Manifest,
    claude: &Manifest,
    codex: &Manifest,
) -> anyhow::Result<Vec<Action>> {
    let mut keys = BTreeSet::<PathBuf>::new();
    keys.extend(synced.keys().cloned());
    keys.extend(claude.keys().cloned());
    keys.extend(codex.keys().cloned());

    let mut actions = Vec::<Action>::new();

    for key in keys {
        let s = synced.get(&key);
        let a = claude.get(&key);
        let b = codex.get(&key);

        if a == b {
            continue;
        }

        match s {
            Some(synced_entry) => {
                if a == Some(synced_entry) && b != Some(synced_entry) {
                    actions.push(Action {
                        src: Side::Codex,
                        dst: Side::Claude,
                        rel: key,
                        desired: b.cloned(),
                    });
                    continue;
                }
                if b == Some(synced_entry) && a != Some(synced_entry) {
                    actions.push(Action {
                        src: Side::Claude,
                        dst: Side::Codex,
                        rel: key,
                        desired: a.cloned(),
                    });
                    continue;
                }

                bail!(
                    "检测到冲突：同一路径两侧都偏离上次同步版本（拒绝自动合并）: {}\n- synced: {}\n- .claude: {}\n- .codex: {}",
                    key.display(),
                    describe_entry(s),
                    describe_entry(a),
                    describe_entry(b)
                );
            }
            None => match (a, b) {
                (Some(_), None) => actions.push(Action {
                    src: Side::Claude,
                    dst: Side::Codex,
                    rel: key,
                    desired: a.cloned(),
                }),
                (None, Some(_)) => actions.push(Action {
                    src: Side::Codex,
                    dst: Side::Claude,
                    rel: key,
                    desired: b.cloned(),
                }),
                _ => bail!(
                    "检测到冲突：同一路径两侧都存在且不一致（拒绝自动合并）: {}\n- .claude: {}\n- .codex: {}",
                    key.display(),
                    describe_entry(a),
                    describe_entry(b)
                ),
            },
        }
    }

    Ok(actions)
}

fn describe_entry(entry: Option<&Entry>) -> String {
    let Some(entry) = entry else {
        return "(不存在)".to_string();
    };
    match &entry.kind {
        EntryKind::Dir => format!("(目录 mode={:#o})", entry.mode),
        EntryKind::File { sha256 } => {
            format!("(文件 sha256={} mode={:#o})", hex32(sha256), entry.mode)
        }
    }
}

fn hex32(bytes: &[u8; 32]) -> String {
    const LUT: &[u8; 16] = b"0123456789abcdef";
    let mut out = [0u8; 64];
    for (i, b) in bytes.iter().enumerate() {
        out[i * 2] = LUT[(b >> 4) as usize];
        out[i * 2 + 1] = LUT[(b & 0xf) as usize];
    }
    String::from_utf8_lossy(&out).to_string()
}

fn apply_actions(claude_dir: &Path, codex_dir: &Path, actions: Vec<Action>) -> anyhow::Result<()> {
    let mut upserts: Vec<Action> = actions
        .iter()
        .cloned()
        .filter(|a| a.desired.is_some())
        .collect();
    let mut deletes: Vec<Action> = actions
        .into_iter()
        .filter(|a| a.desired.is_none())
        .collect();

    upserts.sort_by_key(|a| path_depth(&a.rel));
    deletes = filter_nested_deletes(deletes);
    deletes.sort_by_key(|a| std::cmp::Reverse(path_depth(&a.rel)));

    for action in upserts {
        apply_one(claude_dir, codex_dir, &action)?;
    }
    for action in deletes {
        apply_one(claude_dir, codex_dir, &action)?;
    }
    Ok(())
}

fn apply_one(claude_dir: &Path, codex_dir: &Path, action: &Action) -> anyhow::Result<()> {
    let (src_base, dst_base) = match (action.src, action.dst) {
        (Side::Claude, Side::Codex) => (claude_dir, codex_dir),
        (Side::Codex, Side::Claude) => (codex_dir, claude_dir),
        _ => bail!("非法同步方向"),
    };

    let dst_path = dst_base.join(&action.rel);
    match &action.desired {
        Some(entry) => {
            let src_path = src_base.join(&action.rel);
            apply_present(&src_path, &dst_path, entry).with_context(|| {
                format!("同步 {} -> {} 失败", src_path.display(), dst_path.display())
            })?;
        }
        None => {
            remove_any(&dst_path).with_context(|| format!("删除失败: {}", dst_path.display()))?;
        }
    }
    Ok(())
}

fn apply_present(src_path: &Path, dst_path: &Path, desired: &Entry) -> anyhow::Result<()> {
    match desired.kind {
        EntryKind::Dir => {
            ensure_dir(dst_path, desired.mode)?;
        }
        EntryKind::File { .. } => {
            if let Some(parent) = dst_path.parent() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("创建目录失败: {}", parent.display()))?;
            }
            if dst_path.exists() {
                let meta = fs::symlink_metadata(dst_path).context("读取 dst metadata 失败")?;
                if meta.file_type().is_symlink() {
                    bail!("dst 不允许是符号链接: {}", dst_path.display());
                }
                if meta.is_dir() {
                    fs::remove_dir_all(dst_path)
                        .with_context(|| format!("删除 dst 目录失败: {}", dst_path.display()))?;
                }
            }

            let src_meta = fs::symlink_metadata(src_path).context("读取 src metadata 失败")?;
            if src_meta.file_type().is_symlink() {
                bail!("src 不支持符号链接: {}", src_path.display());
            }
            if !src_meta.is_file() {
                bail!("src 不是文件: {}", src_path.display());
            }

            fs::copy(src_path, dst_path).context("复制文件内容失败")?;
            fs::set_permissions(dst_path, fs::Permissions::from_mode(desired.mode))
                .context("设置文件权限失败")?;
        }
    }
    Ok(())
}

fn filter_nested_deletes(mut deletes: Vec<Action>) -> Vec<Action> {
    let delete_set: BTreeSet<PathBuf> = deletes.iter().map(|a| a.rel.clone()).collect();
    deletes.retain(|a| {
        let mut cur = a.rel.as_path().parent();
        while let Some(p) = cur {
            if delete_set.contains(p) {
                return false;
            }
            cur = p.parent();
        }
        true
    });
    deletes
}

fn path_depth(path: &Path) -> usize {
    path.components().count()
}

fn ensure_is_dir(path: &Path) -> anyhow::Result<()> {
    let meta = fs::symlink_metadata(path)
        .with_context(|| format!("读取 metadata 失败: {}", path.display()))?;
    if meta.file_type().is_symlink() {
        bail!("不支持符号链接: {}", path.display());
    }
    if !meta.is_dir() {
        bail!("不是目录: {}", path.display());
    }
    Ok(())
}

fn ensure_dir(path: &Path, mode: u32) -> anyhow::Result<()> {
    if path.exists() {
        let meta = fs::symlink_metadata(path).context("读取目录 metadata 失败")?;
        if meta.file_type().is_symlink() {
            bail!("不支持符号链接: {}", path.display());
        }
        if meta.is_file() {
            fs::remove_file(path)
                .with_context(|| format!("删除同名文件失败: {}", path.display()))?;
            fs::create_dir_all(path)
                .with_context(|| format!("创建目录失败: {}", path.display()))?;
        } else if !meta.is_dir() {
            bail!("不支持的类型: {}", path.display());
        }
    } else {
        fs::create_dir_all(path).with_context(|| format!("创建目录失败: {}", path.display()))?;
    }
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).context("设置目录权限失败")?;
    Ok(())
}

fn remove_any(path: &Path) -> anyhow::Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let meta = fs::symlink_metadata(path).context("读取 metadata 失败")?;
    if meta.file_type().is_symlink() {
        bail!("不支持符号链接: {}", path.display());
    }
    if meta.is_dir() {
        fs::remove_dir_all(path).with_context(|| format!("删除目录失败: {}", path.display()))?;
        return Ok(());
    }
    if meta.is_file() {
        fs::remove_file(path).with_context(|| format!("删除文件失败: {}", path.display()))?;
        return Ok(());
    }
    bail!("不支持的文件类型: {}", path.display());
}

fn copy_tree(src: &Path, dst: &Path) -> anyhow::Result<()> {
    if dst.exists() {
        let meta = fs::symlink_metadata(dst).context("读取 dst metadata 失败")?;
        if meta.file_type().is_symlink() {
            bail!("dst 不允许是符号链接: {}", dst.display());
        }
        if meta.is_file() {
            fs::remove_file(dst)
                .with_context(|| format!("删除 dst 文件失败: {}", dst.display()))?;
        } else if meta.is_dir() {
            bail!("dst 已存在目录（不允许覆盖）: {}", dst.display());
        }
    }
    fs::create_dir_all(dst).with_context(|| format!("创建 dst 目录失败: {}", dst.display()))?;

    let src_manifest = build_manifest(src).context("构建 src 清单失败")?;
    for (rel, entry) in &src_manifest {
        let src_path = src.join(rel);
        let dst_path = dst.join(rel);
        match entry.kind {
            EntryKind::Dir => ensure_dir(&dst_path, entry.mode)?,
            EntryKind::File { .. } => apply_present(&src_path, &dst_path, entry)?,
        }
    }

    let dst_manifest = build_manifest(dst).context("构建 dst 清单失败")?;
    if src_manifest != dst_manifest {
        bail!("copy_tree 后校验失败：dst 与 src 不一致");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::Pair;

    fn write_file(path: &std::path::Path, content: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, content).unwrap();
    }

    #[test]
    fn creates_codex_from_claude_when_missing() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join(".claude")).unwrap();
        write_file(&root.join(".claude/a.txt"), "hello");

        let _pair = Pair::open_or_create(root.to_path_buf()).unwrap();

        assert_eq!(
            fs::read_to_string(root.join(".codex/a.txt")).unwrap(),
            "hello"
        );
    }

    #[test]
    fn reconciles_single_side_change() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join(".claude")).unwrap();
        write_file(&root.join(".claude/a.txt"), "v1");

        let mut pair = Pair::open_or_create(root.to_path_buf()).unwrap();

        write_file(&root.join(".claude/a.txt"), "v2");
        pair.reconcile().unwrap();
        assert_eq!(fs::read_to_string(root.join(".codex/a.txt")).unwrap(), "v2");

        write_file(&root.join(".codex/a.txt"), "v3");
        pair.reconcile().unwrap();
        assert_eq!(
            fs::read_to_string(root.join(".claude/a.txt")).unwrap(),
            "v3"
        );
    }

    #[test]
    fn fails_on_conflict_same_path_both_sides() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join(".claude")).unwrap();
        write_file(&root.join(".claude/a.txt"), "base");

        let mut pair = Pair::open_or_create(root.to_path_buf()).unwrap();

        write_file(&root.join(".claude/a.txt"), "left");
        write_file(&root.join(".codex/a.txt"), "right");

        let err = pair.reconcile().unwrap_err();
        let chain = err
            .chain()
            .map(|e| e.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(chain.contains("冲突"), "unexpected error chain: {chain}");
    }

    #[test]
    fn recreates_codex_dir_if_removed() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join(".claude")).unwrap();
        write_file(&root.join(".claude/a.txt"), "hello");

        let mut pair = Pair::open_or_create(root.to_path_buf()).unwrap();
        fs::remove_dir_all(root.join(".codex")).unwrap();
        pair.reconcile().unwrap();

        assert_eq!(
            fs::read_to_string(root.join(".codex/a.txt")).unwrap(),
            "hello"
        );
    }
}
