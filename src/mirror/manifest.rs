use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use sha2::{Digest, Sha256};
use walkdir::WalkDir;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EntryKind {
    File { sha256: [u8; 32] },
    Dir,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub kind: EntryKind,
    pub mode: u32,
}

pub type Manifest = BTreeMap<PathBuf, Entry>;

pub fn build_manifest(base: &Path) -> anyhow::Result<Manifest> {
    let mut manifest = BTreeMap::<PathBuf, Entry>::new();

    let walker = WalkDir::new(base)
        .follow_links(false)
        .min_depth(1)
        .into_iter();
    for entry in walker {
        let entry = entry.context("遍历目录失败")?;
        let path = entry.path();
        let rel = path
            .strip_prefix(base)
            .context("计算相对路径失败")?
            .to_path_buf();

        let file_type = entry.file_type();
        if file_type.is_symlink() {
            // 跳过符号链接（如 .claude/debug/latest）
            continue;
        }

        let meta = std::fs::symlink_metadata(path).context("读取 metadata 失败")?;
        let mode = meta.permissions().mode();

        if file_type.is_dir() {
            manifest.insert(
                rel,
                Entry {
                    kind: EntryKind::Dir,
                    mode,
                },
            );
            continue;
        }

        if file_type.is_file() {
            let sha256 = sha256_file(path)?;
            manifest.insert(
                rel,
                Entry {
                    kind: EntryKind::File { sha256 },
                    mode,
                },
            );
            continue;
        }

        bail!("不支持的文件类型: {}", path.display());
    }

    Ok(manifest)
}

pub fn build_file_entry(path: &Path) -> anyhow::Result<Option<Entry>> {
    if !path.exists() {
        return Ok(None);
    }
    let meta = std::fs::symlink_metadata(path)
        .with_context(|| format!("读取 metadata 失败: {}", path.display()))?;
    if meta.file_type().is_symlink() {
        bail!("不支持符号链接: {}", path.display());
    }
    if !meta.is_file() {
        bail!("不是文件: {}", path.display());
    }
    let mode = meta.permissions().mode();
    let sha256 = sha256_file(path)?;
    Ok(Some(Entry {
        kind: EntryKind::File { sha256 },
        mode,
    }))
}

fn sha256_file(path: &Path) -> anyhow::Result<[u8; 32]> {
    let mut file = File::open(path).with_context(|| format!("打开文件失败: {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 1024 * 64];
    loop {
        let n = file
            .read(&mut buf)
            .with_context(|| format!("读取文件失败: {}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let out = hasher.finalize();
    Ok(out.into())
}
