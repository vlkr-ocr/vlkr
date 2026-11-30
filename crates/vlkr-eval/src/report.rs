//! El reporte de evaluación: autocontenido y serializable, con el mismo
//! formato (`schema_version: 1`) que `vekocr.eval`.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{json, Value};

use crate::metrics::FieldScore;

pub const REPORT_SCHEMA_VERSION: u64 = 1;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DocumentResult {
    pub file: String,
    pub document_type: Option<String>,
    pub cer: Option<f64>,
    pub wer: Option<f64>,
    pub field_score: FieldScore,
    pub mismatches: Vec<BTreeMap<String, String>>,
    pub engine: Option<String>,
    pub confidence: Option<f64>,
    pub processing_time_ms: u64,
    pub error: Option<String>,
}

impl DocumentResult {
    pub fn failed(&self) -> bool {
        self.error.is_some()
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct EvaluationReport {
    pub label: String,
    pub documents: Vec<DocumentResult>,
    pub field_total: FieldScore,
    pub field_breakdown: BTreeMap<String, FieldScore>,
    pub normalization: BTreeMap<String, bool>,
    pub numeric_tolerance: f64,
    pub metadata: BTreeMap<String, Value>,
}

fn r4(x: f64) -> f64 {
    (x * 10_000.0).round() / 10_000.0
}

impl EvaluationReport {
    pub fn evaluated(&self) -> usize {
        self.documents.iter().filter(|d| !d.failed()).count()
    }
    pub fn failed(&self) -> usize {
        self.documents.iter().filter(|d| d.failed()).count()
    }
    pub fn failure_rate(&self) -> f64 {
        if self.documents.is_empty() {
            0.0
        } else {
            self.failed() as f64 / self.documents.len() as f64
        }
    }
    fn media(&self, f: impl Fn(&DocumentResult) -> Option<f64>) -> Option<f64> {
        let v: Vec<f64> = self.documents.iter().filter(|d| !d.failed()).filter_map(f).collect();
        if v.is_empty() {
            None
        } else {
            Some(v.iter().sum::<f64>() / v.len() as f64)
        }
    }
    pub fn mean_cer(&self) -> Option<f64> {
        self.media(|d| d.cer)
    }
    pub fn mean_wer(&self) -> Option<f64> {
        self.media(|d| d.wer)
    }
    pub fn field_f1(&self) -> f64 {
        self.field_total.f1()
    }
    pub fn mean_processing_time_ms(&self) -> f64 {
        self.media(|d| Some(d.processing_time_ms as f64)).unwrap_or(0.0)
    }

    /// Los peores del set: por dónde empezar a etiquetar más datos.
    pub fn worst_documents(&self, limite: usize) -> Vec<&DocumentResult> {
        let mut v: Vec<&DocumentResult> =
            self.documents.iter().filter(|d| !d.failed() && d.cer.is_some()).collect();
        v.sort_by(|a, b| b.cer.partial_cmp(&a.cer).unwrap_or(std::cmp::Ordering::Equal));
        v.truncate(limite);
        v
    }

    pub fn as_json(&self) -> Value {
        json!({
            "schema_version": REPORT_SCHEMA_VERSION,
            "label": self.label,
            "summary": {
                "documents": self.documents.len(),
                "evaluated": self.evaluated(),
                "failed": self.failed(),
                "failure_rate": r4(self.failure_rate()),
                "mean_cer": self.mean_cer().map(r4),
                "mean_wer": self.mean_wer().map(r4),
                "field_f1": r4(self.field_f1()),
                "mean_processing_time_ms": (self.mean_processing_time_ms() * 10.0).round() / 10.0,
            },
            "fields": {
                "total": self.field_total.as_json(),
                "breakdown": self.field_breakdown.iter().map(|(k, v)| (k.clone(), v.as_json())).collect::<serde_json::Map<_, _>>(),
            },
            "config": {
                "normalization": self.normalization,
                "numeric_tolerance": self.numeric_tolerance,
            },
            "metadata": self.metadata,
            "documents": self.documents.iter().map(|d| json!({
                "file": d.file,
                "document_type": d.document_type,
                "cer": d.cer.map(r4),
                "wer": d.wer.map(r4),
                "fields": d.field_score.as_json(),
                "mismatches": d.mismatches,
                "engine": d.engine,
                "confidence": d.confidence,
                "processing_time_ms": d.processing_time_ms,
                "error": d.error,
            })).collect::<Vec<_>>(),
        })
    }

    pub fn save(&self, ruta: &Path) -> std::io::Result<()> {
        if let Some(p) = ruta.parent() {
            std::fs::create_dir_all(p)?;
        }
        std::fs::write(ruta, serde_json::to_string_pretty(&self.as_json()).unwrap_or_default())
    }

    pub fn load(ruta: &Path) -> Result<EvaluationReport, String> {
        let t = std::fs::read_to_string(ruta).map_err(|e| format!("{}: {e}", ruta.display()))?;
        let v: Value = serde_json::from_str(&t).map_err(|e| format!("{}: {e}", ruta.display()))?;
        let version = v.get("schema_version").and_then(Value::as_u64);
        if version != Some(REPORT_SCHEMA_VERSION) {
            return Err(format!(
                "reporte con schema_version={version:?}; se espera {REPORT_SCHEMA_VERSION}. Regenera la línea base."
            ));
        }
        Ok(EvaluationReport::from_json(&v))
    }

    pub fn from_json(v: &Value) -> EvaluationReport {
        let s = |x: &Value, k: &str| x.get(k).and_then(Value::as_str).map(str::to_string);
        let f = |x: &Value, k: &str| x.get(k).and_then(Value::as_f64);
        let documentos = v
            .get("documents")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|d| DocumentResult {
                        file: s(d, "file").unwrap_or_default(),
                        document_type: s(d, "document_type"),
                        cer: f(d, "cer"),
                        wer: f(d, "wer"),
                        field_score: FieldScore::from_json(d.get("fields").unwrap_or(&Value::Null)),
                        mismatches: d
                            .get("mismatches")
                            .and_then(|m| serde_json::from_value(m.clone()).ok())
                            .unwrap_or_default(),
                        engine: s(d, "engine"),
                        confidence: f(d, "confidence"),
                        processing_time_ms: d.get("processing_time_ms").and_then(Value::as_u64).unwrap_or(0),
                        error: s(d, "error"),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let campos = v.get("fields").cloned().unwrap_or(Value::Null);
        let config = v.get("config").cloned().unwrap_or(Value::Null);
        EvaluationReport {
            label: s(v, "label").unwrap_or_else(|| "sin-etiqueta".into()),
            documents: documentos,
            field_total: FieldScore::from_json(campos.get("total").unwrap_or(&Value::Null)),
            field_breakdown: campos
                .get("breakdown")
                .and_then(Value::as_object)
                .map(|m| m.iter().map(|(k, x)| (k.clone(), FieldScore::from_json(x))).collect())
                .unwrap_or_default(),
            normalization: config
                .get("normalization")
                .and_then(|n| serde_json::from_value(n.clone()).ok())
                .unwrap_or_default(),
            numeric_tolerance: f(&config, "numeric_tolerance").unwrap_or(0.0),
            metadata: v
                .get("metadata")
                .and_then(|m| serde_json::from_value(m.clone()).ok())
                .unwrap_or_default(),
        }
    }

    pub fn to_markdown(&self) -> String {
        let pct = |x: Option<f64>| x.map(|v| format!("{:.2}%", v * 100.0)).unwrap_or_else(|| "n/d".into());
        let mut l = vec![
            format!("# Evaluación — {}", self.label),
            String::new(),
            format!(
                "- Documentos: **{}** ({} evaluados, {} fallidos)",
                self.documents.len(),
                self.evaluated(),
                self.failed()
            ),
            format!("- CER medio: **{}** · WER medio: **{}**", pct(self.mean_cer()), pct(self.mean_wer())),
            format!(
                "- F1 de campos: **{:.3}** (precision {:.3}, recall {:.3})",
                self.field_f1(),
                self.field_total.precision(),
                self.field_total.recall()
            ),
            format!("- Tiempo medio: {:.0} ms", self.mean_processing_time_ms()),
        ];
        let peores = self.worst_documents(5);
        if !peores.is_empty() {
            l.push(String::new());
            l.push("## Peores documentos".into());
            l.push(String::new());
            for d in peores {
                l.push(format!("- `{}` — CER {}", d.file, pct(d.cer)));
            }
        }
        l.join("\n")
    }
}
