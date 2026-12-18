#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    spine_cli::cli_main().await
}
