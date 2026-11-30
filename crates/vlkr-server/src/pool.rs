//! Workers por pools, al estilo de Prefect.
//!
//! - El WORKER inicia la conexión y pide trabajo con una petición larga: el pod
//!   con GPU no necesita puerto abierto, IP fija ni estar en la misma red.
//! - Un pool agrupa workers equivalentes (`gpu`, `gpu-tablas`).
//! - El worker NO decide: recibe "lee esto" y devuelve el resultado crudo.
//!   Validar y escalar es trabajo del servidor.
//! - Cada tarea tiene un plazo (lease). Si el worker deja de latir, la tarea
//!   vuelve a la cola; tras 3 intentos falla y la cascada pasa al respaldo.
//! - Sin workers vivos en el pool, la tarea no se encola: se responde
//!   `SinWorkers` al instante y la cascada sigue.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::{oneshot, Mutex, Notify};
use vlkr_core::backend::{Backend, BackendError, BackendOutput, Capabilities, ReadRequest};

/// Un worker se considera muerto si no late en este tiempo.
const VIVO: Duration = Duration::from_secs(60);
const MAX_INTENTOS: u32 = 3;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerInfo {
    pub name: String,
    pub pool: String,
    #[serde(default)]
    pub backends: Vec<String>,
    #[serde(default)]
    pub device: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorkerEstado {
    pub worker_id: String,
    #[serde(flatten)]
    pub info: WorkerInfo,
    pub seconds_since_seen: u64,
    pub alive: bool,
    pub running: Option<String>,
}

struct Worker {
    info: WorkerInfo,
    visto: Instant,
    tarea: Option<String>,
}

struct Tarea {
    pool: String,
    req: ReadRequest,
    intentos: u32,
    plazo: Option<Instant>,
    worker: Option<String>,
    responder: Option<oneshot::Sender<Result<BackendOutput, BackendError>>>,
}

#[derive(Default)]
struct Estado {
    workers: HashMap<String, Worker>,
    tareas: HashMap<String, Tarea>,
    colas: HashMap<String, VecDeque<String>>,
}

/// Lo que recibe un worker al pedir trabajo.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Asignacion {
    pub task_id: String,
    pub request: ReadRequest,
    pub lease_seconds: u64,
}

pub struct Hub {
    estado: Mutex<Estado>,
    avisos: Mutex<HashMap<String, Arc<Notify>>>,
    lease: Duration,
}

impl Hub {
    pub fn new(lease: Duration) -> Arc<Hub> {
        Arc::new(Hub { estado: Mutex::new(Estado::default()), avisos: Mutex::new(HashMap::new()), lease })
    }

    async fn aviso(&self, pool: &str) -> Arc<Notify> {
        self.avisos.lock().await.entry(pool.to_string()).or_insert_with(|| Arc::new(Notify::new())).clone()
    }

    pub async fn registrar(&self, info: WorkerInfo) -> String {
        let id = uuid::Uuid::new_v4().simple().to_string();
        tracing::info!(worker = %info.name, pool = %info.pool, "worker registrado");
        self.estado.lock().await.workers.insert(id.clone(), Worker { info, visto: Instant::now(), tarea: None });
        id
    }

    /// Latido. Extiende el plazo de la tarea que el worker tenga.
    pub async fn latir(&self, worker_id: &str) -> bool {
        let mut e = self.estado.lock().await;
        let Some(w) = e.workers.get_mut(worker_id) else { return false };
        w.visto = Instant::now();
        if let Some(t) = w.tarea.clone() {
            if let Some(tarea) = e.tareas.get_mut(&t) {
                tarea.plazo = Some(Instant::now() + self.lease);
            }
        }
        true
    }

    pub async fn hay_vivos(&self, pool: &str) -> bool {
        let e = self.estado.lock().await;
        e.workers.values().any(|w| w.info.pool == pool && w.visto.elapsed() < VIVO)
    }

    /// Encola una tarea y espera su resultado.
    pub async fn ejecutar(&self, pool: &str, req: ReadRequest, espera: Duration) -> Result<BackendOutput, BackendError> {
        if !self.hay_vivos(pool).await {
            return Err(BackendError::SinWorkers(pool.into()));
        }
        let id = uuid::Uuid::new_v4().simple().to_string();
        let (tx, rx) = oneshot::channel();
        {
            let mut e = self.estado.lock().await;
            e.tareas.insert(
                id.clone(),
                Tarea { pool: pool.into(), req, intentos: 0, plazo: None, worker: None, responder: Some(tx) },
            );
            e.colas.entry(pool.into()).or_default().push_back(id.clone());
        }
        self.aviso(pool).await.notify_one();
        match tokio::time::timeout(espera, rx).await {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => Err(BackendError::Temporal("la tarea se perdió".into())),
            Err(_) => {
                let mut e = self.estado.lock().await;
                e.tareas.remove(&id);
                if let Some(c) = e.colas.get_mut(pool) {
                    c.retain(|t| t != &id);
                }
                Err(BackendError::Temporal(format!("el pool {pool} no respondió en {}s", espera.as_secs())))
            }
        }
    }

    fn tomar(&self, e: &mut Estado, worker_id: &str) -> Option<Asignacion> {
        let pool = e.workers.get(worker_id)?.info.pool.clone();
        let id = loop {
            let id = e.colas.get_mut(&pool)?.pop_front()?;
            if e.tareas.contains_key(&id) {
                break id;
            }
        };
        let t = e.tareas.get_mut(&id)?;
        t.intentos += 1;
        t.plazo = Some(Instant::now() + self.lease);
        t.worker = Some(worker_id.to_string());
        let req = t.req.clone();
        if let Some(w) = e.workers.get_mut(worker_id) {
            w.tarea = Some(id.clone());
            w.visto = Instant::now();
        }
        Some(Asignacion { task_id: id, request: req, lease_seconds: self.lease.as_secs() })
    }

    /// Petición larga: espera hasta `espera` a que haya trabajo.
    pub async fn siguiente(&self, worker_id: &str, espera: Duration) -> Result<Option<Asignacion>, ()> {
        let pool = {
            let mut e = self.estado.lock().await;
            let Some(w) = e.workers.get_mut(worker_id) else { return Err(()) };
            w.visto = Instant::now();
            w.info.pool.clone()
        };
        let fin = Instant::now() + espera;
        let aviso = self.aviso(&pool).await;
        loop {
            let notificado = aviso.notified();
            {
                let mut e = self.estado.lock().await;
                if let Some(a) = self.tomar(&mut e, worker_id) {
                    return Ok(Some(a));
                }
            }
            let resto = fin.saturating_duration_since(Instant::now());
            if resto.is_zero() || tokio::time::timeout(resto, notificado).await.is_err() {
                return Ok(None);
            }
        }
    }

    /// El worker entrega un resultado. `false` si la tarea ya no es suya.
    pub async fn entregar(&self, worker_id: &str, task_id: &str, r: Result<BackendOutput, BackendError>) -> bool {
        let mut e = self.estado.lock().await;
        let suya = e.tareas.get(task_id).is_some_and(|t| t.worker.as_deref() == Some(worker_id));
        if !suya {
            return false;
        }
        if let Some(w) = e.workers.get_mut(worker_id) {
            w.tarea = None;
            w.visto = Instant::now();
        }
        if let Some(mut t) = e.tareas.remove(task_id) {
            if let Some(tx) = t.responder.take() {
                let _ = tx.send(r);
            }
        }
        true
    }

    /// Devuelve a la cola las tareas cuyo worker dejó de latir; tras
    /// `MAX_INTENTOS` falla la tarea. Lo llama un ciclo periódico.
    pub async fn revisar_plazos(&self) {
        let mut e = self.estado.lock().await;
        let ahora = Instant::now();
        let vencidas: Vec<String> = e
            .tareas
            .iter()
            .filter(|(_, t)| t.plazo.is_some_and(|p| p < ahora))
            .map(|(id, _)| id.clone())
            .collect();
        let mut pools_a_avisar = Vec::new();
        for id in vencidas {
            let (pool, intentos, worker) = {
                let t = &e.tareas[&id];
                (t.pool.clone(), t.intentos, t.worker.clone())
            };
            if let Some(w) = worker.and_then(|w| e.workers.get_mut(&w)) {
                w.tarea = None;
            }
            if intentos >= MAX_INTENTOS {
                if let Some(mut t) = e.tareas.remove(&id) {
                    if let Some(tx) = t.responder.take() {
                        let _ = tx.send(Err(BackendError::Temporal(format!("{MAX_INTENTOS} workers perdieron la tarea"))));
                    }
                }
            } else if let Some(t) = e.tareas.get_mut(&id) {
                tracing::warn!(task = %id, pool = %pool, "plazo vencido: la tarea vuelve a la cola");
                t.plazo = None;
                t.worker = None;
                e.colas.entry(pool.clone()).or_default().push_front(id);
                pools_a_avisar.push(pool);
            }
        }
        // Olvidar workers muertos hace mucho.
        e.workers.retain(|_, w| w.visto.elapsed() < VIVO * 10);
        drop(e);
        for p in pools_a_avisar {
            self.aviso(&p).await.notify_one();
        }
    }

    pub async fn estado_workers(&self) -> Vec<WorkerEstado> {
        let e = self.estado.lock().await;
        let mut v: Vec<WorkerEstado> = e
            .workers
            .iter()
            .map(|(id, w)| WorkerEstado {
                worker_id: id.clone(),
                info: w.info.clone(),
                seconds_since_seen: w.visto.elapsed().as_secs(),
                alive: w.visto.elapsed() < VIVO,
                running: w.tarea.clone(),
            })
            .collect();
        v.sort_by(|a, b| a.info.pool.cmp(&b.info.pool).then(a.info.name.cmp(&b.info.name)));
        v
    }

    pub async fn pendientes(&self) -> HashMap<String, usize> {
        let e = self.estado.lock().await;
        e.colas.iter().map(|(p, c)| (p.clone(), c.len())).collect()
    }
}

/// Un pool visto como backend de la cascada.
pub struct PoolBackend {
    nombre: String,
    pool: String,
    espera: Duration,
    hub: Arc<Hub>,
}

impl PoolBackend {
    pub fn new(nombre: &str, pool: &str, espera_secs: u64, hub: Arc<Hub>) -> Self {
        // La espera cubre la cola y la lectura: un modelo de visión tarda.
        PoolBackend { nombre: nombre.into(), pool: pool.into(), espera: Duration::from_secs(espera_secs.max(5) + 240), hub }
    }
}

#[async_trait]
impl Backend for PoolBackend {
    fn name(&self) -> &str {
        &self.nombre
    }

    fn capabilities(&self) -> Capabilities {
        // Qué sabe hacer depende de lo que corra el worker; se declara lo más
        // amplio y la confianza no se cree (decide el gate por validadores).
        Capabilities { pdf: true, images: true, text: true, words: true, external: true, fields: true, ..Default::default() }
    }

    async fn read(&self, req: &ReadRequest) -> Result<BackendOutput, BackendError> {
        self.hub.ejecutar(&self.pool, req.clone(), self.espera).await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc as A;

    use super::*;

    fn req() -> ReadRequest {
        ReadRequest {
            bytes: A::new(b"%PDF-1.4".to_vec()),
            mime: "application/pdf".into(),
            filename: None,
            language: "spa".into(),
            dpi: 150,
            max_pages: Some(2),
            document_type: None,
            wanted_fields: vec![],
        }
    }

    fn info(pool: &str) -> WorkerInfo {
        WorkerInfo { name: "w".into(), pool: pool.into(), backends: vec![], device: None, version: None }
    }

    #[tokio::test]
    async fn sin_workers_responde_al_instante() {
        let h = Hub::new(Duration::from_secs(30));
        let r = h.ejecutar("gpu", req(), Duration::from_secs(5)).await;
        assert!(matches!(r, Err(BackendError::SinWorkers(_))));
    }

    #[tokio::test]
    async fn worker_toma_y_entrega() {
        let h = Hub::new(Duration::from_secs(30));
        let w = h.registrar(info("gpu")).await;
        let h2 = h.clone();
        let espera = tokio::spawn(async move { h2.ejecutar("gpu", req(), Duration::from_secs(5)).await });
        let a = h.siguiente(&w, Duration::from_secs(2)).await.unwrap().expect("hay tarea");
        assert_eq!(a.request.max_pages, Some(2));
        assert!(h.entregar(&w, &a.task_id, Ok(BackendOutput { text: "hola".into(), ..Default::default() })).await);
        assert_eq!(espera.await.unwrap().unwrap().text, "hola");
        assert!(h.siguiente(&w, Duration::from_millis(50)).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn plazo_vencido_vuelve_a_la_cola() {
        let h = Hub::new(Duration::from_millis(10));
        let w1 = h.registrar(info("gpu")).await;
        let w2 = h.registrar(info("gpu")).await;
        let h2 = h.clone();
        let espera = tokio::spawn(async move { h2.ejecutar("gpu", req(), Duration::from_secs(5)).await });
        let a = h.siguiente(&w1, Duration::from_secs(2)).await.unwrap().unwrap();
        tokio::time::sleep(Duration::from_millis(30)).await;
        h.revisar_plazos().await;
        let b = h.siguiente(&w2, Duration::from_secs(2)).await.unwrap().unwrap();
        assert_eq!(a.task_id, b.task_id);
        assert!(!h.entregar(&w1, &a.task_id, Ok(BackendOutput::default())).await, "el primero ya no la tiene");
        assert!(h.entregar(&w2, &b.task_id, Ok(BackendOutput { text: "ok".into(), ..Default::default() })).await);
        assert_eq!(espera.await.unwrap().unwrap().text, "ok");
    }
}
