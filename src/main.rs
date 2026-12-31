mod cli;
use anyhow::Result;
use ash_cloud_protocol::{DEFAULT_TTL_SECONDS, MAX_TTL_SECONDS};
use clap::{Parser, Subcommand};
use cli::control;
use std::{net::Ipv4Addr, path::PathBuf};

#[derive(Parser)]
#[command(
    version,
    about = "Local-first Ash sharing, sites, files and collaboration"
)]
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
    /// Forward encrypted frames between a desktop and the trusted phone site.
    MobileRelay {
        #[arg(long, env = "ASH_CLOUD_MOBILE_RELAY_ORIGIN")]
        origin: String,
        #[arg(long, env = "ASH_CLOUD_MOBILE_ORIGIN")]
        client_origin: String,
    },
    /// Serve the trusted, connected phone client independently of the relay.
    MobileWeb {
        #[arg(long, env = "ASH_CLOUD_MOBILE_ORIGIN")]
        origin: String,
        #[arg(long, env = "ASH_CLOUD_MOBILE_RELAY_ORIGIN")]
        relay_origin: String,
        #[arg(long)]
        assets: PathBuf,
    },
    /// Start loopback HTTP and, when enabled, private-network HTTPS.
    Start {
        /// Bind HTTPS on this LAN IPv4 address in addition to loopback HTTP.
        #[arg(long, env = "ASH_CLOUD_LAN")]
        lan: Option<Ipv4Addr>,
    },
    /// Start in the background. Auto-detect a private LAN and show a pairing code.
    Up {
        /// Include the pairing QR even when stdout is redirected.
        #[arg(long)]
        qr: bool,
        /// Serve only on loopback, without discovery or pairing.
        #[arg(long, conflicts_with = "lan")]
        local: bool,
        /// Override automatic selection with a specific private IPv4 address.
        #[arg(long, env = "ASH_CLOUD_LAN")]
        lan: Option<Ipv4Addr>,
    },
    /// Replace the current pairing code for the running LAN server.
    Pair {
        /// Include the pairing QR even when stdout is redirected.
        #[arg(long)]
        qr: bool,
    },
    /// Inspect storage and manage paired devices on this installation.
    Admin {
        #[command(subcommand)]
        action: cli::admin::Admin,
    },
    /// Check the running service for this data directory.
    Status,
    /// Gracefully stop the service for this data directory.
    Down,
    /// Preview uninstall. Add --yes to stop this instance and remove the executable.
    Uninstall(cli::uninstall::Options),
    /// Print the administrator credential for the local installation.
    Token,
    /// Print the separate bootstrap credential for creating collaboration spaces.
    CollaborationToken,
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
        #[arg(long, default_value_t = DEFAULT_TTL_SECONDS as u32, value_parser = clap::value_parser!(u32).range(..=MAX_TTL_SECONDS))]
        ttl: u32,
    },
    /// Share a UTF-8 text or Markdown snapshot.
    Share {
        path: PathBuf,
        #[arg(long)]
        title: Option<String>,
        #[arg(long, default_value_t = DEFAULT_TTL_SECONDS as u32, value_parser = clap::value_parser!(u32).range(..=MAX_TTL_SECONDS))]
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
        Command::MobileRelay {
            origin,
            client_origin,
        } => {
            return ash_cloud_server::start_mobile_relay(args.port, origin, client_origin).await;
        }
        Command::MobileWeb {
            origin,
            relay_origin,
            assets,
        } => {
            return ash_cloud_server::start_mobile_web(args.port, origin, relay_origin, assets)
                .await;
        }
        Command::Up { lan, local, qr } => {
            let lan = match (lan, local) {
                (None, false) => Some(cli::lan::detect_lan()?),
                _ => lan,
            };
            return control::up(&dir, args.port, lan, qr).await;
        }
        Command::Pair { qr } => return control::pair(&dir, qr).await,
        Command::Admin { action } => action.execute(&dir).await?,
        Command::Status => return control::status(&dir).await,
        Command::Down => return control::down(&dir).await,
        Command::Uninstall(options) => return options.run(&dir).await,
        Command::CollaborationToken => {
            println!(
                "{}",
                std::fs::read_to_string(dir.join(ash_cloud_server::COLLABORATION_TOKEN))?.trim()
            );
            return Ok(());
        }
        Command::Token => {
            println!(
                "{}",
                std::fs::read_to_string(dir.join("admin.token"))?.trim()
            );
            return Ok(());
        }
        Command::Start { lan } => {
            return ash_cloud_server::start(&dir, lan, args.port).await;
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
