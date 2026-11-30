//! Rasterizar páginas de PDF a PNG, para los backends que solo aceptan
//! imágenes (Tesseract, formato OpenAI, servidores OCR).
//!
//! Usa `pdftoppm` (Poppler) como proceso aparte: el parser de PDF es la mayor
//! superficie de ataque y así queda fuera del proceso de vlkr. El binario se
//! busca en `VLKR_PDFTOPPM` o en el PATH.

use std::path::PathBuf;

use tokio::process::Command;
use vlkr_core::backend::BackendError;

pub fn binario() -> String {
    std::env::var("VLKR_PDFTOPPM").unwrap_or_else(|_| "pdftoppm".into())
}

/// Devuelve los PNG de las primeras `max_paginas` páginas, en orden.
pub async fn pdf_a_png(pdf: &[u8], dpi: u32, max_paginas: Option<u32>) -> Result<Vec<Vec<u8>>, BackendError> {
    let dir = tempfile::tempdir().map_err(|e| BackendError::Temporal(format!("tempdir: {e}")))?;
    let entrada = dir.path().join("in.pdf");
    tokio::fs::write(&entrada, pdf)
        .await
        .map_err(|e| BackendError::Temporal(format!("escribir PDF: {e}")))?;
    let prefijo = dir.path().join("p");

    let mut cmd = Command::new(binario());
    cmd.arg("-r").arg(dpi.clamp(72, 600).to_string()).arg("-png");
    cmd.arg("-f").arg("1");
    if let Some(m) = max_paginas {
        cmd.arg("-l").arg(m.max(1).to_string());
    }
    cmd.arg(&entrada).arg(&prefijo);
    cmd.kill_on_drop(true);
    let salida = cmd.output().await.map_err(|e| {
        BackendError::Configuracion(format!(
            "no se pudo ejecutar {} (instala Poppler o define VLKR_PDFTOPPM): {e}",
            binario()
        ))
    })?;
    if !salida.status.success() {
        return Err(BackendError::Permanente(format!(
            "pdftoppm: {}",
            String::from_utf8_lossy(&salida.stderr).trim()
        )));
    }

    let mut archivos: Vec<PathBuf> = std::fs::read_dir(dir.path())
        .map_err(|e| BackendError::Temporal(e.to_string()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "png"))
        .collect();
    // pdftoppm numera p-1.png … p-10.png (con relleno según el total): se
    // ordena por el número, no por el nombre.
    archivos.sort_by_key(|p| {
        p.file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| s.rsplit('-').next())
            .and_then(|n| n.parse::<u32>().ok())
            .unwrap_or(0)
    });
    let mut out = Vec::with_capacity(archivos.len());
    for a in archivos {
        out.push(tokio::fs::read(&a).await.map_err(|e| BackendError::Temporal(e.to_string()))?);
    }
    if out.is_empty() {
        return Err(BackendError::Permanente("el PDF no produjo páginas".into()));
    }
    Ok(out)
}

/// Páginas como imágenes: si ya es imagen, una sola; si es PDF, rasterizado.
pub async fn como_imagenes(
    bytes: &[u8],
    mime: &str,
    dpi: u32,
    max_paginas: Option<u32>,
) -> Result<Vec<(Vec<u8>, String)>, BackendError> {
    match vlkr_core::mime::kind(mime) {
        vlkr_core::mime::Kind::Image => Ok(vec![(bytes.to_vec(), mime.to_string())]),
        vlkr_core::mime::Kind::Pdf => Ok(pdf_a_png(bytes, dpi, max_paginas)
            .await?
            .into_iter()
            .map(|b| (b, "image/png".to_string()))
            .collect()),
        _ => Err(BackendError::NoSoportado(mime.to_string())),
    }
}
