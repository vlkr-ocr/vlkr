//! vlkr-server: la API HTTP, el almacén de trabajos, los webhooks y los
//! workers por pools. Lo usa el binario `vlkr serve`.

pub mod api;
pub mod app;
pub mod openapi;
pub mod pool;
pub mod settings;
pub mod store;
pub mod training;
pub mod worker;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use vlkr_backends::InfraConfig;
use vlkr_core::backend::SharedBackend;
use vlkr_core::cascade::{Cascade, CascadeConfig};
use vlkr_core::recipe::RecipeBook;

pub use app::{App, Shared};
pub use settings::Settings;

/// Arma la cascada a partir de la infraestructura y las recetas, con los
/// pools conectados al hub de workers.
pub fn armar_cascada(infra: &InfraConfig, recetas: RecipeBook, hub: &Arc<pool::Hub>) -> anyhow::Result<Cascade> {
    let mut externos: BTreeMap<String, SharedBackend> = BTreeMap::new();
    let mut pools: BTreeMap<String, SharedBackend> = BTreeMap::new();
    for (nombre, pool, espera) in infra.pools() {
        let b: SharedBackend = Arc::new(pool::PoolBackend::new(&nombre, &pool, espera, hub.clone()));
        externos.insert(nombre.clone(), b.clone());
        pools.insert(pool, b);
    }
    let tiers = infra.construir(&externos)?;
    let cfg = CascadeConfig {
        tiers,
        pools,
        timeout_local: Duration::from_secs(std::env::var("VLKR_LOCAL_TIMEOUT").ok().and_then(|v| v.parse().ok()).unwrap_or(120)),
        timeout_remoto: Duration::from_secs(std::env::var("VLKR_REMOTE_TIMEOUT").ok().and_then(|v| v.parse().ok()).unwrap_or(300)),
    };
    Ok(Cascade::new(cfg, Arc::new(recetas)))
}

/// Arranca el servidor y no vuelve hasta que se apaga.
pub async fn servir(settings: Settings, infra: InfraConfig, recetas: RecipeBook) -> anyhow::Result<()> {
    let hub = pool::Hub::new(Duration::from_secs(settings.task_lease_secs));
    let cascada = Arc::new(armar_cascada(&infra, recetas, &hub)?);
    if settings.api_keys.is_empty() {
        let local = settings.listen.starts_with("127.") || settings.listen.starts_with("localhost") || settings.listen.starts_with("[::1]");
        if local {
            tracing::warn!("sin VLKR_API_KEYS: la API no pide clave (solo escucha en {})", settings.listen);
        } else {
            anyhow::bail!(
                "VLKR_API_KEYS está vacío y VLKR_LISTEN={} no es local: define claves antes de exponer el servidor",
                settings.listen
            );
        }
    }
    // Los modelos se cargan (y la primera vez se descargan) en segundo plano, sin retrasar el
    // arranque: una lectura que llegue antes espera a esa misma carga, no empieza otra.
    let preparar = cascada.clone();
    tokio::spawn(async move { preparar.preparar().await });
    let app = App::new(settings.clone(), cascada, hub).await?;
    app.iniciar_ciclos();
    let router = api::router(app);
    let escucha = tokio::net::TcpListener::bind(&settings.listen).await?;
    let dir = escucha.local_addr()?;
    tracing::info!("vlkr escuchando en http://{dir}");
    if settings.studio_dir.is_some() {
        // 0.0.0.0 no se abre en un navegador: se muestra la dirección local.
        let abrir = if dir.ip().is_unspecified() { format!("127.0.0.1:{}", dir.port()) } else { dir.to_string() };
        tracing::info!("VLKR Studio: http://{abrir}/studio/");
    }
    axum::serve(escucha, router)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
