use butler_agent::program::Programs;
use butler_protocol::{DeviceId, ProjectId};
use butler_server::{Hub, Store, listen, router, store::now};
use clap::{Parser, Subcommand};
use std::{
    error::Error,
    fs::File,
    net::{IpAddr, SocketAddr},
    path::PathBuf,
};
use uuid::Uuid;

/// Runs Butler's agents on this computer, for apps that connect to it.
#[derive(Parser)]
#[command(version)]
struct Arguments {
    /// Where the server keeps its records.
    #[arg(long, env = "BUTLER_SERVER_DATA", global = true)]
    data: Option<PathBuf>,
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Start the server.
    Serve {
        /// This computer's Tailscale address lets your other devices in.
        #[arg(long, default_value_t = listen::DEFAULT)]
        address: IpAddr,
        #[arg(long, default_value_t = 4100)]
        port: u16,
        /// What apps call this server.
        #[arg(long)]
        name: Option<String>,
        /// Listen on an address that other people may reach. The connection is
        /// not encrypted, and whoever gets in can run commands here.
        #[arg(long)]
        allow_any_address: bool,
    },
    /// Make a code that lets one device in. It works once, for ten minutes.
    Pair,
    /// List the devices that have access.
    Devices,
    /// Take a device's access away.
    Revoke { device: Uuid },
    /// The folders that agents may be started in.
    #[command(subcommand)]
    Project(ProjectAction),
}

#[derive(Subcommand)]
enum ProjectAction {
    Add {
        folder: PathBuf,
        #[arg(long)]
        name: Option<String>,
    },
    List,
    Remove {
        project: Uuid,
    },
}

fn main() -> Result<(), Box<dyn Error>> {
    let arguments = Arguments::parse();
    let folder = match arguments.data {
        Some(folder) => folder,
        None => std::env::home_dir()
            .ok_or("Say where to keep the records with --data.")?
            .join(".local/share/butler-server"),
    };
    let store = Store::open(&folder)?;
    match arguments.action {
        Action::Serve {
            address,
            port,
            name,
            allow_any_address,
        } => {
            if !allow_any_address && !listen::is_private(address) {
                return Err(format!(
                    "{address} may be reached by other people. Use this computer's Tailscale \
                     address, or add --allow-any-address if something in front encrypts it."
                )
                .into());
            }
            tracing_subscriber::fmt().init();
            // Two servers on the same records would each run the agents.
            let lock = File::create(folder.join("server.lock"))?;
            lock.try_lock()
                .map_err(|_| "A server is already running with these records.")?;
            let name = name.unwrap_or_else(host_name);
            butler_agent::session::runtime()?.block_on(serve(
                store,
                folder,
                SocketAddr::new(address, port),
                name,
            ))?;
            drop(lock);
        }
        Action::Pair => {
            println!("{}", store.new_code(now())?);
            eprintln!("Type this code in the app within ten minutes. It works once.");
        }
        Action::Devices => {
            for device in store.devices()? {
                let seen = i64::try_from(device.seen_at_millis)
                    .ok()
                    .and_then(|at| jiff::Timestamp::from_millisecond(at).ok())
                    .map(|at| at.strftime("%Y-%m-%d %H:%M UTC").to_string())
                    .unwrap_or_default();
                println!("{}  last connected {seen}  {}", device.id, device.name);
            }
        }
        Action::Revoke { device } => store.revoke(DeviceId(device))?,
        Action::Project(ProjectAction::Add { folder, name }) => {
            let project = store.add_project(&folder, name.as_deref())?;
            println!("{}  {}", project.id, project.name);
        }
        Action::Project(ProjectAction::List) => {
            for (project, folder) in store.projects()? {
                println!("{}  {}  {}", project.id, project.name, folder.display());
            }
        }
        Action::Project(ProjectAction::Remove { project }) => {
            store.remove_project(ProjectId(project))?;
        }
    }
    Ok(())
}

async fn serve(
    store: Store,
    folder: PathBuf,
    address: SocketAddr,
    name: String,
) -> Result<(), Box<dyn Error>> {
    let hub = Hub::start(store, Programs::default(), &folder)?;
    let listener = tokio::net::TcpListener::bind(address).await?;
    tracing::info!(address = %listener.local_addr()?, "ready");
    tokio::select! {
        ended = axum::serve(listener, router(hub.clone(), &name)) => ended?,
        () = asked_to_stop() => tracing::info!("stopping"),
    }
    hub.stop().await;
    Ok(())
}

async fn asked_to_stop() {
    let typed = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let asked = async {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(_) => std::future::pending().await,
        }
    };
    #[cfg(not(unix))]
    let asked = std::future::pending();
    tokio::select! { () = typed => {}, () = asked => {} }
}

fn host_name() -> String {
    std::fs::read_to_string("/etc/hostname")
        .map(|name| name.trim().to_owned())
        .ok()
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Butler server".into())
}
