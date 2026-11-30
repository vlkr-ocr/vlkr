//! Backend de Google Cloud Vision (`DOCUMENT_TEXT_DETECTION`).
//!
//! Devuelve palabras con caja y confianza propia, que sí sirve para decidir.
//! La clave va en la cabecera `x-goog-api-key`, nunca en la URL (las URL
//! acaban en registros). Document AI necesita cuenta de servicio y firma de
//! tokens; queda pendiente.

use async_trait::async_trait;
use base64::Engine;
use serde_json::{json, Value};
use vlkr_core::backend::{Backend, BackendError, BackendOutput, Capabilities, ReadRequest};
use vlkr_core::types::Word;

use crate::openai::error_http;
use crate::raster;

#[derive(Debug, Clone)]
pub struct GoogleVision {
    pub nombre: String,
    pub api_key_env: String,
    pub endpoint: String,
    pub cliente: reqwest::Client,
}

impl GoogleVision {
    pub fn new(nombre: &str, api_key_env: &str) -> Self {
        GoogleVision {
            nombre: nombre.into(),
            api_key_env: api_key_env.into(),
            endpoint: "https://vision.googleapis.com/v1/images:annotate".into(),
            cliente: reqwest::Client::new(),
        }
    }
}

/// `spa+eng` (Tesseract) → `["es", "en"]` (Google).
pub fn idiomas(lang: &str) -> Vec<String> {
    lang.split('+')
        .filter_map(|l| match l.trim() {
            "spa" => Some("es"),
            "eng" => Some("en"),
            "por" => Some("pt"),
            "fra" => Some("fr"),
            "deu" => Some("de"),
            "ita" => Some("it"),
            _ => None,
        })
        .map(str::to_string)
        .collect()
}

fn caja(v: &Value) -> Option<[f32; 4]> {
    let vs = v["boundingBox"]["vertices"].as_array()?;
    let xs: Vec<f32> = vs.iter().map(|p| p["x"].as_f64().unwrap_or(0.0) as f32).collect();
    let ys: Vec<f32> = vs.iter().map(|p| p["y"].as_f64().unwrap_or(0.0) as f32).collect();
    let (x0, x1) = (xs.iter().cloned().fold(f32::MAX, f32::min), xs.iter().cloned().fold(0.0, f32::max));
    let (y0, y1) = (ys.iter().cloned().fold(f32::MAX, f32::min), ys.iter().cloned().fold(0.0, f32::max));
    Some([x0, y0, x1 - x0, y1 - y0])
}

/// Palabras de un `fullTextAnnotation`.
pub fn palabras(anotacion: &Value, pagina: u32) -> Vec<Word> {
    let mut out = Vec::new();
    for p in anotacion["pages"].as_array().into_iter().flatten() {
        for b in p["blocks"].as_array().into_iter().flatten() {
            for par in b["paragraphs"].as_array().into_iter().flatten() {
                for w in par["words"].as_array().into_iter().flatten() {
                    let texto: String = w["symbols"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|s| s["text"].as_str())
                        .collect();
                    if texto.is_empty() {
                        continue;
                    }
                    out.push(Word {
                        text: texto,
                        confidence: w["confidence"].as_f64().map(|c| c as f32),
                        bbox: caja(w),
                        page: pagina,
                    });
                }
            }
        }
    }
    out
}

#[async_trait]
impl Backend for GoogleVision {
    fn name(&self) -> &str {
        &self.nombre
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities { pdf: true, images: true, words: true, confidence_trusted: true, external: true, ..Default::default() }
    }

    async fn read(&self, req: &ReadRequest) -> Result<BackendOutput, BackendError> {
        let clave = std::env::var(&self.api_key_env)
            .ok()
            .filter(|k| !k.trim().is_empty())
            .ok_or_else(|| BackendError::Configuracion(format!("falta la clave en {}", self.api_key_env)))?;
        let imgs = raster::como_imagenes(&req.bytes, &req.mime, req.dpi, req.max_pages).await?;
        let hints = idiomas(&req.language);
        let peticiones: Vec<Value> = imgs
            .iter()
            .map(|(b, _)| {
                json!({
                    "image": {"content": base64::engine::general_purpose::STANDARD.encode(b)},
                    "features": [{"type": "DOCUMENT_TEXT_DETECTION"}],
                    "imageContext": {"languageHints": hints},
                })
            })
            .collect();
        let resp = self
            .cliente
            .post(&self.endpoint)
            .header("x-goog-api-key", clave.trim())
            .json(&json!({"requests": peticiones}))
            .send()
            .await
            .map_err(|e| BackendError::Temporal(format!("{}: {e}", self.nombre)))?;
        let estado = resp.status();
        let texto = resp.text().await.unwrap_or_default();
        if !estado.is_success() {
            return Err(error_http(estado, &texto, &self.nombre));
        }
        let v: Value = serde_json::from_str(&texto)
            .map_err(|e| BackendError::Permanente(format!("{}: respuesta no JSON: {e}", self.nombre)))?;
        let mut textos = Vec::new();
        let mut todas = Vec::new();
        for (i, r) in v["responses"].as_array().into_iter().flatten().enumerate() {
            if let Some(m) = r["error"]["message"].as_str() {
                return Err(BackendError::Permanente(format!("{}: {m}", self.nombre)));
            }
            let a = &r["fullTextAnnotation"];
            textos.push(a["text"].as_str().unwrap_or("").trim().to_string());
            todas.extend(palabras(a, i as u32 + 1));
        }
        Ok(BackendOutput { text: textos.join("\n\n"), words: todas, pages: imgs.len() as u32, ..Default::default() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lee_palabras_de_vision() {
        let a = json!({"pages": [{"blocks": [{"paragraphs": [{"words": [
            {"symbols": [{"text": "R"}, {"text": "U"}, {"text": "C"}], "confidence": 0.98,
             "boundingBox": {"vertices": [{"x": 10, "y": 5}, {"x": 40, "y": 5}, {"x": 40, "y": 20}, {"x": 10, "y": 20}]}}
        ]}]}]}]});
        let w = palabras(&a, 1);
        assert_eq!(w[0].text, "RUC");
        assert_eq!(w[0].bbox, Some([10.0, 5.0, 30.0, 15.0]));
        assert_eq!(idiomas("spa+eng"), vec!["es", "en"]);
    }
}
