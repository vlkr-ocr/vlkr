//! La interfaz de un backend: cualquier cosa capaz de leer un documento.
//!
//! Un backend puede vivir en el proceso (Tesseract, extracción de PDF digital),
//! en otra máquina (un worker vlkr con GPU) o fuera (una API con formato
//! OpenAI, Anthropic, Google). Para la cascada son todos iguales: reciben un
//! documento y devuelven texto, y cuando pueden, palabras con cajas y confianza.

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::types::{Table, Word};

/// Lo que un backend sabe y no sabe hacer. La cascada lo consulta para no
/// mandarle lo que no puede leer y para saber cuánto creerle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Capabilities {
    pub pdf: bool,
    pub images: bool,
    pub text: bool,
    /// Devuelve palabras con caja.
    pub words: bool,
    /// Su confianza sirve para decidir. Los modelos de visión suelen decir 1.0
    /// siempre: para ellos es `false` y deciden los validadores.
    pub confidence_trusted: bool,
    /// El documento sale de este servidor (API externa o worker remoto).
    pub external: bool,
    /// Puede devolver campos ya extraídos (un LLM al que se le piden).
    pub fields: bool,
}

impl Default for Capabilities {
    fn default() -> Self {
        Capabilities {
            pdf: false,
            images: false,
            text: false,
            words: false,
            confidence_trusted: false,
            external: false,
            fields: false,
        }
    }
}

/// Lo que se le pide a un backend.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReadRequest {
    #[serde(with = "b64")]
    pub bytes: Arc<Vec<u8>>,
    pub mime: String,
    #[serde(default)]
    pub filename: Option<String>,
    /// Idiomas al estilo Tesseract: `spa`, `spa+eng`.
    pub language: String,
    pub dpi: u32,
    /// Tope de páginas: el backend NO debe leer (ni enviar) más que esto.
    #[serde(default)]
    pub max_pages: Option<u32>,
    #[serde(default)]
    pub document_type: Option<String>,
    /// Campos que interesan, para backends que extraen campos (un LLM).
    #[serde(default)]
    pub wanted_fields: Vec<String>,
}

/// Lo que devuelve un backend.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct BackendOutput {
    pub text: String,
    #[serde(default)]
    pub markdown: Option<String>,
    #[serde(default)]
    pub words: Vec<Word>,
    #[serde(default)]
    pub tables: Vec<Table>,
    /// Confianza global 0–1, si el backend la da.
    #[serde(default)]
    pub confidence: Option<f32>,
    #[serde(default)]
    pub pages: u32,
    /// Campos que el backend extrajo por su cuenta.
    #[serde(default)]
    pub fields: BTreeMap<String, String>,
    #[serde(default)]
    pub warnings: Vec<String>,
    /// El nivel 0 lo pone a `true` cuando el documento no tiene texto digital
    /// y hay que pasar a OCR.
    #[serde(default)]
    pub needs_ocr: bool,
}

#[derive(Debug, Clone, thiserror::Error, Serialize, Deserialize)]
pub enum BackendError {
    /// Este backend no lee este tipo de archivo. No es un fallo: se salta.
    #[error("no soportado: {0}")]
    NoSoportado(String),
    /// Fallo pasajero (red, tiempo, servicio caído): se prueba el siguiente.
    #[error("fallo temporal: {0}")]
    Temporal(String),
    /// El documento no se puede leer con este backend.
    #[error("fallo: {0}")]
    Permanente(String),
    /// No hay workers conectados al pool.
    #[error("no hay workers en el pool {0}")]
    SinWorkers(String),
    /// Falta configuración (una clave, un binario).
    #[error("configuración: {0}")]
    Configuracion(String),
}

#[async_trait]
pub trait Backend: Send + Sync {
    /// Nombre con el que aparece en la configuración y en `route.backends_tried`.
    fn name(&self) -> &str;
    fn capabilities(&self) -> Capabilities;
    async fn read(&self, req: &ReadRequest) -> Result<BackendOutput, BackendError>;
    /// Cargar por adelantado lo que la primera lectura tendría que cargar (modelos, sesiones),
    /// para que no la pague un usuario. Devuelve `true` si preparó algo. Por defecto, nada.
    async fn warm_up(&self) -> Result<bool, BackendError> {
        Ok(false)
    }
}

pub type SharedBackend = Arc<dyn Backend>;

mod b64 {
    use std::sync::Arc;

    use serde::{Deserialize, Deserializer, Serializer};

    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    pub fn serialize<S: Serializer>(v: &Arc<Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&codificar(v))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Arc<Vec<u8>>, D::Error> {
        let s = String::deserialize(d)?;
        decodificar(&s).map(Arc::new).map_err(serde::de::Error::custom)
    }

    pub fn codificar(b: &[u8]) -> String {
        let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
        for c in b.chunks(3) {
            let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
            out.push(T[(n >> 18) as usize & 63] as char);
            out.push(T[(n >> 12) as usize & 63] as char);
            out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
            out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
        }
        out
    }

    pub fn decodificar(s: &str) -> Result<Vec<u8>, String> {
        let mut out = Vec::with_capacity(s.len() / 4 * 3);
        let mut buf = 0u32;
        let mut bits = 0;
        for ch in s.bytes() {
            if ch == b'=' || ch.is_ascii_whitespace() {
                continue;
            }
            let v = T.iter().position(|&t| t == ch).ok_or("base64 inválido")? as u32;
            buf = buf << 6 | v;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((buf >> bits) as u8);
                buf &= (1 << bits) - 1;
            }
        }
        Ok(out)
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn ida_y_vuelta() {
            for m in [&b""[..], b"a", b"ab", b"abc", b"hola mundo\x00\xff"] {
                assert_eq!(super::decodificar(&super::codificar(m)).unwrap(), m);
            }
            assert_eq!(super::codificar(b"hola"), "aG9sYQ==");
        }
    }
}
