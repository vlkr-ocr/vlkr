//! Almacén `embedded`: una carpeta, sin base de datos.
//!
//! ```text
//! <data_dir>/jobs/<id>.json        el trabajo y su resultado
//! <data_dir>/inputs/<id>           el documento original (revisión humana, retención)
//! <data_dir>/corrections.jsonl     correcciones humanas, una por línea
//! ```
//!
//! Cada escritura es atómica (archivo temporal + renombrar): un corte de luz
//! no deja un JSON a medias. Para varios nodos, el modo `postgres` del diseño
//! queda pendiente.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;
use vlkr_core::types::ReadResult;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobState {
    Pending,
    Running,
    Done,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub state: JobState,
    pub created_at: u64,
    pub updated_at: u64,
    #[serde(default)]
    pub filename: Option<String>,
    pub mime: String,
    pub size_bytes: u64,
    pub sha256: String,
    #[serde(default)]
    pub document_type: Option<String>,
    #[serde(default)]
    pub route: Option<String>,
    #[serde(default)]
    pub min_confidence: Option<f64>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub max_pages: Option<u32>,
    #[serde(default)]
    pub callback_url: Option<String>,
    #[serde(default)]
    pub idempotency_key: Option<String>,
    #[serde(default)]
    pub result: Option<ReadResult>,
    #[serde(default)]
    pub error: Option<String>,
}

impl Job {
    /// Lo que se muestra en listados: sin texto completo ni palabras.
    pub fn resumen(&self) -> serde_json::Value {
        serde_json::json!({
            "job_id": self.id,
            "state": self.state,
            "status": self.result.as_ref().map(|r| r.status),
            "filename": self.filename,
            "document_type": self.document_type,
            "created_at": self.created_at,
            "updated_at": self.updated_at,
            "needs_review": self.result.as_ref().map(|r| r.needs_review),
            "backend": self.result.as_ref().map(|r| r.route.backend.clone()),
            "error": self.error,
        })
    }
}

pub fn ahora() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub struct Store {
    dir: PathBuf,
    /// Clave de idempotencia → id del trabajo.
    idempotencia: RwLock<HashMap<String, String>>,
}

async fn escribir_atomico(ruta: &Path, datos: &[u8]) -> std::io::Result<()> {
    let tmp = ruta.with_extension(format!("tmp-{}", uuid::Uuid::new_v4().simple()));
    tokio::fs::write(&tmp, datos).await?;
    tokio::fs::rename(&tmp, ruta).await
}

/// Ids de trabajo: hex/uuid; nada que forme otra ruta en disco.
pub fn id_valido(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

impl Store {
    pub async fn abrir(dir: &Path) -> std::io::Result<Store> {
        tokio::fs::create_dir_all(dir.join("jobs")).await?;
        tokio::fs::create_dir_all(dir.join("inputs")).await?;
        let s = Store { dir: dir.to_path_buf(), idempotencia: RwLock::new(HashMap::new()) };
        // Reconstruir el índice de idempotencia; un trabajo que quedó a medias
        // por un reinicio se marca fallido para que no parezca vivo.
        for mut j in s.listar(usize::MAX).await? {
            if let Some(k) = &j.idempotency_key {
                s.idempotencia.write().await.insert(k.clone(), j.id.clone());
            }
            if matches!(j.state, JobState::Pending | JobState::Running) {
                j.state = JobState::Failed;
                j.error = Some("el servidor se reinició mientras se procesaba".into());
                j.updated_at = ahora();
                s.guardar(&j).await?;
            }
        }
        Ok(s)
    }

    fn ruta_job(&self, id: &str) -> PathBuf {
        self.dir.join("jobs").join(format!("{id}.json"))
    }

    fn ruta_input(&self, id: &str) -> PathBuf {
        self.dir.join("inputs").join(id)
    }

    pub async fn crear(&self, job: &Job, bytes: &[u8]) -> std::io::Result<()> {
        escribir_atomico(&self.ruta_input(&job.id), bytes).await?;
        self.guardar(job).await?;
        if let Some(k) = &job.idempotency_key {
            self.idempotencia.write().await.insert(k.clone(), job.id.clone());
        }
        Ok(())
    }

    pub async fn guardar(&self, job: &Job) -> std::io::Result<()> {
        let datos = serde_json::to_vec_pretty(job).map_err(std::io::Error::other)?;
        escribir_atomico(&self.ruta_job(&job.id), &datos).await
    }

    pub async fn obtener(&self, id: &str) -> Option<Job> {
        if !id_valido(id) {
            return None;
        }
        let d = tokio::fs::read(self.ruta_job(id)).await.ok()?;
        serde_json::from_slice(&d).ok()
    }

    pub async fn entrada(&self, id: &str) -> Option<Vec<u8>> {
        if !id_valido(id) {
            return None;
        }
        tokio::fs::read(self.ruta_input(id)).await.ok()
    }

    pub async fn por_idempotencia(&self, clave: &str) -> Option<Job> {
        let id = self.idempotencia.read().await.get(clave).cloned()?;
        self.obtener(&id).await
    }

    /// Los más recientes primero.
    pub async fn listar(&self, limite: usize) -> std::io::Result<Vec<Job>> {
        let mut v = Vec::new();
        let mut dir = tokio::fs::read_dir(self.dir.join("jobs")).await?;
        while let Some(e) = dir.next_entry().await? {
            if e.path().extension().is_some_and(|x| x == "json") {
                if let Ok(d) = tokio::fs::read(e.path()).await {
                    if let Ok(j) = serde_json::from_slice::<Job>(&d) {
                        v.push(j);
                    }
                }
            }
        }
        v.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        v.truncate(limite);
        Ok(v)
    }

    pub async fn borrar(&self, id: &str) -> std::io::Result<()> {
        let _ = tokio::fs::remove_file(self.ruta_job(id)).await;
        let _ = tokio::fs::remove_file(self.ruta_input(id)).await;
        self.idempotencia.write().await.retain(|_, v| v != id);
        Ok(())
    }

    pub async fn agregar_correccion(&self, linea: &serde_json::Value) -> std::io::Result<()> {
        use tokio::io::AsyncWriteExt;
        let mut f = tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.join("corrections.jsonl"))
            .await?;
        let mut t = serde_json::to_string(linea).map_err(std::io::Error::other)?;
        t.push('\n');
        f.write_all(t.as_bytes()).await
    }

    pub async fn correcciones(&self) -> Vec<serde_json::Value> {
        tokio::fs::read_to_string(self.dir.join("corrections.jsonl"))
            .await
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    pub fn dir_entradas(&self) -> PathBuf {
        self.dir.join("inputs")
    }

    /// Purga por retención. Devuelve cuántos trabajos borró.
    pub async fn purgar(&self, dias: u64) -> usize {
        if dias == 0 {
            return 0;
        }
        let limite = ahora().saturating_sub(dias * 86_400);
        let mut n = 0;
        if let Ok(jobs) = self.listar(usize::MAX).await {
            for j in jobs.iter().filter(|j| j.created_at < limite && matches!(j.state, JobState::Done | JobState::Failed)) {
                if self.borrar(&j.id).await.is_ok() {
                    n += 1;
                }
            }
        }
        n
    }
}
