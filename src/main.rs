mod mirror;

use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context;
use clap::{Parser, Subcommand};
use tracing_subscriber::EnvFilter;

#[derive(Parser, Debug)]
#[command(name = "agent-config-sync", version)]
#[command(about = "当目录存在 .claude/ 时，同级镜像 .codex/，并保持双向严格同步")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// 监听 root 下的所有工程目录，并同步所有 .claude/ <-> .codex/
    Run {
        /// 扫描与监听的根目录（必须显式指定）
        #[arg(long)]
        root: PathBuf,

        /// 事件防抖（毫秒）
        #[arg(long, default_value_t = 300)]
        debounce_ms: u64,
    },

    /// 仅做一次扫描与一致性校验（不启动监听）
    Doctor {
        /// 扫描的根目录（必须显式指定）
        #[arg(long)]
        root: PathBuf,
    },
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .with_target(false)
        .init();

    let cli = Cli::parse();

    match cli.command {
        Command::Run { root, debounce_ms } => {
            mirror::daemon::run(root, Duration::from_millis(debounce_ms))
                .context("agent-config-sync 运行失败")
        }
        Command::Doctor { root } => mirror::doctor::run(root).context("agent-config-sync doctor 失败"),
    }
}
