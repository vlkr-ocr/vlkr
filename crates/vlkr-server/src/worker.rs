//! El lado worker: `vlkr worker --server … --pool gpu`.
//!
//! Se conecta al servidor (no al revés), pide trabajo con peticiones largas,
//! late mientras lee y entrega el resultado crudo. Ejecuta sus propios
//! backends: un servidor de modelos a su lado (vLLM, llama.cpp), Tesseract, o
//! un servidor OCR en Python con el contrato `/ocr`.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use vlkr_core::backend::{BackendError, BackendOutput, ReadRequest, SharedBackend};
use vlkr_core::mime::{self, Kind};

use crate::pool::{Asignacion, WorkerInfo};

pub struct WorkerConfig {
    pub server: String,
    pub pool: String,
    pub token: Option<String>,
    pub name: String,
    pub device: Option<String>,
    pub backends: Vec<SharedBackend>,
}

struct Cliente {
    http: reqwest::Client,
    base: String,
    token: Option<String>,
}

impl Cliente {
    fn pedir(&self, m: reqwest::Method, ruta: &str) -> reqwest::RequestBuilder {
        let r = self.http.request(m, format!("{}{}", self.base, ruta));
        match &self.token {
            Some(t) => r.bearer_auth(t),
            None => r,
        }
    }
}

/// Lee con los backends locales en orden; el siguiente es respaldo del anterior.
pub async fn leer_local(backends: &[SharedBackend], req: &ReadRequest) -> Result<BackendOutput, BackendError> {
    let tipo = mime::kind(&req.mime);
    let mut ultimo = BackendError::NoSoportado(format!("ningún backend del worker lee {}", req.mime));
    for b in backends {
        let c = b.capabilities();
        let acepta = match tipo {
            Kind::Pdf => c.pdf,
            Kind::Image => c.images,
            Kind::Text => c.text,
            Kind::Unknown => false,
        };
        if !acepta {
            continue;
        }
        match b.read(req).await {
            Ok(o) => return Ok(o),
            Err(e) => {
                tracing::warn!(backend = b.name(), "falló en el worker: {e}");
                ultimo = e;
            }
        }
    }
    Err(ultimo)
}

async fn registrarse(c: &Cliente, cfg: &WorkerConfig) -> anyhow::Result<(String, u64)> {
    let info = WorkerInfo {
        name: cfg.name.clone(),
        pool: cfg.pool.clone(),
        backends: cfg.backends.iter().map(|b| b.name().to_string()).collect(),
        device: cfg.device.clone(),
        version: Some(env!("CARGO_PKG_VERSION").into()),
    };
    let r = c.pedir(reqwest::Method::POST, "/v1/workers/register").json(&info).send().await?;
    if !r.status().is_success() {
        anyhow::bail!("registro rechazado: HTTP {} {}", r.status(), r.text().await.unwrap_or_default());
    }
    let v: Value = r.json().await?;
    let id = v["worker_id"].as_str().unwrap_or_default().to_string();
    let lease = v["lease_seconds"].as_u64().unwrap_or(300);
    tracing::info!(worker = %cfg.name, pool = %cfg.pool, "registrado en {}", c.base);
    Ok((id, lease))
}

/// Bucle del worker. Solo vuelve si el servidor rechaza la credencial.
pub async fn correr(cfg: WorkerConfig) -> anyhow::Result<()> {
    if cfg.backends.is_empty() {
        anyhow::bail!("el worker no tiene backends: declara alguno en su configuración");
    }
    let c = Arc::new(Cliente {
        http: reqwest::Client::builder().timeout(Duration::from_secs(90)).build()?,
        base: cfg.server.trim_end_matches('/').to_string(),
        token: cfg.token.clone(),
    });
    let mut espera_error = 1u64;
    loop {
        let (id, lease) = match registrarse(&c, &cfg).await {
            Ok(x) => {
                espera_error = 1;
                x
            }
            Err(e) => {
                if e.to_string().contains("401") {
                    return Err(e);
                }
                tracing::warn!("no se pudo registrar: {e}; reintento en {espera_error}s");
                tokio::time::sleep(Duration::from_secs(espera_error)).await;
                espera_error = (espera_error * 2).min(60);
                continue;
            }
        };
        // Latido continuo mientras el registro sea válido.
        let latido = {
            let c = c.clone();
            let id = id.clone();
            let cada = Duration::from_secs((lease / 3).clamp(5, 20));
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(cada).await;
                    let _ = c.pedir(reqwest::Method::POST, &format!("/v1/workers/{id}/heartbeat")).send().await;
                }
            })
        };
        loop {
            let r = c
                .pedir(reqwest::Method::GET, &format!("/v1/workers/{id}/next?wait=25"))
                .send()
                .await;
            let r = match r {
                Ok(r) => r,
                Err(e) => {
                    tracing::warn!("servidor inaccesible: {e}");
                    tokio::time::sleep(Duration::from_secs(espera_error)).await;
                    espera_error = (espera_error * 2).min(60);
                    continue;
                }
            };
            espera_error = 1;
            match r.status().as_u16() {
                204 => continue,
                410 => break, // el servidor nos olvidó (reinicio): registrarse de nuevo
                200 => {}
                otro => {
                    tracing::warn!("respuesta inesperada al pedir trabajo: {otro}");
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    continue;
                }
            }
            let a: Asignacion = match r.json().await {
                Ok(a) => a,
                Err(e) => {
                    tracing::warn!("tarea ilegible: {e}");
                    continue;
                }
            };
            tracing::info!(task = %a.task_id, mime = %a.request.mime, "leyendo");
            let cuerpo = match leer_local(&cfg.backends, &a.request).await {
                Ok(o) => json!({"ok": o}),
                Err(e) => json!({"error": e}),
            };
            let _ = c
                .pedir(reqwest::Method::POST, &format!("/v1/workers/{id}/tasks/{}", a.task_id))
                .json(&cuerpo)
                .send()
                .await;
        }
        latido.abort();
    }
}
