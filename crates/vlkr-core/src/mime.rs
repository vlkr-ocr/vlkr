//! Tipo de archivo por CONTENIDO, nunca por extensión: un bot reenvía lo que
//! le llega, y una "factura.pdf" puede ser una foto.

/// Clase de documento a efectos de la cascada.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Pdf,
    Image,
    Text,
    Unknown,
}

/// Devuelve el MIME detectado por los primeros bytes. Si no se reconoce y el
/// contenido es UTF-8 válido, se trata como texto.
pub fn detect(bytes: &[u8]) -> &'static str {
    let b = bytes;
    if b.starts_with(b"%PDF-") {
        return "application/pdf";
    }
    if b.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return "image/png";
    }
    if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return "image/jpeg";
    }
    if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        return "image/gif";
    }
    if b.starts_with(b"II*\0") || b.starts_with(b"MM\0*") {
        return "image/tiff";
    }
    if b.starts_with(b"BM") && b.len() > 14 {
        return "image/bmp";
    }
    if b.len() >= 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        return "image/webp";
    }
    if b.starts_with(b"PK\x03\x04") {
        // Office moderno (docx, xlsx…) es un zip; sin parser de Office en el
        // nivel 0, se informa como zip y la cascada lo rechaza con su motivo.
        return "application/zip";
    }
    let muestra = &b[..b.len().min(4096)];
    if std::str::from_utf8(muestra).is_ok() || std::str::from_utf8(b).is_ok() {
        let inicio = String::from_utf8_lossy(muestra).trim_start().to_ascii_lowercase();
        if inicio.starts_with("<!doctype html") || inicio.starts_with("<html") {
            return "text/html";
        }
        return "text/plain";
    }
    "application/octet-stream"
}

pub fn kind(mime: &str) -> Kind {
    let m = mime.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    if m == "application/pdf" {
        Kind::Pdf
    } else if m.starts_with("image/") {
        Kind::Image
    } else if m.starts_with("text/") || m == "application/json" {
        Kind::Text
    } else {
        Kind::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detecta_por_contenido() {
        assert_eq!(detect(b"%PDF-1.7\n..."), "application/pdf");
        assert_eq!(detect(&[0xFF, 0xD8, 0xFF, 0xE0, 0, 0]), "image/jpeg");
        assert_eq!(detect(b"hola mundo"), "text/plain");
        assert_eq!(detect(b"<html><body>x</body></html>"), "text/html");
        assert_eq!(kind("image/png"), Kind::Image);
        assert_eq!(kind("application/pdf; charset=binary"), Kind::Pdf);
    }
}
