//! Nivel 0: texto que ya viene en el archivo. Gratis, sin OCR.
//!
//! - PDF digital: texto por página. Si el PDF no trae texto (escaneado), se
//!   marca `needs_ocr` y la cascada pasa al nivel 1.
//! - Texto plano, CSV, JSON: tal cual.
//! - HTML: sin etiquetas, scripts ni estilos.

use std::sync::LazyLock;

use async_trait::async_trait;
use regex::Regex;
use vlkr_core::backend::{Backend, BackendError, BackendOutput, Capabilities, ReadRequest};
use vlkr_core::mime::{self, Kind};

/// Caracteres alfanuméricos por página por debajo de los cuales se considera
/// que el PDF es una imagen escaneada.
const MIN_CARACTERES_POR_PAGINA: usize = 25;

pub struct Digital {
    nombre: String,
}

impl Digital {
    pub fn new(nombre: impl Into<String>) -> Self {
        Digital { nombre: nombre.into() }
    }
}

static SCRIPTS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<(script|style|noscript)\b.*?</(script|style|noscript)>").unwrap());
static BLOQUES: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)</(p|div|h[1-6]|li|tr|section|article)>|<br\s*/?>").unwrap());
static ETIQUETAS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
static ESPACIOS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[ \t]+").unwrap());
static LINEAS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n\s*\n(\s*\n)+").unwrap());

pub fn texto_de_html(html: &str) -> String {
    let t = SCRIPTS.replace_all(html, " ");
    let t = BLOQUES.replace_all(&t, "\n");
    let t = ETIQUETAS.replace_all(&t, " ");
    let t = t
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'");
    let t = ESPACIOS.replace_all(&t, " ");
    LINEAS.replace_all(&t, "\n\n").trim().to_string()
}

/// Texto por página de un PDF. El parser puede entrar en pánico con PDFs
/// malformados: se aísla en un hilo y el pánico se convierte en error.
pub async fn paginas_pdf(bytes: std::sync::Arc<Vec<u8>>) -> Result<Vec<String>, BackendError> {
    tokio::task::spawn_blocking(move || pdf_extract::extract_text_from_mem_by_pages(&bytes))
        .await
        .map_err(|_| BackendError::Permanente("el PDF no se pudo analizar (malformado)".into()))?
        .map_err(|e| BackendError::Permanente(format!("PDF: {e}")))
}

#[async_trait]
impl Backend for Digital {
    fn name(&self) -> &str {
        &self.nombre
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities { pdf: true, text: true, confidence_trusted: true, ..Default::default() }
    }

    async fn read(&self, req: &ReadRequest) -> Result<BackendOutput, BackendError> {
        match mime::kind(&req.mime) {
            Kind::Text => {
                let crudo = String::from_utf8_lossy(&req.bytes).into_owned();
                let texto = if req.mime.contains("html") { texto_de_html(&crudo) } else { crudo };
                Ok(BackendOutput { text: texto, confidence: Some(1.0), pages: 1, ..Default::default() })
            }
            Kind::Pdf => {
                let mut paginas = paginas_pdf(req.bytes.clone()).await?;
                let total = paginas.len() as u32;
                let mut avisos = Vec::new();
                if let Some(max) = req.max_pages {
                    if paginas.len() > max as usize {
                        paginas.truncate(max as usize);
                        avisos.push(format!("se leyeron {max} de {total} páginas (max_pages)"));
                    }
                }
                let caracteres: usize =
                    paginas.iter().map(|p| p.chars().filter(|c| c.is_alphanumeric()).count()).sum();
                let n = paginas.len().max(1);
                if caracteres < MIN_CARACTERES_POR_PAGINA * n {
                    return Ok(BackendOutput { needs_ocr: true, pages: n as u32, ..Default::default() });
                }
                Ok(BackendOutput {
                    text: paginas.join("\n\n").trim().to_string(),
                    confidence: Some(1.0),
                    pages: n as u32,
                    warnings: avisos,
                    ..Default::default()
                })
            }
            _ => Err(BackendError::NoSoportado(req.mime.clone())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_a_texto() {
        let t = texto_de_html("<html><style>x{}</style><p>Hola&nbsp;mundo</p><script>a()</script><div>RUC 1-2-3</div></html>");
        assert!(t.contains("Hola mundo"));
        assert!(t.contains("RUC 1-2-3"));
        assert!(!t.contains("a()"));
    }
}
