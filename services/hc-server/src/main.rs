use std::{
    env,
    error::Error,
    io,
    path::{Path, PathBuf},
};

use hc_server::{
    ai::Model,
    api::Services,
    config::{Config, Overrides, PidFile},
    market::{Market, Urls},
    store::Store,
};

#[tokio::main]
async fn main() {
    if let Err(error) = run().await {
        // The admin app reads this line from the log when a start fails.
        eprintln!("hc-server: {error}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), Box<dyn Error>> {
    // The admin app starts the server with HC_LOG, so everything printed,
    // errors included, lands in its log view.
    if let Some(path) = env::var_os("HC_LOG") {
        hc_server::logfile::redirect(Path::new(&path))?;
    }
    let data = PathBuf::from(env::var_os("HC_DATA").unwrap_or_else(|| "data".into()));
    std::fs::create_dir_all(&data)?;
    let config = Config::load_or_create(&data).map_err(io::Error::other)?;
    let resolved = hc_server::config::resolve(&data, &config, &Overrides::from_env())
        .map_err(io::Error::other)?;
    let model = match resolved.ai {
        Some((base_url, name, key)) => {
            println!("AI model: {name}");
            println!("AI protocol: {:?}", config.ai.protocol);
            Some(
                Model::new(&base_url, &name, (!key.is_empty()).then_some(key))?
                    .with_protocol(config.ai.protocol),
            )
        }
        None => {
            println!(
                "AI model: none (edit {} or set HC_AI_BASE_URL and HC_AI_MODEL)",
                data.join("config.json").display()
            );
            None
        }
    };
    let services = Services::new(
        Store::open(&data.join("hcapp.sqlite"))?,
        Market::new(Urls::default())?,
        model,
    )
    .with_ticks(&data)?;
    let sync = services.sync.clone();
    let app = hc_server::app(&resolved.token, services)?;
    let listener = tokio::net::TcpListener::bind(resolved.bind)
        .await
        .map_err(|error| {
            io::Error::other(format!("cannot listen on {}: {error}", resolved.bind))
        })?;
    // Written once the port is bound; goes away on a graceful exit.
    let _pid = PidFile::write(data.join("server.pid")).map_err(io::Error::other)?;
    println!("hc-server listening on http://{}", resolved.bind);
    sync.keep_current();
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
