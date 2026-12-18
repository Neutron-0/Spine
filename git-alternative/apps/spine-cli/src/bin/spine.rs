#[tokio::main]
async fn main() -> anyhow::Result<()> {
    spine_cli::cli_main().await
}
