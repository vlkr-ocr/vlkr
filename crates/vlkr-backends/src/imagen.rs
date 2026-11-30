//! Preparar fotos antes del OCR.
//!
//! En WhatsApp casi todo llega como foto de celular. Aquí:
//! - se endereza según la orientación EXIF (una foto "de lado" es la causa más
//!   barata de un OCR vacío);
//! - se reduce a un tamaño razonable;
//! - se mide la calidad (nitidez y resolución) para cortar pronto lo ilegible.
//!
//! La calidad es una heurística (varianza del laplaciano + resolución). Sus
//! umbrales hay que calibrarlos con el set gold: ver `min_image_quality` en
//! las recetas.

use std::io::Cursor;

use image::{DynamicImage, GrayImage, ImageDecoder, ImageFormat, ImageReader};
use vlkr_core::backend::BackendError;

/// Lado mayor máximo tras preparar. Más que esto no mejora el OCR y gasta RAM.
const LADO_MAXIMO: u32 = 2600;

#[derive(Debug, Clone, PartialEq)]
pub struct Preparada {
    pub png: Vec<u8>,
    pub ancho: u32,
    pub alto: u32,
    /// 0–1: más alto, más legible.
    pub calidad: f32,
    pub nitidez: f32,
}

pub fn decodificar(bytes: &[u8]) -> Result<DynamicImage, BackendError> {
    let lector = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| BackendError::Permanente(format!("imagen: {e}")))?;
    let mut decoder = lector
        .into_decoder()
        .map_err(|e| BackendError::Permanente(format!("imagen: {e}")))?;
    let orientacion = decoder.orientation().ok();
    let mut img = DynamicImage::from_decoder(decoder)
        .map_err(|e| BackendError::Permanente(format!("imagen: {e}")))?;
    if let Some(o) = orientacion {
        img.apply_orientation(o);
    }
    Ok(img)
}

/// Varianza del laplaciano sobre una versión reducida en grises: una foto
/// movida tiene bordes suaves y varianza baja.
pub fn nitidez(gris: &GrayImage) -> f32 {
    let (w, h) = gris.dimensions();
    if w < 3 || h < 3 {
        return 0.0;
    }
    let p = |x: u32, y: u32| gris.get_pixel(x, y)[0] as f32;
    let mut suma = 0.0f64;
    let mut suma2 = 0.0f64;
    let mut n = 0.0f64;
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let l = (p(x - 1, y) + p(x + 1, y) + p(x, y - 1) + p(x, y + 1) - 4.0 * p(x, y)) as f64;
            suma += l;
            suma2 += l * l;
            n += 1.0;
        }
    }
    let media = suma / n;
    (suma2 / n - media * media) as f32
}

/// Calidad 0–1 a partir de nitidez y resolución.
pub fn calidad(img: &DynamicImage) -> (f32, f32) {
    let muestra = img.thumbnail(1000, 1000).to_luma8();
    let nit = nitidez(&muestra);
    let q_nitidez = (nit / 300.0).clamp(0.0, 1.0);
    let lado_menor = img.width().min(img.height()) as f32;
    let q_resolucion = (lado_menor / 800.0).clamp(0.0, 1.0);
    (0.7 * q_nitidez + 0.3 * q_resolucion, nit)
}

/// Endereza, reduce, mide y devuelve PNG listo para un backend.
pub fn preparar(bytes: &[u8]) -> Result<Preparada, BackendError> {
    let mut img = decodificar(bytes)?;
    if img.width().max(img.height()) > LADO_MAXIMO {
        img = img.resize(LADO_MAXIMO, LADO_MAXIMO, image::imageops::FilterType::Lanczos3);
    }
    let (q, nit) = calidad(&img);
    let mut png = Vec::new();
    img.write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
        .map_err(|e| BackendError::Permanente(format!("codificar PNG: {e}")))?;
    Ok(Preparada { png, ancho: img.width(), alto: img.height(), calidad: q, nitidez: nit })
}

/// Calidad de una imagen sin conservarla (para el gate antes del OCR).
pub fn medir(bytes: &[u8]) -> Option<f32> {
    decodificar(bytes).ok().map(|i| calidad(&i).0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Luma, RgbImage};

    #[test]
    fn imagen_lisa_es_borrosa_y_bordes_son_nitidos() {
        let liso = GrayImage::from_pixel(50, 50, Luma([128]));
        assert_eq!(nitidez(&liso), 0.0);
        let tablero = GrayImage::from_fn(50, 50, |x, y| Luma([if (x / 2 + y / 2) % 2 == 0 { 0 } else { 255 }]));
        assert!(nitidez(&tablero) > 1000.0);
    }

    #[test]
    fn prepara_png() {
        let img = DynamicImage::ImageRgb8(RgbImage::from_fn(40, 30, |x, _| image::Rgb([(x * 6) as u8, 0, 0])));
        let mut jpg = Vec::new();
        img.write_to(&mut Cursor::new(&mut jpg), ImageFormat::Png).unwrap();
        let p = preparar(&jpg).unwrap();
        assert_eq!((p.ancho, p.alto), (40, 30));
        assert!(p.png.starts_with(&[0x89, b'P', b'N', b'G']));
    }
}
