//! Estado del servidor y procesamiento de trabajos.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use hmac::{Hmac, Mac};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::{broadcast, Semaphore};
use vlkr_core::cascade::{Cascade, Document, Overrides};
use vlkr_core::recipe::Route;
use vlkr_core::types::Status;

use crate::pool::Hub;
use crate::settings::{host_permitido, Settings};
use crate::store::{ahora, Job, JobState, Store};

#[derive(Default)]
pub struct Metricas {
    pub trabajos: AtomicU64,
    pub ok: AtomicU64,
    pub review: AtomicU64,
    pub unreadable: AtomicU64,
    pub fallidos: AtomicU64,
    pub por_nivel: [AtomicU64; 4],
    pub llamadas_externas: AtomicU64,
    pub ms_total: AtomicU64,
}

impl Metricas {
    pub fn prometheus(&self, pendientes: usize) -> String {
        let g = |a: &AtomicU64| a.load(Ordering::Relaxed);
        let mut s = String::new();
        s.push_str("# HELP vlkr_jobs_total Trabajos terminados.\n# TYPE vlkr_jobs_total counter\n");
        s.push_str(&format!("vlkr_jobs_total {}\n", g(&self.trabajos)));
        s.push_str("# HELP vlkr_results_total Resultados por estado.\n# TYPE vlkr_results_total counter\n");
        for (n, a) in [("ok", &self.ok), ("review", &self.review), ("unreadable", &self.unreadable), ("failed", &self.fallidos)] {
            s.push_str(&format!("vlkr_results_total{{status=\"{n}\"}} {}\n", g(a)));
        }
        s.push_str("# HELP vlkr_tier_total Documentos resueltos por nivel.\n# TYPE vlkr_tier_total counter\n");
        for (i, a) in self.por_nivel.iter().enumerate() {
            s.push_str(&format!("vlkr_tier_total{{tier=\"{i}\"}} {}\n", g(a)));
        }
        s.push_str("# HELP vlkr_external_calls_total Llamadas fuera del servidor.\n# TYPE vlkr_external_calls_total counter\n");
        s.push_str(&format!("vlkr_external_calls_total {}\n", g(&self.llamadas_externas)));
        s.push_str("# HELP vlkr_processing_ms_total Milisegundos de proceso acumulados.\n# TYPE vlkr_processing_ms_total counter\n");
        s.push_str(&format!("vlkr_processing_ms_total {}\n", g(&self.ms_total)));
        s.push_str("# HELP vlkr_tasks_pending Tareas esperando un worker.\n# TYPE vlkr_tasks_pending gauge\n");
        s.push_str(&format!("vlkr_tasks_pending {pendientes}\n"));
        s
    }
}

pub struct App {
    pub settings: Settings,
    pub store: Store,
    pub cascade: Arc<Cascade>,
    pub hub: Arc<Hub>,
    pub limite: Semaphore,
    pub eventos: broadcast::Sender<Value>,
    pub cliente: reqwest::Client,
    pub metricas: Metricas,
}

pub type Shared = Arc<App>;

/// Qué le pasó al trabajo, para el campo `event` del webhook.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Aviso {
    /// Terminó de leerse.
    Done,
    /// Una persona lo corrigió.
    Corrected,
}

impl Aviso {
    pub fn nombre(self) -> &'static str {
        match self {
            Aviso::Done => "done",
            Aviso::Corrected => "corrected",
        }
    }
}

pub fn sha256_hex(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}

impl App {
    pub async fn new(settings: Settings, cascade: Arc<Cascade>, hub: Arc<Hub>) -> std::io::Result<Shared> {
        let store = Store::abrir(&settings.data_dir).await?;
        let (tx, _) = broadcast::channel(256);
        let cliente = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(std::io::Error::other)?;
        Ok(Arc::new(App {
            limite: Semaphore::new(settings.concurrency.max(1)),
            settings,
            store,
            cascade,
            hub,
            eventos: tx,
            cliente,
            metricas: Metricas::default(),
        }))
    }

    fn evento(&self, job: &Job) {
        let _ = self.eventos.send(json!({
            "job_id": job.id,
            "state": job.state,
            "status": job.result.as_ref().map(|r| r.status),
            "reviewed": job.review.is_some(),
            "at": job.updated_at,
        }));
    }

    /// Procesa un trabajo ya guardado. Nunca entra en pánico: lo que falla
    /// queda como `failed` con su motivo.
    pub async fn procesar(self: &Arc<Self>, id: String) {
        let Some(mut job) = self.store.obtener(&id).await else { return };
        let Some(bytes) = self.store.entrada(&id).await else {
            job.state = JobState::Failed;
            job.error = Some("no se encontró el documento".into());
            let _ = self.store.guardar(&job).await;
            return;
        };
        let _permiso = self.limite.acquire().await;
        job.state = JobState::Running;
        job.updated_at = ahora();
        let _ = self.store.guardar(&job).await;
        self.evento(&job);

        let bytes = Arc::new(bytes);
        let calidad = if job.mime.starts_with("image/") {
            let b = bytes.clone();
            tokio::task::spawn_blocking(move || vlkr_backends::imagen::medir(&b)).await.ok().flatten()
        } else {
            None
        };
        let doc = Document {
            bytes,
            mime: Some(job.mime.clone()),
            filename: job.filename.clone(),
            document_type: job.document_type.clone(),
            image_quality: calidad,
            sha256: job.sha256.clone(),
        };
        let ov = Overrides {
            route: job.route.as_deref().and_then(Route::desde),
            min_confidence: job.min_confidence,
            language: job.language.clone(),
            max_pages: job.max_pages,
        };
        let r = self.cascade.read(doc, ov).await;

        let m = &self.metricas;
        m.trabajos.fetch_add(1, Ordering::Relaxed);
        m.ms_total.fetch_add(r.timing_ms, Ordering::Relaxed);
        m.llamadas_externas.fetch_add(r.cost.external_calls as u64, Ordering::Relaxed);
        match r.status {
            Status::Ok => m.ok.fetch_add(1, Ordering::Relaxed),
            Status::Review => m.review.fetch_add(1, Ordering::Relaxed),
            Status::Unreadable => m.unreadable.fetch_add(1, Ordering::Relaxed),
        };
        if r.status != Status::Unreadable {
            if let Some(a) = m.por_nivel.get(r.route.tier as usize) {
                a.fetch_add(1, Ordering::Relaxed);
            }
        }

        job.state = JobState::Done;
        job.result = Some(r);
        job.updated_at = ahora();
        if let Err(e) = self.store.guardar(&job).await {
            tracing::error!(job = %id, "no se pudo guardar el resultado: {e}");
            m.fallidos.fetch_add(1, Ordering::Relaxed);
        }
        self.avisar(&job, Aviso::Done);
    }

    /// Avisa que un trabajo cambió: evento SSE y, si lo pidió, webhook.
    pub fn avisar(self: &Arc<Self>, job: &Job, aviso: Aviso) {
        self.evento(job);
        if let Some(url) = job.callback_url.clone() {
            let app = self.clone();
            let job = job.clone();
            tokio::spawn(async move { app.webhook(&url, &job, aviso).await });
        }
    }

    /// Avisa por webhook, firmado con HMAC-SHA256 si hay secreto. 3 intentos.
    async fn webhook(&self, url: &str, job: &Job, aviso: Aviso) {
        if host_permitido(url, &self.settings.webhook_hosts).is_err() {
            return; // se validó al encolar; si la lista cambió, no se envía
        }
        let cuerpo = json!({
            "event": aviso.nombre(),
            "job_id": job.id,
            "state": job.state,
            "status": job.result.as_ref().map(|r| r.status),
            "needs_review": job.result.as_ref().map(|r| r.needs_review),
            "reviewed": job.review.is_some(),
            "document_type": job.document_type,
            "metadata": job.metadata,
            "result_url": format!("/v1/jobs/{}", job.id),
        });
        let datos = serde_json::to_vec(&cuerpo).unwrap_or_default();
        // El secreto del trabajo, si quien lo envió dio uno; si no, el del servidor.
        let secreto = job.callback_secret.as_ref().or(self.settings.webhook_secret.as_ref());
        let firma = secreto.map(|s| {
            let mut mac = Hmac::<Sha256>::new_from_slice(s.as_bytes()).expect("HMAC acepta cualquier clave");
            mac.update(&datos);
            format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
        });
        for (i, espera) in [0u64, 2, 10].iter().enumerate() {
            tokio::time::sleep(Duration::from_secs(*espera)).await;
            let mut r = self.cliente.post(url).header("content-type", "application/json").body(datos.clone());
            if let Some(f) = &firma {
                r = r.header("x-vlkr-signature", f);
            }
            match r.send().await {
                Ok(resp) if resp.status().is_success() => return,
                Ok(resp) => tracing::warn!(job = %job.id, intento = i + 1, estado = %resp.status(), "webhook rechazado"),
                Err(e) => tracing::warn!(job = %job.id, intento = i + 1, "webhook falló: {e}"),
            }
        }
    }

    /// Descarga `source_url` una sola vez (las URL de WhatsApp caducan en
    /// minutos). Solo hosts permitidos, redirecciones incluidas, con tope de tamaño.
    pub async fn descargar(&self, url: &str) -> Result<(Vec<u8>, Option<String>), String> {
        let mut actual = host_permitido(url, &self.settings.source_hosts)?;
        for _ in 0..4 {
            let resp = self.cliente.get(actual.clone()).send().await.map_err(|e| format!("descarga: {e}"))?;
            if resp.status().is_redirection() {
                let destino = resp
                    .headers()
                    .get("location")
                    .and_then(|v| v.to_str().ok())
                    .ok_or("redirección sin destino")?;
                let siguiente = actual.join(destino).map_err(|e| e.to_string())?;
                actual = host_permitido(siguiente.as_str(), &self.settings.source_hosts)?;
                continue;
            }
            if !resp.status().is_success() {
                return Err(format!("descarga: HTTP {}", resp.status()));
            }
            if resp.content_length().is_some_and(|n| n as usize > self.settings.max_file_bytes) {
                return Err("el archivo supera el tamaño máximo".into());
            }
            let mime = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).map(str::to_string);
            let mut datos = Vec::new();
            let mut resp = resp;
            while let Some(trozo) = resp.chunk().await.map_err(|e| format!("descarga: {e}"))? {
                datos.extend_from_slice(&trozo);
                if datos.len() > self.settings.max_file_bytes {
                    return Err("el archivo supera el tamaño máximo".into());
                }
            }
            return Ok((datos, mime));
        }
        Err("demasiadas redirecciones".into())
    }

    /// Ciclos de fondo: plazos de workers y retención.
    pub fn iniciar_ciclos(self: &Arc<Self>) {
        let app = self.clone();
        tokio::spawn(async move {
            let mut t = tokio::time::interval(Duration::from_secs(5));
            loop {
                t.tick().await;
                app.hub.revisar_plazos().await;
            }
        });
        // Siempre: un trabajo puede traer su propio plazo para el original (`input_retention_days`).
        {
            let app = self.clone();
            tokio::spawn(async move {
                let mut t = tokio::time::interval(Duration::from_secs(3600));
                loop {
                    t.tick().await;
                    let n = app.store.purgar(app.settings.retention_days).await;
                    if n > 0 {
                        tracing::info!(borrados = n, "retención aplicada");
                    }
                    let n = app.store.purgar_entradas(app.settings.input_retention_days).await;
                    if n > 0 {
                        tracing::info!(originales = n, "retención de originales aplicada");
                    }
                }
            });
        }
    }
}
