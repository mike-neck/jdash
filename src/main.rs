mod maven;

use anyhow::{Context, Result};
use clap::Parser;
use std::path::PathBuf;
use std::process::Stdio;
use tokio::io::{self, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

#[derive(Parser, Debug)]
#[command(author, version, about, long_about = None)]
struct Args {
    /// Maven 座標を追加してダウンロードします (例: "org.slf4j:slf4j-api:2.0.7")
    #[arg(short, long)]
    add: Vec<String>,
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();

    if !args.add.is_empty() {
        let cache_dir = std::env::var("JDASH_CACHES_DIR")
            .map(PathBuf::from)
            .or_else(|_| {
                dirs::home_dir()
                    .map(|h| h.join(".jdash").join("caches"))
                    .context("ホームディレクトリが見つかりません")
            })?;

        let resolver = maven::resolver::Resolver::new(cache_dir);

        for coord_str in args.add {
            let coord: maven::coordinate::MavenCoordinate = coord_str.parse()?;
            resolver.resolve(&coord).await?;
        }
    }

    // 1. JShell プロセスの起動
    let mut child = Command::new("jshell")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("jshell の起動に失敗しました。パスが通っているか確認してください。")?;

    let mut stdin = child.stdin.take().expect("Failed to open stdin");
    let mut stdout = child.stdout.take().expect("Failed to open stdout");
    let mut stderr = child.stderr.take().expect("Failed to open stderr");
    let mut user_stdin = io::stdin();

    println!("Jdash: JShell を起動しました。");

    let mut stdout_buf = [0u8; 1024];
    let mut stderr_buf = [0u8; 1024];
    let mut stdin_buf = [0u8; 1024];

    // 2. 双方向通信のループ
    loop {
        tokio::select! {
            // JShell からの標準出力をユーザーに表示
            result = stdout.read(&mut stdout_buf) => {
                match result {
                    Ok(0) => break, // stdout 終了
                    Ok(n) => {
                        io::stdout().write_all(&stdout_buf[..n]).await?;
                        io::stdout().flush().await?;
                    }
                    Err(e) => eprintln!("stdout error: {}", e),
                }
            }
            // JShell からの標準エラー出力をユーザーに表示
            result = stderr.read(&mut stderr_buf) => {
                match result {
                    Ok(0) => {}, // stderr 終了
                    Ok(n) => {
                        io::stderr().write_all(&stderr_buf[..n]).await?;
                        io::stderr().flush().await?;
                    }
                    Err(e) => eprintln!("stderr error: {}", e),
                }
            }
            // ユーザーからの入力を JShell の標準入力に転送
            result = user_stdin.read(&mut stdin_buf) => {
                match result {
                    Ok(0) => {
                        // stdin 終了。明示的に閉じたいが、ここではループを抜ける
                        break;
                    }
                    Ok(n) => {
                        stdin.write_all(&stdin_buf[..n]).await?;
                        stdin.flush().await?;
                    }
                    Err(e) => eprintln!("stdin error: {}", e),
                }
            }
            // プロセスの終了を検知
            status = child.wait() => {
                let status = status?;
                if !status.success() {
                    eprintln!("jshell が異常終了しました: {}", status);
                }
                break;
            }
        }
    }

    println!("Jdash: JShell を終了します。");
    Ok(())
}
