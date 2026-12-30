use anyhow::Result;
use clap::{Parser, Subcommand};
use std::{net::Ipv4Addr, path::PathBuf};

#[derive(Parser)]
#[command(version, about = "Local-first Ash sharing, static sites and files")]
struct Args {
    #[arg(long, global = true, default_value = "data", env = "ASH_CLOUD_DATA")]
    data_dir: PathBuf,
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    /// Start loopback HTTP and, when enabled, private-network HTTPS.
    Start {
        /// Bind HTTPS on this LAN IPv4 address in addition to loopback HTTP.
        #[arg(long, env = "ASH_CLOUD_LAN")]
        lan: Option<Ipv4Addr>,
        /// Web UI and public Share port. The following port is for private Share.
        #[arg(long,default_value_t=8876,value_parser=clap::value_parser!(u16).range(1024..65535))]
        port: u16,
    },
    /// Print the administrator credential for the local installation.
    Token,
}
#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    match args.command {
        Command::Token => println!(
            "{}",
            std::fs::read_to_string(args.data_dir.join("admin.token"))?.trim()
        ),
        Command::Start { lan, port } => ash_cloud::server::start(&args.data_dir, lan, port).await?,
    }
    Ok(())
}
