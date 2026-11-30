//! Backend con formato OpenAI (`POST /chat/completions` con imágenes).
//!
//! Sirve para vLLM, llama.cpp, Ollama, LM Studio, OpenRouter y OpenAI. Es la
//! forma estándar de servir hoy los modelos de visión para OCR (PaddleOCR-VL,
//! GLM-OCR, olmOCR…), así que cambiar de modelo es cambiar `model` y `base_url`.
//!
//! Seguridad: la URL viene SOLO de la configuración del servidor, nunca de una
//! petición (en `kon-ocr-training` ese descuido filtraba la clave). La clave se
//! lee del entorno en cada llamada.

use async_trait::async_trait;
use base64::Engine;
use serde_json::{json, Value};
use vlkr_core::backend::{Backend, BackendError, BackendOutput, Capabilities, ReadRequest};

use crate::{prompt, raster};

#[derive(Debug, Clone)]
pub struct OpenAi {
    pub nombre: String,
    pub base_url: String,
    pub model: String,
    pub api_key_env: Option<String>,
    pub max_tokens: u32,
    pub externo: bool,
    pub cliente: reqwest::Client,
}

pub fn es_local(url: &str) -> bool {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .is_some_and(|h| h == "localhost" || h == "127.0.0.1" || h == "::1" || h == "[::1]")
}

impl OpenAi {
    pub fn new(nombre: &str, base_url: &str, model: &str, api_key_env: Option<String>) -> Self {
        OpenAi {
            nombre: nombre.into(),
            base_url: base_url.trim_end_matches('/').into(),
            model: model.into(),
            api_key_env,
            max_tokens: 4096,
            externo: !es_local(base_url),
            cliente: reqwest::Client::new(),
        }
    }

    fn clave(&self) -> Option<String> {
        self.api_key_env
            .as_ref()
            .and_then(|e| std::env::var(e).ok())
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty())
    }
}

pub(crate) fn error_http(estado: reqwest::StatusCode, cuerpo: &str, quien: &str) -> BackendError {
    let corto: String = cuerpo.chars().take(300).collect();
    if estado.as_u16() == 401 || estado.as_u16() == 403 {
        BackendError::Configuracion(format!("{quien}: credencial rechazada (HTTP {estado})"))
    } else if estado.is_server_error() || estado.as_u16() == 429 {
        BackendError::Temporal(format!("{quien}: HTTP {estado}: {corto}"))
    } else {
        BackendError::Permanente(format!("{quien}: HTTP {estado}: {corto}"))
    }
}

#[async_trait]
impl Backend for OpenAi {
    fn name(&self) -> &str {
        &self.nombre
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities { pdf: true, images: true, external: self.externo, fields: true, ..Default::default() }
    }

    async fn read(&self, req: &ReadRequest) -> Result<BackendOutput, BackendError> {
        if self.api_key_env.is_some() && self.clave().is_none() && self.externo {
            return Err(BackendError::Configuracion(format!(
                "falta la clave en {}",
                self.api_key_env.as_deref().unwrap_or("")
            )));
        }
        let paginas = raster::como_imagenes(&req.bytes, &req.mime, req.dpi, req.max_pages).await?;
        let mut contenido = vec![json!({"type": "text", "text": prompt::instrucciones(&req.wanted_fields, req.document_type.as_deref())})];
        for (bytes, mime) in &paginas {
            let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
            contenido.push(json!({"type": "image_url", "image_url": {"url": format!("data:{mime};base64,{b64}")}}));
        }
        let cuerpo = json!({
            "model": self.model,
            "max_tokens": self.max_tokens,
            "temperature": 0,
            "messages": [{"role": "user", "content": contenido}],
        });
        let mut r = self.cliente.post(format!("{}/chat/completions", self.base_url)).json(&cuerpo);
        if let Some(k) = self.clave() {
            r = r.bearer_auth(k);
        }
        let resp = r.send().await.map_err(|e| BackendError::Temporal(format!("{}: {e}", self.nombre)))?;
        let estado = resp.status();
        let texto = resp.text().await.unwrap_or_default();
        if !estado.is_success() {
            return Err(error_http(estado, &texto, &self.nombre));
        }
        let v: Value = serde_json::from_str(&texto)
            .map_err(|e| BackendError::Permanente(format!("{}: respuesta no JSON: {e}", self.nombre)))?;
        let crudo = v["choices"][0]["message"]["content"].as_str().unwrap_or("");
        let r = prompt::leer(crudo);
        Ok(BackendOutput {
            text: r.texto.clone(),
            markdown: Some(r.texto),
            fields: r.campos,
            pages: paginas.len() as u32,
            ..Default::default()
        })
    }
}
