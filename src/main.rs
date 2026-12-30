mod cli;
use anyhow::Result;
use ash_cloud::control;
use clap::{Parser, Subcommand};
use std::{net::Ipv4Addr, path::PathBuf};

#[derive(Parser)]
#[command(version, about = "Local-first Ash sharing, static sites and files")]
struct Args {
    #[arg(long, global = true, env = "ASH_CLOUD_DATA")]
    data_dir: Option<PathBuf>,
    /// Web UI and public Share port. The following port is for private Share.
    #[arg(long,global=true,default_value_t=8876,value_parser=clap::value_parser!(u16).range(1024..65535))]
    port: u16,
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
    },
    /// Run in the background until stopped. Use --lan to enable LAN discovery.
    Up {
        /// Bind HTTPS on this private IPv4 address.
        #[arg(long, env = "ASH_CLOUD_LAN")]
        lan: Option<Ipv4Addr>,
    },
    /// Check the running service for this data directory.
    Status,
    /// Gracefully stop the service for this data directory.
    Down,
    /// Print the administrator credential for the local installation.
    Token,
    /// Publish an HTML file or a static build directory from this machine.
    Publish {
        name: String,
        path: PathBuf,
        #[arg(long)]
        spa: bool,
        /// Allow a new revision of an existing site.
        #[arg(long)]
        update: bool,
    },
    /// Upload a private file and optionally generate a download link.
    Upload {
        path: PathBuf,
        #[arg(long)]
        share: bool,
        #[arg(long,default_value_t=604800,value_parser=clap::value_parser!(u32).range(..=31536000))]
        ttl: u32,
    },
    /// Share a UTF-8 text or Markdown snapshot.
    Share {
        path: PathBuf,
        #[arg(long)]
        title: Option<String>,
        #[arg(long,default_value_t=604800,value_parser=clap::value_parser!(u32).range(..=31536000))]
        ttl: u32,
    },
}
#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let dir = match args.data_dir {
        Some(dir) => dir,
        None => control::default_dir()?,
    };
    let local = || cli::Local::new(&dir, args.port);
    let value = match args.command {
        Command::Up { lan } => return control::up(&dir, args.port, lan).await,
        Command::Status => return control::status(&dir).await,
        Command::Down => return control::down(&dir).await,
        Command::Token => {
            println!(
                "{}",
                std::fs::read_to_string(dir.join("admin.token"))?.trim()
            );
            return Ok(());
        }
        Command::Start { lan } => {
            return ash_cloud::server::start(&dir, lan, args.port).await;
        }
        Command::Publish {
            name,
            path,
            spa,
            update,
        } => local()?.publish(&name, &path, spa, update).await?,
        Command::Share { path, title, ttl } => local()?.share(&path, title, ttl).await?,
        Command::Upload { path, share, ttl } => local()?.upload(&path, share, ttl).await?,
    };
    println!("{}", serde_json::to_string_pretty(&value)?);
    Ok(())
}
