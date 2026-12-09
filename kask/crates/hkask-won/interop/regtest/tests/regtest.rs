use std::path::{Path, PathBuf};

#[tokio::test]
async fn regtest_settlement_suite() {
    if std::env::var("WON_REGTEST").as_deref() != Ok("1") {
        eprintln!("WON_REGTEST not set; skipping regtest settlement suite");
        return;
    }
    let bitcoind = std::env::var("BITCOIND").unwrap_or_else(|_| "bitcoind".to_string());
    let out = std::env::var("WON_REGTEST_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| won_regtest::default_output_dir());
    won_regtest::run_all(Path::new(&bitcoind), &out)
        .await
        .expect("regtest settlement suite");
}
