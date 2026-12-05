use std::path::{Path, PathBuf};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let bitcoind = std::env::var("BITCOIND").unwrap_or_else(|_| "bitcoind".to_string());
    let out = std::env::var("WON_REGTEST_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| won_regtest::default_output_dir());
    won_regtest::run_all(Path::new(&bitcoind), &out).await?;
    Ok(())
}
