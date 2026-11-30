//! Cualquier servidor OCR con el contrato `POST /ocr` (el que usa LiteParse):
//!
//! ```text
//! POST /ocr  multipart: file, language
//! → {"results": [{"text": "…", "bbox": [x1, y1, x2, y2], "confidence": 0.97,
//!                 "words": [{"text": "…", "bbox": [x1, y1, x2, y2]}]}]}
//! ```
//!
//! Hay servidores de referencia para RapidOCR, PaddleOCR, EasyOCR y Surya: así
//! un modelo que solo existe en Python entra a la cascada sin código nuevo.

use async_trait::async_trait;
use serde_json::Value;
use vlkr_core::backend::{Backend, BackendError, BackendOutput, Capabilities, ReadRequest};
use vlkr_core::types::Word;

use crate::openai::error_http;
use crate::raster;

#[derive(Debug, Clone)]
pub struct OcrHttp {
    pub nombre: String,
    pub url: String,
    pub externo: bool,
    pub confianza_fiable: bool,
    pub cliente: reqwest::Client,
}

impl OcrHttp {
    pub fn new(nombre: &str, url: &str) -> Self {
        OcrHttp {
            nombre: nombre.into(),
            url: url.into(),
            externo: !crate::openai::es_local(url),
            confianza_fiable: true,
            cliente: reqwest::Client::new(),
        }
    }
}

fn caja(v: &Value) -> Option<[f32; 4]> {
    let a = v.as_array()?;
    if a.len() < 4 {
        return None;
    }
    let n: Vec<f32> = a.iter().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect();
    Some([n[0], n[1], (n[2] - n[0]).max(0.0), (n[3] - n[1]).max(0.0)])
}

/// Convierte la respuesta del contrato en texto (una línea por resultado) y palabras.
pub fn convertir(v: &Value, pagina: u32) -> (String, Vec<Word>) {
    let mut lineas = Vec::new();
    let mut palabras = Vec::new();
    for r in v["results"].as_array().into_iter().flatten() {
        let texto = r["text"].as_str().unwrap_or("").trim().to_string();
        if texto.is_empty() {
            continue;
        }
        let conf = r["confidence"].as_f64().map(|c| c as f32);
        match r["words"].as_array().filter(|w| !w.is_empty()) {
            Some(ws) => {
                for w in ws {
                    if let Some(t) = w["text"].as_str().filter(|t| !t.trim().is_empty()) {
                        palabras.push(Word {
                            text: t.trim().into(),
                            confidence: w["confidence"].as_f64().map(|c| c as f32).or(conf),
                            bbox: caja(&w["bbox"]),
                            page: pagina,
                        });
                    }
                }
            }
            None => palabras.push(Word { text: texto.clone(), confidence: conf, bbox: caja(&r["bbox"]), page: pagina }),
        }
        lineas.push(texto);
    }
    (lineas.join("\n"), palabras)
}

#[async_trait]
impl Backend for OcrHttp {
    fn name(&self) -> &str {
        &self.nombre
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            pdf: true,
            images: true,
            words: true,
            confidence_trusted: self.confianza_fiable,
            external: self.externo,
            ..Default::default()
        }
    }

    async fn read(&self, req: &ReadRequest) -> Result<BackendOutput, BackendError> {
        let imgs = raster::como_imagenes(&req.bytes, &req.mime, req.dpi, req.max_pages).await?;
        let idioma = crate::google::idiomas(&req.language).first().cloned().unwrap_or_else(|| "es".into());
        let mut textos = Vec::new();
        let mut todas = Vec::new();
        for (i, (b, m)) in imgs.iter().enumerate() {
            let parte = reqwest::multipart::Part::bytes(b.clone())
                .file_name(format!("pagina-{}.{}", i + 1, m.rsplit('/').next().unwrap_or("png")))
                .mime_str(m)
                .map_err(|e| BackendError::Permanente(e.to_string()))?;
            let form = reqwest::multipart::Form::new().part("file", parte).text("language", idioma.clone());
            let resp = self
                .cliente
                .post(&self.url)
                .multipart(form)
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
            if let Some(e) = v["error"].as_str() {
                return Err(BackendError::Permanente(format!("{}: {e}", self.nombre)));
            }
            let (t, w) = convertir(&v, i as u32 + 1);
            textos.push(t);
            todas.extend(w);
        }
        Ok(BackendOutput { text: textos.join("\n\n"), words: todas, pages: imgs.len() as u32, ..Default::default() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn convierte_contrato() {
        let v = json!({"results": [
            {"text": "RUC 1-2-3", "bbox": [10, 10, 110, 30], "confidence": 0.9},
            {"text": "Total 5.00", "bbox": [10, 40, 90, 60], "confidence": 0.8,
             "words": [{"text": "Total", "bbox": [10, 40, 50, 60]}, {"text": "5.00", "bbox": [55, 40, 90, 60]}]}
        ]});
        let (t, w) = convertir(&v, 1);
        assert_eq!(t, "RUC 1-2-3\nTotal 5.00");
        assert_eq!(w.len(), 3);
        assert_eq!(w[0].bbox, Some([10.0, 10.0, 100.0, 20.0]));
        assert_eq!(w[2].confidence, Some(0.8));
    }
}
