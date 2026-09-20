use clap::Parser;

#[derive(Parser)]
#[command(name = "byron", about = "Byron canon CLI (M0)")]
struct Cli {}

fn main() -> anyhow::Result<()> {
    let _cli = Cli::parse();
    Ok(())
}
