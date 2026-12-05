//! La API HTTP.
//!
//! Para un bot de n8n el camino es una sola llamada: `POST /v1/read` con el
//! archivo (o `source_url` de WhatsApp) y `document_type`. Si el documento
//! tarda más que `VLKR_READ_WAIT_SECONDS`, responde 202 con el id y sigue en
//! segundo plano (aviso por webhook o `GET /v1/jobs/{id}`).

use std::collections::{BTreeMap, HashMap};
use std::convert::Infallible;

use std::time::Duration;

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, FromRequest, Multipart, Path, Query, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use vlkr_core::backend::{BackendError, BackendOutput};
use vlkr_core::mime;

use crate::app::{sha256_hex, Aviso, Shared};
use crate::pool::WorkerInfo;
use crate::settings::{host_permitido, iguales};
use crate::store::{ahora, Job, JobState};

pub struct ApiError(StatusCode, &'static str, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.2, "code": self.1}))).into_response()
    }
}

fn mala(msg: impl Into<String>) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, "VLKR_E_BAD_REQUEST", msg.into())
}

fn no_existe() -> ApiError {
    ApiError(StatusCode::NOT_FOUND, "VLKR_E_NOT_FOUND", "no encontrado".into())
}

pub fn router(app: Shared) -> Router {
    let limite = app.settings.max_file_bytes + app.settings.max_file_bytes / 2 + 64 * 1024;
    let studio = app.settings.studio_dir.clone();
    let r = Router::new()
        .route("/v1/read", post(leer))
        .route("/v1/jobs", post(encolar).get(listar))
        .route("/v1/jobs/:id", get(ver))
        .route("/v1/jobs/:id/llm", get(ver_llm))
        .route("/v1/jobs/:id/input", get(ver_entrada))
        .route("/v1/events", get(eventos))
        .route("/v1/corrections", post(corregir))
        .route("/v1/corrections/export", get(exportar))
        .route("/v1/corrections/stats", get(estadisticas))
        .route("/v1/training/trigger", post(entrenar))
        .route("/v1/training/jobs", get(entrenamientos))
        .route("/v1/analytics/summary", get(analitica))
        .route("/v1/schemas", get(esquemas))
        .route("/v1/schemas/:tipo", get(esquema))
        .route("/v1/models", get(modelos))
        .route("/v1/pools", get(pools))
        .route("/v1/workers/register", post(registrar))
        .route("/v1/workers/:id/heartbeat", post(latir))
        .route("/v1/workers/:id/next", get(siguiente))
        .route("/v1/workers/:id/tasks/:task", post(entregar))
        .route("/ocr", post(ocr_contrato))
        .route("/metrics", get(metricas))
        .route("/health", get(salud))
        .route("/openapi.json", get(openapi));
    // VLKR Studio (estático) en /studio, si VLKR_STUDIO_DIR apunta a su build.
    // Las páginas son públicas; sus llamadas a /v1 siguen pidiendo clave.
    let r = match studio {
        Some(d) => {
            let indice = d.join("index.html");
            r.nest_service(
                "/studio",
                tower_http::services::ServeDir::new(d).fallback(tower_http::services::ServeFile::new(indice)),
            )
        }
        None => r,
    };
    r.layer(middleware::from_fn_with_state(app.clone(), autenticar))
        .layer(DefaultBodyLimit::max(limite))
        .with_state(app)
}

// ─────────────────────────────────────────────────────────────────────────────
// Autenticación
// ─────────────────────────────────────────────────────────────────────────────

fn clave_de(h: &HeaderMap) -> Option<String> {
    h.get("x-api-key")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
        .or_else(|| {
            h.get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.strip_prefix("Bearer "))
                .map(str::to_string)
        })
}

async fn autenticar(State(app): State<Shared>, req: Request, next: Next) -> Response {
    let ruta = req.uri().path().to_string();
    if ruta == "/health" || ruta == "/openapi.json" || ruta == "/studio" || ruta.starts_with("/studio/") {
        return next.run(req).await;
    }
    let dada = clave_de(req.headers());
    let valida = |lista: &[String]| dada.as_deref().is_some_and(|d| lista.iter().any(|k| iguales(k, d)));
    let s = &app.settings;
    let ok = if ruta.starts_with("/v1/workers/") {
        if !s.worker_tokens.is_empty() {
            valida(&s.worker_tokens)
        } else {
            s.api_keys.is_empty() || valida(&s.api_keys)
        }
    } else {
        s.api_keys.is_empty() || valida(&s.api_keys)
    };
    if ok {
        next.run(req).await
    } else {
        ApiError(StatusCode::UNAUTHORIZED, "VLKR_E_UNAUTHORIZED", "clave de API ausente o inválida".into()).into_response()
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Entrada de documentos
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Default, Debug)]
struct Entrada {
    bytes: Option<Vec<u8>>,
    filename: Option<String>,
    mime: Option<String>,
    source_url: Option<String>,
    document_type: Option<String>,
    route: Option<String>,
    min_confidence: Option<f64>,
    language: Option<String>,
    max_pages: Option<u32>,
    callback_url: Option<String>,
    /// Secreto para firmar los webhooks de este trabajo (cabecera `x-vlkr-callback-secret`, nunca en
    /// la URL): quien envía no necesita compartir `VLKR_WEBHOOK_SECRET` con el servidor.
    callback_secret: Option<String>,
    /// Días que se guarda el original de este trabajo una vez terminado (pisa
    /// `VLKR_INPUT_RETENTION_DAYS`).
    input_retention_days: Option<u64>,
    metadata: Option<serde_json::Map<String, Value>>,
}

/// `metadata`: un objeto JSON plano, de quien envía, que vlkr guarda y devuelve sin leerlo.
/// Pequeño a propósito: es para saber de dónde vino el documento, no para guardar datos.
fn metadata_valida(v: &str) -> Result<serde_json::Map<String, Value>, ApiError> {
    const MAX_BYTES: usize = 2048;
    const MAX_CLAVES: usize = 16;
    if v.len() > MAX_BYTES {
        return Err(mala(format!("metadata: máximo {MAX_BYTES} bytes")));
    }
    let m = match serde_json::from_str::<Value>(v) {
        Ok(Value::Object(m)) => m,
        _ => return Err(mala("metadata: un objeto JSON, p. ej. {\"source\":\"koe\"}")),
    };
    if m.len() > MAX_CLAVES {
        return Err(mala(format!("metadata: máximo {MAX_CLAVES} claves")));
    }
    for (k, x) in &m {
        if k.is_empty() || k.len() > 64 || !k.chars().all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c)) {
            return Err(mala("metadata: claves de letras, números, _ - . (máx. 64)"));
        }
        let simple = match x {
            Value::String(t) => t.chars().count() <= 256,
            Value::Number(_) | Value::Bool(_) | Value::Null => true,
            _ => false,
        };
        if !simple {
            return Err(mala(format!("metadata.{k}: solo textos (máx. 256), números, true/false o null")));
        }
    }
    Ok(m)
}

impl Entrada {
    fn campo(&mut self, nombre: &str, valor: String) -> Result<(), ApiError> {
        let v = valor.trim().to_string();
        if v.is_empty() {
            return Ok(());
        }
        match nombre {
            "source_url" => self.source_url = Some(v),
            "document_type" | "type" => {
                if v.len() > 64 || !v.chars().all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c)) {
                    return Err(mala("document_type: letras, números, _ - . (máx. 64)"));
                }
                self.document_type = Some(v.to_lowercase());
            }
            "route" => {
                if vlkr_core::recipe::Route::desde(&v).is_none() {
                    return Err(mala("route: cascade, cpu-only, direct-gpu, cpu-then-api o api-only"));
                }
                self.route = Some(v);
            }
            "min_confidence" => self.min_confidence = Some(v.parse().map_err(|_| mala("min_confidence: número"))?),
            "language" | "ocr_language" => {
                if v.len() > 32 || !v.chars().all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '_') {
                    return Err(mala("language: códigos como spa o spa+eng"));
                }
                self.language = Some(v);
            }
            "max_pages" => self.max_pages = Some(v.parse().map_err(|_| mala("max_pages: entero"))?),
            "callback_url" => self.callback_url = Some(v),
            "input_retention_days" => {
                let d: u64 = v.parse().map_err(|_| mala("input_retention_days: entero de días"))?;
                if !(1..=3650).contains(&d) {
                    return Err(mala("input_retention_days: de 1 a 3650 días"));
                }
                self.input_retention_days = Some(d);
            }
            "metadata" => self.metadata = Some(metadata_valida(&v)?),
            "filename" => self.filename = Some(v),
            _ => {}
        }
        Ok(())
    }
}

async fn leer_entrada(app: &Shared, params: HashMap<String, String>, req: Request) -> Result<Entrada, ApiError> {
    let mut e = Entrada::default();
    for (k, v) in params {
        e.campo(&k, v)?;
    }
    if let Some(s) = req.headers().get("x-vlkr-callback-secret").and_then(|v| v.to_str().ok()) {
        let s = s.trim();
        if s.len() < 16 || s.len() > 256 {
            return Err(mala("x-vlkr-callback-secret: de 16 a 256 caracteres"));
        }
        e.callback_secret = Some(s.to_string());
    }
    let tipo = req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if tipo.starts_with("multipart/form-data") {
        let mut mp = Multipart::from_request(req, &()).await.map_err(|e| mala(format!("multipart: {e}")))?;
        while let Some(f) = mp.next_field().await.map_err(|e| mala(format!("multipart: {e}")))? {
            let nombre = f.name().unwrap_or("").to_string();
            if nombre == "file" {
                e.filename = e.filename.or_else(|| f.file_name().map(str::to_string));
                e.mime = f.content_type().map(str::to_string);
                let b = f.bytes().await.map_err(|e| mala(format!("archivo: {e}")))?;
                e.bytes = Some(b.to_vec());
            } else {
                let v = f.text().await.map_err(|e| mala(format!("{nombre}: {e}")))?;
                e.campo(&nombre, v)?;
            }
        }
    } else if !tipo.is_empty() && !tipo.starts_with("application/x-www-form-urlencoded") && !tipo.starts_with("application/json") {
        // Cuerpo crudo: el archivo es el cuerpo y las opciones van en la query.
        let b = axum::body::to_bytes(req.into_body(), app.settings.max_file_bytes + 1)
            .await
            .map_err(|_| ApiError(StatusCode::PAYLOAD_TOO_LARGE, "VLKR_E_TOO_LARGE", "archivo demasiado grande".into()))?;
        e.mime = Some(tipo.split(';').next().unwrap_or("").trim().to_string());
        e.bytes = Some(b.to_vec());
    } else if tipo.starts_with("application/json") {
        let b = axum::body::to_bytes(req.into_body(), 64 * 1024).await.map_err(|_| mala("JSON demasiado grande"))?;
        let v: Value = serde_json::from_slice(&b).map_err(|e| mala(format!("JSON: {e}")))?;
        if let Some(m) = v.as_object() {
            for (k, x) in m {
                let s = match x {
                    Value::String(s) => s.clone(),
                    Value::Null => continue,
                    otro => otro.to_string(),
                };
                e.campo(k, s)?;
            }
        }
    }
    Ok(e)
}

async fn crear_trabajo(app: &Shared, mut e: Entrada, idem: Option<String>) -> Result<(Job, bool), ApiError> {
    if let Some(k) = &idem {
        if k.len() > 200 {
            return Err(mala("Idempotency-Key demasiado larga"));
        }
        if let Some(j) = app.store.por_idempotencia(k).await {
            return Ok((j, true));
        }
    }
    if let Some(cb) = &e.callback_url {
        host_permitido(cb, &app.settings.webhook_hosts).map_err(|m| mala(format!("callback_url: {m}")))?;
    }
    let bytes = match (e.bytes.take(), &e.source_url) {
        (Some(b), _) => b,
        (None, Some(u)) => {
            let (b, m) = app.descargar(u).await.map_err(|m| mala(format!("source_url: {m}")))?;
            e.mime = e.mime.or(m);
            if e.filename.is_none() {
                e.filename = url::Url::parse(u).ok().and_then(|x| x.path_segments()?.last().map(str::to_string));
            }
            b
        }
        (None, None) => return Err(mala("falta `file` o `source_url`")),
    };
    if bytes.is_empty() {
        return Err(mala("archivo vacío"));
    }
    if bytes.len() > app.settings.max_file_bytes {
        return Err(ApiError(StatusCode::PAYLOAD_TOO_LARGE, "VLKR_E_TOO_LARGE", "archivo demasiado grande".into()));
    }
    // El tipo se decide por contenido; el declarado solo vale si el contenido no lo dice.
    let detectado = mime::detect(&bytes).to_string();
    let mime_final = if detectado == "application/octet-stream" || detectado == "text/plain" {
        e.mime.clone().filter(|m| !m.is_empty()).unwrap_or(detectado)
    } else {
        detectado
    };
    let id = uuid::Uuid::new_v4().simple().to_string();
    let t = ahora();
    let job = Job {
        id,
        state: JobState::Pending,
        created_at: t,
        updated_at: t,
        filename: e.filename.map(|f| f.chars().take(200).collect()),
        mime: mime_final,
        size_bytes: bytes.len() as u64,
        sha256: sha256_hex(&bytes),
        document_type: e.document_type,
        route: e.route,
        min_confidence: e.min_confidence,
        language: e.language,
        max_pages: e.max_pages,
        callback_secret: e.callback_url.as_ref().and(e.callback_secret),
        callback_url: e.callback_url,
        idempotency_key: idem,
        result: None,
        error: None,
        review: None,
        metadata: e.metadata,
        input_deleted_at: None,
        input_retention_days: e.input_retention_days,
    };
    app.store
        .crear(&job, &bytes)
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, "VLKR_E_STORAGE", format!("almacenamiento: {e}")))?;
    Ok((job, false))
}

fn idempotencia(h: &HeaderMap) -> Option<String> {
    h.get("idempotency-key").and_then(|v| v.to_str().ok()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn con_id(job: &Job) -> Value {
    let mut v = serde_json::to_value(job.result.clone().unwrap_or_default()).unwrap_or(Value::Null);
    if let Some(m) = v.as_object_mut() {
        m.insert("job_id".into(), json!(job.id));
        m.insert("state".into(), json!(job.state));
        if let Some(md) = &job.metadata {
            m.insert("metadata".into(), json!(md));
        }
    }
    v
}

async fn leer(State(app): State<Shared>, Query(q): Query<HashMap<String, String>>, req: Request) -> Result<Response, ApiError> {
    let idem = idempotencia(req.headers());
    let e = leer_entrada(&app, q, req).await?;
    let (job, repetido) = crear_trabajo(&app, e, idem).await?;
    if repetido {
        let mut v = con_id(&job);
        v["idempotent_replay"] = json!(true);
        return Ok((StatusCode::OK, Json(v)).into_response());
    }
    let a = app.clone();
    let id = job.id.clone();
    let mut h = tokio::spawn(async move { a.procesar(id).await });
    let espera = Duration::from_secs(app.settings.read_wait_secs);
    if tokio::time::timeout(espera, &mut h).await.is_ok() {
        if let Some(j) = app.store.obtener(&job.id).await {
            if j.state == JobState::Done {
                return Ok((StatusCode::OK, Json(con_id(&j))).into_response());
            }
        }
    }
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({"job_id": job.id, "state": "running", "result_url": format!("/v1/jobs/{}", job.id)})),
    )
        .into_response())
}

async fn encolar(State(app): State<Shared>, Query(q): Query<HashMap<String, String>>, req: Request) -> Result<Response, ApiError> {
    let idem = idempotencia(req.headers());
    let e = leer_entrada(&app, q, req).await?;
    let (job, repetido) = crear_trabajo(&app, e, idem).await?;
    if !repetido {
        let a = app.clone();
        let id = job.id.clone();
        tokio::spawn(async move { a.procesar(id).await });
    }
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({
            "job_id": job.id,
            "state": if repetido { job.state } else { JobState::Pending },
            "idempotent_replay": repetido,
            "result_url": format!("/v1/jobs/{}", job.id),
        })),
    )
        .into_response())
}

#[derive(Deserialize)]
struct Limite {
    limit: Option<usize>,
}

async fn listar(State(app): State<Shared>, Query(q): Query<Limite>) -> Result<Json<Value>, ApiError> {
    let n = q.limit.unwrap_or(50).clamp(1, 500);
    let v = app
        .store
        .listar(n)
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, "VLKR_E_STORAGE", e.to_string()))?;
    Ok(Json(json!({"data": v.iter().map(Job::resumen).collect::<Vec<_>>()})))
}

async fn ver(State(app): State<Shared>, Path(id): Path<String>) -> Result<Json<Value>, ApiError> {
    let j = app.store.obtener(&id).await.ok_or_else(no_existe)?;
    let mut v = j.resumen();
    v["result"] = serde_json::to_value(&j.result).unwrap_or(Value::Null);
    v["review"] = serde_json::to_value(&j.review).unwrap_or(Value::Null);
    v["fields_final"] = json!(j.campos_finales());
    v["input_deleted_at"] = json!(j.input_deleted_at);
    Ok(Json(v))
}

async fn ver_llm(State(app): State<Shared>, Path(id): Path<String>) -> Result<Json<Value>, ApiError> {
    let j = app.store.obtener(&id).await.ok_or_else(no_existe)?;
    match &j.result {
        Some(r) => Ok(Json(r.llm_packet())),
        None => Err(ApiError(StatusCode::CONFLICT, "VLKR_E_NOT_READY", format!("el trabajo está {:?}", j.state))),
    }
}

async fn ver_entrada(State(app): State<Shared>, Path(id): Path<String>) -> Result<Response, ApiError> {
    let j = app.store.obtener(&id).await.ok_or_else(no_existe)?;
    if j.input_deleted_at.is_some() {
        return Err(ApiError(
            StatusCode::GONE,
            "VLKR_E_INPUT_DELETED",
            "el documento original se borró por retención (VLKR_INPUT_RETENTION_DAYS); el resultado sigue".into(),
        ));
    }
    let b = app.store.entrada(&id).await.ok_or_else(no_existe)?;
    Ok(([(header::CONTENT_TYPE, j.mime.clone())], Body::from(b)).into_response())
}

async fn eventos(State(app): State<Shared>) -> Sse<impl futures::Stream<Item = Result<Event, Infallible>>> {
    let rx = app.eventos.subscribe();
    let s = futures::stream::unfold(rx, |mut rx| async move {
        loop {
            match rx.recv().await {
                Ok(v) => return Some((Ok(Event::default().event("job").data(v.to_string())), rx)),
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => return None,
            }
        }
    });
    Sse::new(s).keep_alive(KeepAlive::default())
}

// ─────────────────────────────────────────────────────────────────────────────
// Revisión humana
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct Correccion {
    job_id: String,
    #[serde(default)]
    fields: BTreeMap<String, String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    reviewer: Option<String>,
    /// Marca la corrección como referencia del set gold.
    #[serde(default)]
    gold: bool,
}

async fn corregir(State(app): State<Shared>, Json(c): Json<Correccion>) -> Result<Json<Value>, ApiError> {
    let mut j = app.store.obtener(&c.job_id).await.ok_or_else(no_existe)?;
    if c.fields.is_empty() && c.text.is_none() {
        return Err(mala("envía `fields` o `text`"));
    }
    let reviewer = c.reviewer.map(|r| r.chars().take(100).collect::<String>());
    let original: BTreeMap<String, String> = j
        .result
        .as_ref()
        .map(|r| r.fields.iter().map(|(k, v)| (k.clone(), v.value.clone())).collect())
        .unwrap_or_default();
    let at = ahora();
    let linea = json!({
        "job_id": j.id,
        "at": at,
        "document_type": j.document_type,
        "reviewer": reviewer,
        "gold": c.gold,
        "fields": c.fields,
        "text": c.text,
        "original_fields": original,
        "original_text": j.result.as_ref().map(|r| r.text.clone()),
        "backend": j.result.as_ref().map(|r| r.route.backend.clone()),
    });
    app.store
        .agregar_correccion(&linea)
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, "VLKR_E_STORAGE", e.to_string()))?;
    // La corrección también queda en el trabajo: `GET /v1/jobs/{id}` da los campos finales.
    j.review.get_or_insert_with(Default::default).sumar(&c.fields, c.text.as_deref(), reviewer.as_deref(), c.gold, at);
    j.updated_at = at;
    app.store
        .guardar(&j)
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, "VLKR_E_STORAGE", e.to_string()))?;
    app.avisar(&j, Aviso::Corrected);
    Ok(Json(json!({"saved": true, "job_id": j.id, "fields_final": j.campos_finales()})))
}

#[derive(Deserialize)]
struct Exportar {
    /// Solo las marcadas como gold.
    #[serde(default)]
    gold: Option<bool>,
}

/// Correcciones como set gold (JSONL), la última por trabajo. Es el formato
/// que lee `vlkr eval run --dataset`.
async fn exportar(State(app): State<Shared>, Query(q): Query<Exportar>) -> Response {
    let (out, _) = crate::training::dataset_gold(&app, q.gold == Some(true)).await;
    ([(header::CONTENT_TYPE, "application/x-ndjson")], out).into_response()
}

async fn estadisticas(State(app): State<Shared>) -> Json<Value> {
    Json(crate::training::estadisticas_correcciones(&app).await)
}

#[derive(Deserialize, Default)]
struct Disparo {
    #[serde(default)]
    version: Option<String>,
}

async fn entrenar(State(app): State<Shared>, cuerpo: Option<Json<Disparo>>) -> Result<Response, ApiError> {
    let v = cuerpo.map(|Json(d)| d.version).unwrap_or_default();
    match crate::training::disparar(&app, v).await {
        Ok(e) => Ok((StatusCode::ACCEPTED, Json(json!(e))).into_response()),
        Err(m) => Err(ApiError(StatusCode::CONFLICT, "VLKR_E_TRAINING", m)),
    }
}

async fn entrenamientos(State(app): State<Shared>, Query(q): Query<Limite>) -> Json<Value> {
    let n = q.limit.unwrap_or(20).clamp(1, 200);
    Json(json!({"data": crate::training::listar(&app, n).await}))
}

#[derive(Deserialize)]
struct Ventana {
    days: Option<u64>,
}

async fn analitica(State(app): State<Shared>, Query(q): Query<Ventana>) -> Json<Value> {
    Json(crate::training::analitica(&app, q.days.unwrap_or(7).clamp(1, 365)).await)
}

// ─────────────────────────────────────────────────────────────────────────────
// Introspección
// ─────────────────────────────────────────────────────────────────────────────

fn esquema_de(app: &Shared, tipo: Option<&str>) -> Value {
    let r = app.cascade.recetas().para(tipo);
    json!({
        "document_type": tipo,
        "route": r.ruta().nombre(),
        "min_confidence": r.confianza_minima(),
        "required_fields": r.campos_obligatorios(),
        "fields": r.fields.clone().unwrap_or_default(),
        "validators": r.validators.clone().unwrap_or_default(),
    })
}

async fn esquemas(State(app): State<Shared>) -> Json<Value> {
    let tipos = app.cascade.recetas().tipos();
    Json(json!({
        "defaults": esquema_de(&app, None),
        "types": tipos.iter().map(|t| esquema_de(&app, Some(t))).collect::<Vec<_>>(),
    }))
}

async fn esquema(State(app): State<Shared>, Path(tipo): Path<String>) -> Result<Json<Value>, ApiError> {
    let t = tipo.to_lowercase();
    if !app.cascade.recetas().tipos().contains(&t) {
        return Err(no_existe());
    }
    Ok(Json(esquema_de(&app, Some(&t))))
}

async fn modelos(State(app): State<Shared>) -> Json<Value> {
    let niveles: BTreeMap<String, Value> = app
        .cascade
        .config()
        .tiers
        .iter()
        .map(|(n, bs)| {
            (
                n.to_string(),
                json!(bs.iter().map(|b| json!({"name": b.name(), "capabilities": b.capabilities()})).collect::<Vec<_>>()),
            )
        })
        .collect();
    Json(json!({"tiers": niveles}))
}

async fn pools(State(app): State<Shared>) -> Json<Value> {
    Json(json!({
        "workers": app.hub.estado_workers().await,
        "pending": app.hub.pendientes().await,
    }))
}

// ─────────────────────────────────────────────────────────────────────────────
// Workers
// ─────────────────────────────────────────────────────────────────────────────

async fn registrar(State(app): State<Shared>, Json(info): Json<WorkerInfo>) -> Result<Json<Value>, ApiError> {
    if info.pool.is_empty() || info.pool.len() > 64 || !info.pool.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err(mala("pool: letras, números, - y _"));
    }
    let id = app.hub.registrar(info).await;
    Ok(Json(json!({"worker_id": id, "lease_seconds": app.settings.task_lease_secs})))
}

async fn latir(State(app): State<Shared>, Path(id): Path<String>) -> Result<Json<Value>, ApiError> {
    if app.hub.latir(&id).await {
        Ok(Json(json!({"ok": true})))
    } else {
        Err(ApiError(StatusCode::GONE, "VLKR_E_WORKER_UNKNOWN", "worker desconocido: vuelve a registrarte".into()))
    }
}

#[derive(Deserialize)]
struct Espera {
    wait: Option<u64>,
}

async fn siguiente(State(app): State<Shared>, Path(id): Path<String>, Query(q): Query<Espera>) -> Result<Response, ApiError> {
    let espera = Duration::from_secs(q.wait.unwrap_or(25).clamp(1, 55));
    match app.hub.siguiente(&id, espera).await {
        Err(()) => Err(ApiError(StatusCode::GONE, "VLKR_E_WORKER_UNKNOWN", "worker desconocido: vuelve a registrarte".into())),
        Ok(None) => Ok(StatusCode::NO_CONTENT.into_response()),
        Ok(Some(a)) => Ok(Json(a).into_response()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Entrega {
    Ok(BackendOutput),
    Error(BackendError),
}

async fn entregar(
    State(app): State<Shared>,
    Path((id, tarea)): Path<(String, String)>,
    Json(e): Json<Entrega>,
) -> Result<Json<Value>, ApiError> {
    let r = match e {
        Entrega::Ok(o) => Ok(o),
        Entrega::Error(e) => Err(e),
    };
    if app.hub.entregar(&id, &tarea, r).await {
        Ok(Json(json!({"ok": true})))
    } else {
        Err(ApiError(StatusCode::CONFLICT, "VLKR_E_TASK_LOST", "la tarea ya no es de este worker".into()))
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Contrato `POST /ocr` (LiteParse y kon-ingesta)
// ─────────────────────────────────────────────────────────────────────────────

/// Responde el contrato `POST /ocr`: `{"results": [{text, bbox, confidence}]}`.
/// Además acepta el cuerpo crudo con `{"text": …}` de respuesta cuando se pide
/// `?format=text` (lo que espera `kon-ingesta` como `OCR_SIDECAR_URL`).
async fn ocr_contrato(State(app): State<Shared>, Query(q): Query<HashMap<String, String>>, req: Request) -> Result<Json<Value>, ApiError> {
    let solo_texto = q.get("format").is_some_and(|f| f == "text");
    let mut q = q;
    q.remove("format");
    let e = leer_entrada(&app, q, req).await?;
    let (job, _) = crear_trabajo(&app, e, None).await?;
    app.procesar(job.id.clone()).await;
    let j = app.store.obtener(&job.id).await.ok_or_else(no_existe)?;
    let r = j.result.unwrap_or_default();
    if solo_texto {
        return Ok(Json(json!({"text": r.text, "status": r.status, "job_id": j.id})));
    }
    let resultados: Vec<Value> = if r.words.is_empty() {
        r.text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| json!({"text": l.trim(), "bbox": [0, 0, 0, 0], "confidence": r.confidence.unwrap_or(0.0)}))
            .collect()
    } else {
        r.words
            .iter()
            .map(|w| {
                let b = w.bbox.unwrap_or([0.0; 4]);
                json!({"text": w.text, "bbox": [b[0], b[1], b[0] + b[2], b[1] + b[3]], "confidence": w.confidence.unwrap_or(0.0)})
            })
            .collect()
    };
    Ok(Json(json!({"results": resultados})))
}

// ─────────────────────────────────────────────────────────────────────────────
// Salud, métricas y contrato
// ─────────────────────────────────────────────────────────────────────────────

async fn salud(State(app): State<Shared>) -> Json<Value> {
    let vivos = app.hub.estado_workers().await.iter().filter(|w| w.alive).count();
    Json(json!({"status": "ok", "version": env!("CARGO_PKG_VERSION"), "workers_alive": vivos}))
}

async fn metricas(State(app): State<Shared>) -> Response {
    let pendientes: usize = app.hub.pendientes().await.values().sum();
    ([(header::CONTENT_TYPE, "text/plain; version=0.0.4")], app.metricas.prometheus(pendientes)).into_response()
}

async fn openapi() -> Json<Value> {
    Json(crate::openapi::documento())
}
