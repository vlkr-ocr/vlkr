//! Nivel 1: Tesseract como proceso aparte.
//!
//! Se usa la salida TSV, que trae cada palabra con su caja y su confianza: eso
//! alimenta el gate, la confianza por campo y los overlays de VLKR Studio.
//! El binario se busca en `VLKR_TESSERACT` o en el PATH.

use std::collections::BTreeMap;

use async_trait::async_trait;
use tokio::process::Command;
use vlkr_core::backend::{Backend, BackendError, BackendOutput, Capabilities, ReadRequest};
use vlkr_core::types::Word;

use crate::{imagen, raster};

pub struct Tesseract {
    nombre: String,
    binario: String,
    psm: Option<u32>,
}

impl Tesseract {
    pub fn new(nombre: impl Into<String>) -> Self {
        Tesseract {
            nombre: nombre.into(),
            binario: std::env::var("VLKR_TESSERACT").unwrap_or_else(|_| "tesseract".into()),
            psm: None,
        }
    }

    pub fn con_binario(mut self, b: impl Into<String>) -> Self {
        self.binario = b.into();
        self
    }

    pub fn con_psm(mut self, psm: Option<u32>) -> Self {
        self.psm = psm;
        self
    }

    async fn una_pagina(&self, png: &[u8], idioma: &str, dpi: u32, pagina: u32) -> Result<Vec<Linea>, BackendError> {
        let dir = tempfile::tempdir().map_err(|e| BackendError::Temporal(e.to_string()))?;
        let entrada = dir.path().join("p.png");
        tokio::fs::write(&entrada, png).await.map_err(|e| BackendError::Temporal(e.to_string()))?;
        let mut cmd = Command::new(&self.binario);
        cmd.arg(&entrada).arg("stdout").arg("-l").arg(idioma).arg("--dpi").arg(dpi.to_string());
        if let Some(p) = self.psm {
            cmd.arg("--psm").arg(p.to_string());
        }
        cmd.arg("tsv").kill_on_drop(true);
        let salida = cmd.output().await.map_err(|e| {
            BackendError::Configuracion(format!(
                "no se pudo ejecutar {} (instala Tesseract o define VLKR_TESSERACT): {e}",
                self.binario
            ))
        })?;
        if !salida.status.success() {
            let err = String::from_utf8_lossy(&salida.stderr);
            if err.contains("Failed loading language") || err.contains("Error opening data file") {
                return Err(BackendError::Configuracion(format!("faltan datos del idioma {idioma}: {}", err.trim())));
            }
            return Err(BackendError::Permanente(format!("tesseract: {}", err.trim())));
        }
        Ok(parsear_tsv(&String::from_utf8_lossy(&salida.stdout), pagina))
    }
}

/// Una línea reconstruida: sus palabras y a qué párrafo pertenece.
#[derive(Debug, Clone, PartialEq)]
pub struct Linea {
    pub parrafo: (u32, u32, u32),
    pub palabras: Vec<Word>,
}

/// Parsea la salida TSV de Tesseract (nivel 5 = palabra).
pub fn parsear_tsv(tsv: &str, pagina: u32) -> Vec<Linea> {
    let mut lineas: BTreeMap<(u32, u32, u32), Vec<Word>> = BTreeMap::new();
    for fila in tsv.lines().skip(1) {
        let c: Vec<&str> = fila.split('\t').collect();
        if c.len() < 12 || c[0] != "5" {
            continue;
        }
        let texto = c[11..].join("\t").trim().to_string();
        if texto.is_empty() {
            continue;
        }
        let n = |i: usize| c[i].trim().parse::<f32>().unwrap_or(0.0);
        let conf = n(10);
        let clave = (n(2) as u32, n(3) as u32, n(4) as u32);
        lineas.entry(clave).or_default().push(Word {
            text: texto,
            confidence: (conf >= 0.0).then_some((conf / 100.0).clamp(0.0, 1.0)),
            bbox: Some([n(6), n(7), n(8), n(9)]),
            page: pagina,
        });
    }
    lineas
        .into_iter()
        .map(|((b, p, l), palabras)| Linea { parrafo: (b, p, l), palabras })
        .collect()
}

/// Texto de las líneas: una por renglón, línea en blanco entre párrafos.
pub fn texto_de(lineas: &[Linea]) -> String {
    let mut out = String::new();
    let mut anterior: Option<(u32, u32)> = None;
    for l in lineas {
        let par = (l.parrafo.0, l.parrafo.1);
        if let Some(a) = anterior {
            out.push('\n');
            if a != par {
                out.push('\n');
            }
        }
        out.push_str(&l.palabras.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "));
        anterior = Some(par);
    }
    out
}

#[async_trait]
impl Backend for Tesseract {
    fn name(&self) -> &str {
        &self.nombre
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities { pdf: true, images: true, words: true, confidence_trusted: true, ..Default::default() }
    }

    async fn read(&self, req: &ReadRequest) -> Result<BackendOutput, BackendError> {
        let paginas = raster::como_imagenes(&req.bytes, &req.mime, req.dpi, req.max_pages).await?;
        let mut textos = Vec::new();
        let mut palabras = Vec::new();
        let es_foto = vlkr_core::mime::kind(&req.mime) == vlkr_core::mime::Kind::Image;
        for (i, (bytes, _)) in paginas.iter().enumerate() {
            // Las fotos se enderezan por EXIF; las páginas de PDF ya vienen bien.
            let png = if es_foto { imagen::preparar(bytes)?.png } else { bytes.clone() };
            let lineas = self.una_pagina(&png, &req.language, req.dpi, i as u32 + 1).await?;
            textos.push(texto_de(&lineas));
            palabras.extend(lineas.into_iter().flat_map(|l| l.palabras));
        }
        Ok(BackendOutput {
            text: textos.join("\n\n"),
            words: palabras,
            pages: paginas.len() as u32,
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TSV: &str = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext
1\t1\t0\t0\t0\t0\t0\t0\t800\t600\t-1\t
5\t1\t1\t1\t1\t1\t10\t10\t50\t12\t96.5\tCedula
5\t1\t1\t1\t1\t2\t70\t10\t80\t12\t91\t8-123-456
5\t1\t1\t1\t2\t1\t10\t30\t40\t12\t88\tJUAN
5\t1\t2\t1\t1\t1\t10\t80\t60\t12\t70\tPanama
";

    #[test]
    fn tsv_a_lineas_y_texto() {
        let l = parsear_tsv(TSV, 1);
        assert_eq!(l.len(), 3);
        assert_eq!(l[0].palabras[1].text, "8-123-456");
        assert_eq!(l[0].palabras[0].confidence, Some(0.965));
        assert_eq!(l[0].palabras[0].bbox, Some([10.0, 10.0, 50.0, 12.0]));
        assert_eq!(texto_de(&l), "Cedula 8-123-456\nJUAN\n\nPanama");
    }
}
