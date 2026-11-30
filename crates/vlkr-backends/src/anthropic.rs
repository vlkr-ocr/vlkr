//! Backend de Anthropic (`POST /v1/messages`).
//!
//! Acepta PDF nativo (bloque `document`), así que no hace falta rasterizar.
//! Excepción: si hay tope de páginas, se envían solo las primeras páginas
//! rasterizadas, para que el tope se cumpla de verdad antes de enviar.

use async_trait::async_trait;
use base64::Engine;
use serde_json::{json, Value};
use vlkr_core::backend::{Backend, BackendError, BackendOutput, Capabilities, ReadRequest};
use vlkr_core::mime::{self, Kind};

use crate::openai::error_http;
use crate::{prompt, raster};

pub const MODELO_POR_DEFECTO: &str = "claude-sonnet-5-5";

#[derive(Debug, Clone)]
pub struct Anthropic {
    pub nombre: String,
    pub base_url: String,
    pub model: String,
    pub api_key_env: String,
    pub max_tokens: u32,
    pub cliente: reqwest::Client,
}

impl Anthropic {
    pub fn new(nombre: &str, model: Option<&str>, api_key_env: &str, base_url: Option<&str>) -> Self {
        Anthropic {
            nombre: nombre.into(),
            base_url: base_url.unwrap_or("https://api.anthropic.com").trim_end_matches('/').into(),
            model: model.unwrap_or(MODELO_POR_DEFECTO).into(),
            api_key_env: api_key_env.into(),
            max_tokens: 4096,
            cliente: reqwest::Client::new(),
        }
    }
}

fn mime_imagen(m: &str) -> &'static str {
    let m = m.to_ascii_lowercase();
    if m.contains("png") {
        "image/png"
    } else if m.contains("webp") {
        "image/webp"
    } else if m.contains("gif") {
        "image/gif"
    } else {
        "image/jpeg"
    }
}

#[async_trait]
impl Backend for Anthropic {
    fn name(&self) -> &str {
        &self.nombre
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities { pdf: true, images: true, external: true, fields: true, ..Default::default() }
    }

    async fn read(&self, req: &ReadRequest) -> Result<BackendOutput, BackendError> {
        let clave = std::env::var(&self.api_key_env)
            .ok()
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty())
            .ok_or_else(|| BackendError::Configuracion(format!("falta la clave en {}", self.api_key_env)))?;
        let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);

        let mut contenido = vec![json!({"type": "text", "text": prompt::instrucciones(&req.wanted_fields, req.document_type.as_deref())})];
        let paginas;
        match (mime::kind(&req.mime), req.max_pages) {
            (Kind::Pdf, None) => {
                contenido.push(json!({"type": "document", "source": {"type": "base64", "media_type": "application/pdf", "data": b64(&req.bytes)}}));
                paginas = 0;
            }
            (Kind::Pdf, Some(_)) | (Kind::Image, _) => {
                let imgs = raster::como_imagenes(&req.bytes, &req.mime, req.dpi, req.max_pages).await?;
                paginas = imgs.len() as u32;
                for (b, m) in imgs {
                    contenido.push(json!({"type": "image", "source": {"type": "base64", "media_type": mime_imagen(&m), "data": b64(&b)}}));
                }
            }
            _ => return Err(BackendError::NoSoportado(req.mime.clone())),
        }

        let cuerpo = json!({
            "model": self.model,
            "max_tokens": self.max_tokens,
            "messages": [{"role": "user", "content": contenido}],
        });
        let resp = self
            .cliente
            .post(format!("{}/v1/messages", self.base_url))
            .header("x-api-key", clave)
            .header("anthropic-version", "2023-06-01")
            .json(&cuerpo)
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
        let crudo: String = v["content"]
            .as_array()
            .map(|a| a.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join(""))
            .unwrap_or_default();
        let r = prompt::leer(&crudo);
        Ok(BackendOutput {
            text: r.texto.clone(),
            markdown: Some(r.texto),
            fields: r.campos,
            pages: paginas,
            ..Default::default()
        })
    }
}
