//! EtchRay Farm server.
//!
//! Owns the machines, the queues and the jobs, and serves the farm console. The desktop app sends
//! designs here; the browser watches and runs them. Every job is started by a person, never by a
//! client disconnecting or a queue reaching the front on its own.

mod api;
mod audit;
mod auth;
mod config;
mod farm;
mod import;
mod mcp;
mod plans;
mod real;
mod store;
mod tls;
mod users;

use api::{AppState, WebInfo};
use audit::Audit;
use auth::Auth;
use config::Config;
use farm::Farm;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use users::Users;

const DEFAULT_DATA: &str = "etchray-data";

fn main() {
    let mut options = Options::default();
    if let Err(error) = options.parse(std::env::args().skip(1)) {
        eprintln!("etchrayd: {error}");
        std::process::exit(2);
    }
    if options.help {
        print_help();
        return;
    }
    if options.version {
        println!("etchrayd {}", env!("CARGO_PKG_VERSION"));
        return;
    }

    let data = options
        .data
        .clone()
        .or_else(|| std::env::var_os("ETCHRAY_DATA").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from(DEFAULT_DATA));

    if let Err(error) = run(options, data) {
        eprintln!("etchrayd: {error}");
        std::process::exit(1);
    }
}

fn run(mut options: Options, data: PathBuf) -> Result<(), String> {
    std::fs::create_dir_all(&data).map_err(|e| format!("cannot create {}: {e}", data.display()))?;
    let (config, config_path) = config::load_or_create(&data)?;
    let bind = std::env::var("ETCHRAY_BIND").ok().filter(|b| !b.trim().is_empty()).unwrap_or_else(|| config.server.bind.clone());

    if options.healthcheck {
        return healthcheck(&bind);
    }

    let users = Arc::new(Users::load_or_new(&data)?);
    if let Some(username) = options.reset_admin.take() {
        // Recovery path: the daemon must be stopped, or it would write its in-memory copy back.
        return reset_admin(&users, &username);
    }
    let audit = Arc::new(Audit::open(&data)?);
    let fresh = users.is_empty();
    let bootstrap = if fresh { Some(bootstrap_token(&data)?) } else { None };
    if !fresh && data.join("admin-token").exists() {
        eprintln!("etchrayd: accounts exist, so admin-token is ignored; use --reset-admin <username> if you are locked out");
    }
    let config_store = Arc::new(config::ConfigStore::new(config_path.clone(), config.clone()));
    // The database is a cache of the farm state; if it cannot be opened, the farm still runs and
    // simply forgets its queues on a restart, so this is never fatal.
    let store = match store::Store::open(&data) {
        Ok(store) => Some(Arc::new(store)),
        Err(error) => {
            eprintln!("etchrayd: persistence disabled: {error}");
            None
        }
    };
    let plans = Arc::new(plans::Plans::new(&data, store.clone())?);
    let auth = Arc::new(Auth::new(
        users.clone(),
        bootstrap.as_ref().map(|b| b.token.clone()),
        Some(data.join("admin-token")),
        config.auth.cookie_hours,
        config.server.secure_cookies,
    ));

    let tls = Arc::new(tls::Tls::new(&data));
    let upstream = std::env::var("ETCHRAY_UPSTREAM").ok().filter(|value| !value.trim().is_empty()).unwrap_or_else(|| "127.0.0.1:8788".into());
    let tls_config = config_store.tls();
    if tls_config.https
        && let Err(error) = tls.ensure_cert(&tls_config.hostname)
    {
        eprintln!("etchrayd: {error}");
    }
    if let Err(error) = tls.write_caddyfile(&tls_config, &upstream) {
        eprintln!("etchrayd: {error}");
    }

    let web = find_web_dir(options.web_dir);
    init_logging();

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("etchrayd")
        .build()
        .map_err(|e| format!("cannot start the async runtime: {e}"))?;
    runtime.block_on(serve(config, bind, auth, users, audit, config_store, plans, store, tls, upstream, bootstrap, web))
}

/// The one-time credential printed at first start, which creates the first admin account.
struct Bootstrap {
    token: String,
    from_env: bool,
}

#[allow(clippy::too_many_arguments)]
async fn serve(
    config: Config,
    bind: String,
    auth: Arc<Auth>,
    users: Arc<Users>,
    audit: Arc<Audit>,
    config_store: Arc<config::ConfigStore>,
    plans: Arc<plans::Plans>,
    store: Option<Arc<store::Store>>,
    tls: Arc<tls::Tls>,
    upstream: String,
    bootstrap: Option<Bootstrap>,
    web: Option<PathBuf>,
) -> Result<(), String> {
    let farm = Farm::start(config.machines.clone(), bind.clone(), config.server.public_url.clone(), store);
    let persist = farm.clone();
    let state = AppState {
        farm,
        auth,
        users,
        audit,
        config: config_store.clone(),
        plans,
        tls,
        upstream,
        web: WebInfo { dir: web.clone() },
    };
    let app = api::router(state);

    let listener = tokio::net::TcpListener::bind(&bind).await.map_err(|e| format!("cannot listen on {bind}: {e}"))?;
    banner(&config, config_store.path(), &bind, bootstrap.as_ref(), web.as_deref());

    let result = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(shutdown_signal())
        .await;
    // The periodic snapshot runs every two seconds; this last write keeps a shutdown from losing
    // the most recent change.
    persist.persist();
    result.map_err(|e| format!("server stopped: {e}"))
}

fn banner(config: &Config, config_path: &Path, bind: &str, bootstrap: Option<&Bootstrap>, web: Option<&Path>) {
    let host = connect_host(bind).map(|ip| ip.to_string()).unwrap_or_else(|| "localhost".into());
    let port = bind.rsplit_once(':').map(|(_, p)| p).unwrap_or("8788");
    let base = config.server.public_url.clone().unwrap_or_else(|| format!("http://{host}:{port}"));
    println!("EtchRay Farm {}", env!("CARGO_PKG_VERSION"));
    println!("  config    {}", config_path.display());
    match web {
        Some(dir) => println!("  console   {dir}", dir = dir.display()),
        None => println!("  console   not built (run `npm run build` in web/, or use the Docker image)"),
    }
    match bootstrap {
        Some(entry) if entry.from_env => {
            println!("  address   {base}");
            println!("  setup     create the admin account with the token from ETCHRAY_TOKEN");
        }
        Some(entry) => {
            println!("  address   {base}/?token={}", entry.token);
            println!("  token     {}", entry.token);
            println!("  setup     open the address to create the admin account");
        }
        None => println!("  address   {base}"),
    }
    let names: Vec<&str> = config.machines.iter().map(|m| m.name.as_str()).collect();
    println!("  machines  {}", names.join(", "));
}

/// Recovery: resets a password and prints it. The daemon must be stopped first, because it keeps
/// the accounts in memory and would overwrite the file on its next change.
fn reset_admin(users: &Users, username: &str) -> Result<(), String> {
    if users.is_empty() {
        return Err("there are no accounts yet; start the server and use the bootstrap token".into());
    }
    let password = format!("{}{}", &uuid::Uuid::new_v4().simple().to_string()[..16], &uuid::Uuid::new_v4().simple().to_string()[..8]);
    users.reset_password(username, &password)?;
    println!("Password for {username:?} reset to: {password}");
    println!("Start etchrayd again and sign in; change the password from the console.");
    Ok(())
}

/// The one-time token for first start: from `ETCHRAY_TOKEN`, or the one in `admin-token`, or a
/// fresh one written there. Only used while the farm has no accounts.
fn bootstrap_token(data: &Path) -> Result<Bootstrap, String> {
    if let Ok(token) = std::env::var("ETCHRAY_TOKEN") {
        let token = token.trim().to_string();
        if !token.is_empty() {
            return Ok(Bootstrap { token, from_env: true });
        }
    }
    let path = data.join("admin-token");
    if let Ok(text) = std::fs::read_to_string(&path) {
        let token = text.trim().to_string();
        if !token.is_empty() {
            return Ok(Bootstrap { token, from_env: false });
        }
    }
    let token = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
    config::write_private(&path, &format!("{token}\n")).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    println!("Admin token written to {}", path.display());
    Ok(Bootstrap { token, from_env: false })
}

fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).with_target(false).try_init();
}

fn find_web_dir(explicit: Option<PathBuf>) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(dir) = explicit {
        candidates.push(dir);
    }
    if let Some(dir) = std::env::var_os("ETCHRAY_WEB") {
        candidates.push(PathBuf::from(dir));
    }
    candidates.push(PathBuf::from("/app/web"));
    candidates.push(PathBuf::from("web/dist"));
    if let Ok(executable) = std::env::current_exe()
        && let Some(dir) = executable.parent()
    {
        candidates.push(dir.join("web"));
        candidates.push(dir.join("../web/dist"));
    }
    candidates.into_iter().find(|dir| dir.join("index.html").is_file())
}

fn healthcheck(bind: &str) -> Result<(), String> {
    let address: SocketAddr = bind.parse().map_err(|_| format!("invalid bind address {bind:?}"))?;
    let target = SocketAddr::new(connect_host(bind).unwrap_or(address.ip()), address.port());
    let mut stream = TcpStream::connect_timeout(&target, Duration::from_secs(2)).map_err(|e| format!("cannot reach {target}: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    stream
        .write_all(b"GET /healthz HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .map_err(|e| format!("cannot send health check: {e}"))?;
    let mut response = String::new();
    stream.read_to_string(&mut response).map_err(|e| format!("cannot read health check: {e}"))?;
    if response.starts_with("HTTP/1.1 200") || response.starts_with("HTTP/1.0 200") {
        Ok(())
    } else {
        Err(format!("health check failed: {}", response.lines().next().unwrap_or("no response")))
    }
}

/// Loopback when the bind address is a wildcard, otherwise the address itself.
fn connect_host(bind: &str) -> Option<IpAddr> {
    let address: SocketAddr = bind.parse().ok()?;
    Some(if address.ip().is_unspecified() {
        if address.is_ipv4() { IpAddr::V4(Ipv4Addr::LOCALHOST) } else { IpAddr::V6(Ipv6Addr::LOCALHOST) }
    } else {
        address.ip()
    })
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut signal) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            signal.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

#[derive(Default)]
struct Options {
    data: Option<PathBuf>,
    web_dir: Option<PathBuf>,
    reset_admin: Option<String>,
    healthcheck: bool,
    help: bool,
    version: bool,
}

impl Options {
    fn parse(&mut self, mut args: impl Iterator<Item = String>) -> Result<(), String> {
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--data" => self.data = Some(PathBuf::from(next_value(&mut args, "--data")?)),
                "--web-dir" => self.web_dir = Some(PathBuf::from(next_value(&mut args, "--web-dir")?)),
                "--reset-admin" => self.reset_admin = Some(next_value(&mut args, "--reset-admin")?),
                "--healthcheck" => self.healthcheck = true,
                "--help" | "-h" => self.help = true,
                "--version" | "-V" => self.version = true,
                other => return Err(format!("unknown argument {other:?}; try --help")),
            }
        }
        Ok(())
    }
}

fn next_value(args: &mut impl Iterator<Item = String>, flag: &str) -> Result<String, String> {
    args.next().ok_or_else(|| format!("{flag} needs a value"))
}

fn print_help() {
    println!(
        "EtchRay Farm server {version}

Usage: etchrayd [options]

  --data DIR        Data folder (config, token, jobs). Default: $ETCHRAY_DATA or ./etchray-data
  --web-dir DIR     Built web console to serve. Default: $ETCHRAY_WEB, /app/web, or web/dist
  --reset-admin USER
                    Reset a user's password and print it, then exit. Stop the server first.
  --healthcheck     Check a running server and exit (for Docker health checks)
  --version         Print the version
  --help            This text

Environment: ETCHRAY_DATA, ETCHRAY_WEB, ETCHRAY_BIND, ETCHRAY_TOKEN, RUST_LOG

The config lives in <data>/config.toml and starts with no machines; add them in the console or in
the file. Queues, history and plans live in <data>/etchray.db across restarts. On first start the
console asks for the admin token (printed above, or in <data>/admin-token) and creates the first
admin account. After that the token is disabled; recovery is --reset-admin.",
        version = env!("CARGO_PKG_VERSION")
    );
}
