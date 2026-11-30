//! La forma del resultado. Una sola, igual para todas las rutas y backends:
//! quien llama (un bot de n8n, un kon de Kitsuden) nunca tiene que saber por
//! dónde pasó el documento para leerlo.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Lo primero que mira un bot.
///
/// - `ok`: los campos requeridos están y validan; se puede seguir.
/// - `review`: hay algo dudoso; un humano (o el propio usuario) debe confirmar.
/// - `unreadable`: no se pudo leer; pedir otra foto.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Ok,
    #[default]
    Review,
    Unreadable,
}

/// Caja en píxeles de la página renderizada: `[x, y, ancho, alto]`.
pub type BBox = [f32; 4];

/// Una palabra leída por OCR, con su posición cuando el backend la da.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub text: String,
    /// 0.0–1.0. `None` si el backend no da confianza por palabra.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bbox: Option<BBox>,
    /// Página, desde 1.
    #[serde(default = "una")]
    pub page: u32,
}

fn una() -> u32 {
    1
}

/// Un campo extraído.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldValue {
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
    /// `Some(true)` pasó su validador, `Some(false)` lo falló, `None` no tiene.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valid: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bbox: Option<BBox>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
}

/// Una tabla como filas de celdas de texto.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Table {
    pub page: u32,
    pub rows: Vec<Vec<String>>,
}

/// Por dónde pasó el documento.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct RouteInfo {
    /// La ruta resuelta (`cascade`, `cpu-only`…).
    pub route: String,
    /// Niveles intentados, en orden.
    pub tiers_tried: Vec<u8>,
    /// Backends intentados, en orden (`ppocr`, `vision-local`…).
    pub backends_tried: Vec<String>,
    /// El backend cuyo resultado se devolvió.
    pub backend: String,
    /// El nivel de ese backend.
    pub tier: u8,
    /// `true` si se pasó del primer nivel intentado.
    pub escalated: bool,
}

/// Lo que costó, para que nunca sea una sorpresa.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Cost {
    /// Llamadas a servicios fuera de este servidor (API de pago, workers remotos).
    pub external_calls: u32,
    /// `true` si el documento salió de esta máquina (API externa o worker).
    pub left_server: bool,
    pub pages: u32,
}

/// El resultado completo de leer un documento.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ReadResult {
    pub status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_type: Option<String>,
    #[serde(default)]
    pub fields: BTreeMap<String, FieldValue>,
    #[serde(default)]
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub markdown: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tables: Vec<Table>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<Word>,
    /// Confianza global 0.0–1.0 del texto, si el backend la da y es fiable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
    pub needs_review: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub review_reasons: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    pub route: RouteInfo,
    pub cost: Cost,
    pub timing_ms: u64,
    #[serde(default)]
    pub source: SourceInfo,
}

/// Lo que se sabe del archivo de entrada.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct SourceInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    pub mime: String,
    pub size_bytes: u64,
    #[serde(default)]
    pub sha256: String,
}

impl ReadResult {
    /// Un resultado vacío marcado como ilegible, con su motivo.
    pub fn unreadable(motivo: impl Into<String>) -> Self {
        let motivo = motivo.into();
        ReadResult {
            status: Status::Unreadable,
            needs_review: true,
            review_reasons: vec![motivo],
            ..Default::default()
        }
    }

    /// Paquete pensado para pasarle a un LLM: texto estructurado + campos +
    /// si hay que revisarlo. Es lo que devuelve `GET /v1/jobs/{id}/llm`.
    pub fn llm_packet(&self) -> serde_json::Value {
        serde_json::json!({
            "status": self.status,
            "document_type": self.document_type,
            "markdown": self.markdown.clone().unwrap_or_else(|| self.text.clone()),
            "fields": self.fields.iter().map(|(k, v)| (k.clone(), v.value.clone())).collect::<BTreeMap<_, _>>(),
            "needs_review": self.needs_review,
            "review_reasons": self.review_reasons,
        })
    }
}
