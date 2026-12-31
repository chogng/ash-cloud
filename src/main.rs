mod cli;
use anyhow::Result;
use ash_cloud_protocol::{DEFAULT_TTL_SECONDS, MAX_TTL_SECONDS};
use clap::{Parser, Subcommand};
use cli::control;
use std::{net::Ipv4Addr, path::PathBuf, process::ExitCode};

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
    command: Action,
}
#[derive(Subcommand)]
enum Action {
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
    /// Connect devices to a Cloud account and run commands through Cloud without SSH.
    Device {
        #[command(subcommand)]
        action: cli::device::DeviceCommand,
    },
    /// Open an interactive login using the system SSH client.
    Ssh {
        /// SSH config alias or [user@]hostname.
        host: String,
    },
    /// Check an SSH host or test a local Git snapshot on it.
    Remote {
        #[command(subcommand)]
        action: cli::remote::Remote,
    },
    #[command(flatten)]
    Local(Command),
}

#[derive(Subcommand)]
enum Command {
    /// Start loopback HTTP and, when enabled, private-network HTTPS.
    Start {
        /// Bind HTTPS on this LAN IPv4 address in addition to loopback HTTP.
        #[arg(long, env = "ASH_CLOUD_LAN")]
        lan: Option<Ipv4Addr>,
        /// Detect a private LAN on each service start.
        #[arg(long, conflicts_with = "lan")]
        auto_lan: bool,
    },
    /// Start in the background. Auto-detect a private LAN and show a pairing code.
    Up {
        /// Include the pairing QR even when stdout is redirected.
        #[arg(long)]
        qr: bool,
        /// Do not issue a pairing code on startup.
        #[arg(long, conflicts_with = "qr")]
        no_pair: bool,
        /// Serve only on loopback, without discovery or pairing.
        #[arg(long, conflicts_with = "lan")]
        local: bool,
        /// Override automatic selection with a specific private IPv4 address.
        #[arg(long, env = "ASH_CLOUD_LAN")]
        lan: Option<Ipv4Addr>,
    },
    /// Replace the current pairing code for the running LAN server.
    Pair {
        /// Issue a device-only invite for this Cloud account instead of a content invite.
        #[arg(long, requires = "name", conflicts_with = "qr")]
        account: Option<String>,
        /// Unique device name within the account, for example mac or win.
        #[arg(long, requires = "account")]
        name: Option<String>,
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
    /// Check for or install a stable Ash Cloud release.
    Update(cli::update::Options),
    /// Manage the Linux systemd user service.
    #[cfg(target_os = "linux")]
    Service {
        #[command(subcommand)]
        action: cli::service::Action,
    },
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
fn main() -> Result<ExitCode> {
    // Windows otherwise passes redirected CLI pipes to the long-lived server,
    // even when its own stdout and stderr are directed to service.log.
    #[cfg(windows)]
    ash_process_hardening::initialize()?;
    let args = Args::parse();
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    // SSH commands never need a Cloud installation, its tokens or its listeners.
    let code = match args.command {
        Action::MobileRelay {
            origin,
            client_origin,
        } => {
            tokio::runtime::Runtime::new()?.block_on(ash_cloud_server::start_mobile_relay(
                args.port,
                origin,
                client_origin,
            ))?;
            return Ok(ExitCode::SUCCESS);
        }
        Action::MobileWeb {
            origin,
            relay_origin,
            assets,
        } => {
            tokio::runtime::Runtime::new()?.block_on(ash_cloud_server::start_mobile_web(
                args.port,
                origin,
                relay_origin,
                assets,
            ))?;
            return Ok(ExitCode::SUCCESS);
        }
        Action::Device { action } => action.run(args.data_dir)?,
        Action::Ssh { host } => cli::remote::login(&host)?,
        Action::Remote { action } => action.run()?,
        Action::Local(command) => {
            local_command(command, args.data_dir, args.port)?;
            return Ok(ExitCode::SUCCESS);
        }
    };
    // Windows process codes such as 0xC0000000 must not truncate to success on Unix.
    Ok(match u8::try_from(code) {
        Ok(code) => ExitCode::from(code),
        Err(_) => {
            eprintln!("Remote process exited with code {code} (0x{code:08x})");
            ExitCode::FAILURE
        }
    })
}

#[tokio::main]
async fn local_command(command: Command, data_dir: Option<PathBuf>, port: u16) -> Result<()> {
    let dir = match data_dir {
        Some(dir) => dir,
        None => control::default_dir()?,
    };
    let local = || cli::Local::new(&dir, port);
    let value = match command {
        Command::Up {
            lan,
            local,
            qr,
            no_pair,
        } => {
            let lan = match (lan, local) {
                (None, false) => Some(cli::lan::detect_lan()?),
                _ => lan,
            };
            return control::up(&dir, port, lan, (!no_pair).then_some(qr)).await;
        }
        Command::Pair { qr, account, name } => {
            if let Some((account, name)) = account.zip(name) {
                return control::pair_device(
                    &dir,
                    ash_cloud_protocol::execution::Enrollment { account, name },
                )
                .await;
            }
            return control::pair(&dir, qr).await;
        }
        Command::Admin { action } => action.execute(&dir).await?,
        Command::Status => return control::status(&dir).await,
        Command::Down => return control::down(&dir).await,
        Command::Update(options) => return options.run(&dir).await,
        #[cfg(target_os = "linux")]
        Command::Service { action } => return action.run(&dir, port).await,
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
        Command::Start { lan, auto_lan } => {
            let lan = if auto_lan {
                Some(cli::lan::detect_lan()?)
            } else {
                lan
            };
            return ash_cloud_server::start(&dir, lan, port).await;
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
