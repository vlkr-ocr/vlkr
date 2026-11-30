//! Entrenamiento, estadísticas de correcciones y analítica.
//!
//! vlkr PRODUCE el dataset; entrenar es trabajo de herramientas
//! especializadas, y no se empotra ninguna (arrastrarían torch y CUDA a un
//! producto que vive en CPU). `VLKR_TRAINING_COMMAND` es el comando que se
//! ejecuta, con `{dataset}`, `{version}` y `{job_id}` sustituidos. Se ejecuta
//! SIN shell: el comando se parte por espacios, así un valor no puede inyectar
//! otro comando. Si sale con 0, el entrenamiento cuenta como exitoso.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::app::Shared;
use crate::store::{ahora, JobState};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entrenamiento {
    pub id: String,
    pub version: String,
    pub state: String,
    pub started_at: u64,
    #[serde(default)]
    pub finished_at: Option<u64>,
    #[serde(default)]
    pub exit_code: Option<i32>,
    pub samples: usize,
    pub dataset: String,
    #[serde(default)]
    pub log_tail: String,
}

fn dir(app: &Shared) -> PathBuf {
    app.settings.data_dir.join("training")
}

/// Las correcciones como set gold (JSONL), la última por trabajo.
pub async fn dataset_gold(app: &Shared, solo_gold: bool) -> (String, usize) {
    let mut ultimas: BTreeMap<String, Value> = BTreeMap::new();
    for c in app.store.correcciones().await {
        if solo_gold && c["gold"] != json!(true) {
            continue;
        }
        if let Some(id) = c["job_id"].as_str() {
            ultimas.insert(id.to_string(), c);
        }
    }
    let base = app.store.dir_entradas();
    let mut out = String::new();
    let n = ultimas.len();
    for (id, c) in ultimas {
        let mut campos = c["original_fields"].as_object().cloned().unwrap_or_default();
        if let Some(m) = c["fields"].as_object() {
            for (k, v) in m {
                campos.insert(k.clone(), v.clone());
            }
        }
        let linea = json!({
            "file": base.join(&id).to_string_lossy(),
            "document_type": c["document_type"],
            "text": c["text"].as_str().map(str::to_string).or_else(|| c["original_text"].as_str().map(str::to_string)),
            "fields": campos,
            // Pares (lo que leyó el OCR, lo que decía): material del corrector post-OCR.
            "pairs": c["fields"].as_object().map(|m| m.iter().map(|(k, v)| json!({
                "field": k,
                "ocr": c["original_fields"][k],
                "correct": v,
            })).collect::<Vec<_>>()).unwrap_or_default(),
        });
        out.push_str(&linea.to_string());
        out.push('\n');
    }
    (out, n)
}

pub async fn estadisticas_correcciones(app: &Shared) -> Value {
    let todas = app.store.correcciones().await;
    let mut por_campo: BTreeMap<String, u64> = BTreeMap::new();
    let mut trabajos = std::collections::BTreeSet::new();
    let mut gold = 0;
    for c in &todas {
        if c["gold"] == json!(true) {
            gold += 1;
        }
        if let Some(id) = c["job_id"].as_str() {
            trabajos.insert(id.to_string());
        }
        for k in c["fields"].as_object().into_iter().flat_map(|m| m.keys()) {
            *por_campo.entry(k.clone()).or_default() += 1;
        }
    }
    let umbral: u64 = std::env::var("VLKR_TRAINING_THRESHOLD").ok().and_then(|v| v.parse().ok()).unwrap_or(50);
    json!({
        "total": todas.len(),
        "gold": gold,
        "jobs_corrected": trabajos.len(),
        "by_field": por_campo,
        "training_threshold": umbral,
        "ready_for_training": trabajos.len() as u64 >= umbral,
        "training_configured": std::env::var("VLKR_TRAINING_COMMAND").is_ok_and(|v| !v.trim().is_empty()),
    })
}

/// Lanza un entrenamiento en segundo plano. Error si no hay comando o datos.
pub async fn disparar(app: &Shared, version: Option<String>) -> Result<Entrenamiento, String> {
    let comando = std::env::var("VLKR_TRAINING_COMMAND")
        .ok()
        .filter(|c| !c.trim().is_empty())
        .ok_or("VLKR_TRAINING_COMMAND no está configurado en este servidor")?;
    let (dataset, n) = dataset_gold(app, false).await;
    if n == 0 {
        return Err("no hay correcciones con las que entrenar".into());
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    let version = version
        .filter(|v| !v.is_empty() && v.len() <= 64 && v.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)))
        .unwrap_or_else(|| format!("v{}", ahora()));
    let carpeta = dir(app).join(&id);
    tokio::fs::create_dir_all(&carpeta).await.map_err(|e| e.to_string())?;
    let ruta = carpeta.join("dataset.jsonl");
    tokio::fs::write(&ruta, dataset).await.map_err(|e| e.to_string())?;
    let mut e = Entrenamiento {
        id: id.clone(),
        version: version.clone(),
        state: "running".into(),
        started_at: ahora(),
        finished_at: None,
        exit_code: None,
        samples: n,
        dataset: ruta.to_string_lossy().into(),
        log_tail: String::new(),
    };
    guardar(app, &e).await;

    let partes: Vec<String> = comando
        .split_whitespace()
        .map(|p| p.replace("{dataset}", &e.dataset).replace("{version}", &version).replace("{job_id}", &id))
        .collect();
    let app = app.clone();
    let mut copia = e.clone();
    tokio::spawn(async move {
        let salida = tokio::process::Command::new(&partes[0]).args(&partes[1..]).output().await;
        copia.finished_at = Some(ahora());
        match salida {
            Ok(o) => {
                copia.exit_code = o.status.code();
                copia.state = if o.status.success() { "succeeded" } else { "failed" }.into();
                let log = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
                let n = log.chars().count();
                copia.log_tail = log.chars().skip(n.saturating_sub(4000)).collect();
            }
            Err(err) => {
                copia.state = "failed".into();
                copia.log_tail = format!("no se pudo ejecutar el comando: {err}");
            }
        }
        guardar(&app, &copia).await;
    });
    e.state = "running".into();
    Ok(e)
}

async fn guardar(app: &Shared, e: &Entrenamiento) {
    let d = dir(app);
    let _ = tokio::fs::create_dir_all(&d).await;
    if let Ok(t) = serde_json::to_vec_pretty(e) {
        let _ = tokio::fs::write(d.join(format!("{}.json", e.id)), t).await;
    }
}

pub async fn listar(app: &Shared, limite: usize) -> Vec<Entrenamiento> {
    let mut v = Vec::new();
    if let Ok(mut rd) = tokio::fs::read_dir(dir(app)).await {
        while let Ok(Some(e)) = rd.next_entry().await {
            if e.path().extension().is_some_and(|x| x == "json") {
                if let Ok(t) = tokio::fs::read(e.path()).await {
                    if let Ok(x) = serde_json::from_slice::<Entrenamiento>(&t) {
                        v.push(x);
                    }
                }
            }
        }
    }
    v.sort_by(|a, b| b.started_at.cmp(&a.started_at));
    v.truncate(limite);
    v
}

/// Analítica de una ventana de días: por estado, nivel, backend y tipo.
pub async fn analitica(app: &Shared, dias: u64) -> Value {
    let desde = ahora().saturating_sub(dias.max(1) * 86_400);
    let trabajos = app.store.listar(usize::MAX).await.unwrap_or_default();
    let mut por_estado: BTreeMap<String, u64> = BTreeMap::new();
    let mut por_nivel: BTreeMap<String, u64> = BTreeMap::new();
    let mut por_backend: BTreeMap<String, u64> = BTreeMap::new();
    let mut por_tipo: BTreeMap<String, u64> = BTreeMap::new();
    let mut por_dia: BTreeMap<u64, u64> = BTreeMap::new();
    let (mut total, mut fallidos, mut ms, mut externas, mut paginas, mut escalados) = (0u64, 0u64, 0u64, 0u64, 0u64, 0u64);
    for j in trabajos.iter().filter(|j| j.created_at >= desde) {
        total += 1;
        *por_dia.entry(j.created_at / 86_400 * 86_400).or_default() += 1;
        *por_tipo.entry(j.document_type.clone().unwrap_or_else(|| "(sin tipo)".into())).or_default() += 1;
        if j.state == JobState::Failed {
            fallidos += 1;
        }
        if let Some(r) = &j.result {
            let estado = serde_json::to_value(r.status).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
            *por_estado.entry(estado).or_default() += 1;
            *por_nivel.entry(r.route.tier.to_string()).or_default() += 1;
            *por_backend.entry(r.route.backend.clone()).or_default() += 1;
            ms += r.timing_ms;
            externas += r.cost.external_calls as u64;
            paginas += r.cost.pages as u64;
            if r.route.escalated {
                escalados += 1;
            }
        }
    }
    let terminados = por_estado.values().sum::<u64>().max(1);
    json!({
        "days": dias,
        "total": total,
        "failed": fallidos,
        "by_status": por_estado,
        "by_tier": por_nivel,
        "by_backend": por_backend,
        "by_document_type": por_tipo,
        "by_day": por_dia.iter().map(|(d, n)| json!({"day": d, "count": n})).collect::<Vec<_>>(),
        "review_rate": (*por_estado.get("review").unwrap_or(&0) as f64) / terminados as f64,
        "escalation_rate": escalados as f64 / terminados as f64,
        "mean_ms": if total > 0 { ms as f64 / total as f64 } else { 0.0 },
        "external_calls": externas,
        "pages": paginas,
    })
}
