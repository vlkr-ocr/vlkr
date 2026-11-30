//! El set gold: JSONL, una línea por documento. Es el mismo formato que
//! exporta el dataset de correcciones, así lo que un humano corrige en VLKR
//! Studio se convierte en set de evaluación sin conversión.
//!
//! ```json
//! {"file": "facturas/f1.pdf", "document_type": "invoice", "text": "…", "fields": {"total": "1070.00"}}
//! ```

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

#[derive(Debug, thiserror::Error)]
pub enum DatasetError {
    #[error("{0}")]
    Invalido(String),
    #[error("no se pudo leer {0}: {1}")]
    Lectura(String, String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct GoldDocument {
    pub file: PathBuf,
    /// La ruta tal como aparece en el set: identifica al documento entre reportes.
    pub file_label: String,
    pub text: Option<String>,
    pub fields: BTreeMap<String, String>,
    pub document_type: Option<String>,
}

impl GoldDocument {
    pub fn has_text_reference(&self) -> bool {
        self.text.as_deref().is_some_and(|t| !t.trim().is_empty())
    }
    pub fn has_field_reference(&self) -> bool {
        !self.fields.is_empty()
    }
}

/// Lee un JSONL de gold. Las rutas relativas se resuelven contra la carpeta
/// del propio JSONL (o `base`), así el set se puede mover sin reescribirlo.
pub fn load_dataset(ruta: &Path, base: Option<&Path>) -> Result<Vec<GoldDocument>, DatasetError> {
    let contenido = std::fs::read_to_string(ruta)
        .map_err(|e| DatasetError::Lectura(ruta.display().to_string(), e.to_string()))?;
    let raiz = base
        .map(Path::to_path_buf)
        .unwrap_or_else(|| ruta.parent().map(Path::to_path_buf).unwrap_or_default());
    let nombre = ruta.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();

    let mut docs = Vec::new();
    for (i, linea) in contenido.lines().enumerate() {
        let linea = linea.trim();
        if linea.is_empty() || linea.starts_with('#') {
            continue;
        }
        let donde = format!("{nombre}:{}", i + 1);
        let v: Value = serde_json::from_str(linea)
            .map_err(|e| DatasetError::Invalido(format!("{donde} JSON inválido: {e}")))?;
        let archivo = v
            .get("file")
            .or_else(|| v.get("filename"))
            .and_then(Value::as_str)
            .ok_or_else(|| DatasetError::Invalido(format!("{donde} falta 'file'")))?;
        let campos = match v.get("fields") {
            None | Some(Value::Null) => BTreeMap::new(),
            Some(Value::Object(m)) => m
                .iter()
                .map(|(k, x)| {
                    let s = match x {
                        Value::Null => String::new(),
                        Value::String(s) => s.clone(),
                        otro => otro.to_string(),
                    };
                    (k.clone(), s)
                })
                .collect(),
            Some(_) => return Err(DatasetError::Invalido(format!("{donde} 'fields' debe ser un objeto"))),
        };
        let p = Path::new(archivo);
        let doc = GoldDocument {
            file: if p.is_absolute() { p.to_path_buf() } else { raiz.join(p) },
            file_label: archivo.to_string(),
            text: v.get("text").and_then(Value::as_str).map(str::to_string),
            fields: campos,
            document_type: v.get("document_type").and_then(Value::as_str).map(str::to_string),
        };
        if !doc.has_text_reference() && !doc.has_field_reference() {
            return Err(DatasetError::Invalido(format!("{donde} no tiene ni 'text' ni 'fields': no mide nada")));
        }
        docs.push(doc);
    }
    if docs.is_empty() {
        return Err(DatasetError::Invalido(format!("{nombre}: el set está vacío")));
    }
    Ok(docs)
}

pub fn missing_files(docs: &[GoldDocument]) -> Vec<PathBuf> {
    docs.iter().filter(|d| !d.file.exists()).map(|d| d.file.clone()).collect()
}
