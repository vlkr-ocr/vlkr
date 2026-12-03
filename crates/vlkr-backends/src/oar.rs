//! Nivel 1: PP-OCRv6 dentro del proceso, con [oar-ocr](https://github.com/GreatV/oar-ocr)
//! (Rust + ONNX Runtime, Apache-2.0).
//!
//! Es la alternativa a Tesseract que no necesita instalar nada en la máquina: los modelos
//! (unos MB) se descargan la primera vez a `$OAR_HOME` (por defecto `~/.oar`) con su SHA-256
//! comprobado, o se leen de rutas locales. Devuelve una caja y una confianza por línea.
//!
//! Solo existe con la feature `oar` (y `oar-cuda` para la GPU). Sin ella, el backend se
//! declara igual pero responde `Configuracion` al leer: la cascada lo salta y sigue con el
//! siguiente del nivel (Tesseract), así una misma configuración sirve a los dos binarios.

use async_trait::async_trait;
use vlkr_core::backend::{Backend, BackendError, BackendOutput, Capabilities, ReadRequest};

/// Modelos de un preset: detección, reconocimiento y diccionario.
#[derive(Debug, Clone, PartialEq)]
pub struct Modelos {
    pub det: String,
    pub rec: String,
    pub dict: String,
}

/// Los presets conocidos. `v6-small` es el equilibrio para CPU; `v6-tiny`, el de un VPS mínimo;
/// `latin`, el reconocedor de alfabeto latino (acentos, ñ) cuando el multilingüe falle en español.
pub fn preset(nombre: &str) -> Option<Modelos> {
    let m = |det: &str, rec: &str, dict: &str| Modelos { det: det.into(), rec: rec.into(), dict: dict.into() };
    match nombre {
        "v6-tiny" => Some(m("pp-ocrv6_tiny_det.onnx", "pp-ocrv6_tiny_rec.onnx", "ppocrv6_tiny_dict.txt")),
        "v6-small" => Some(m("pp-ocrv6_small_det.onnx", "pp-ocrv6_small_rec.onnx", "ppocrv6_dict.txt")),
        "v6-medium" => Some(m("pp-ocrv6_medium_det.onnx", "pp-ocrv6_medium_rec.onnx", "ppocrv6_dict.txt")),
        "latin" => Some(m("pp-ocrv6_small_det.onnx", "latin_pp-ocrv5_mobile_rec.onnx", "ppocrv5_latin_dict.txt")),
        _ => None,
    }
}

pub const PRESETS: &[&str] = &["v6-tiny", "v6-small", "v6-medium", "latin"];

/// ¿Este binario trae oar-ocr?
pub const DISPONIBLE: bool = cfg!(feature = "oar");

pub struct Oar {
    nombre: String,
    modelos: Modelos,
    /// `cpu` o `cuda[:N]`.
    dispositivo: String,
    #[cfg(feature = "oar")]
    motor: tokio::sync::OnceCell<std::sync::Arc<oar_ocr::oarocr::OAROCR>>,
}

impl Oar {
    pub fn new(nombre: impl Into<String>, modelos: Modelos, dispositivo: Option<String>) -> Self {
        Oar {
            nombre: nombre.into(),
            modelos,
            dispositivo: dispositivo.unwrap_or_else(|| "cpu".into()),
            #[cfg(feature = "oar")]
            motor: tokio::sync::OnceCell::new(),
        }
    }

    pub fn modelos(&self) -> &Modelos {
        &self.modelos
    }

    pub fn dispositivo(&self) -> &str {
        &self.dispositivo
    }
}

/// Una región leída: texto, confianza y caja `[x, y, ancho, alto]`.
#[derive(Debug, Clone, PartialEq)]
pub struct Region {
    pub texto: String,
    pub confianza: Option<f32>,
    pub caja: [f32; 4],
}

/// Ordena las regiones como se leen (arriba abajo, izquierda a derecha) y las junta en
/// renglones: dos regiones van en el mismo renglón si sus centros verticales caen dentro de
/// media altura de la otra. Devuelve el texto y las regiones en ese orden.
pub fn componer(mut regiones: Vec<Region>) -> (String, Vec<Region>) {
    regiones.retain(|r| !r.texto.trim().is_empty());
    regiones.sort_by(|a, b| a.caja[1].total_cmp(&b.caja[1]).then(a.caja[0].total_cmp(&b.caja[0])));
    let mut renglones: Vec<Vec<Region>> = Vec::new();
    for r in regiones {
        let centro = r.caja[1] + r.caja[3] / 2.0;
        match renglones.last_mut() {
            Some(ultimo)
                if {
                    let ref_ = &ultimo[0];
                    let c = ref_.caja[1] + ref_.caja[3] / 2.0;
                    (centro - c).abs() <= ref_.caja[3].max(r.caja[3]) / 2.0
                } =>
            {
                ultimo.push(r)
            }
            _ => renglones.push(vec![r]),
        }
    }
    let mut texto = String::new();
    let mut orden = Vec::new();
    for (i, mut renglon) in renglones.into_iter().enumerate() {
        renglon.sort_by(|a, b| a.caja[0].total_cmp(&b.caja[0]));
        if i > 0 {
            texto.push('\n');
        }
        texto.push_str(&renglon.iter().map(|r| r.texto.trim()).collect::<Vec<_>>().join(" "));
        orden.extend(renglon);
    }
    (texto, orden)
}

/// Caja alineada `[x, y, ancho, alto]` de un polígono.
pub fn caja_de(puntos: &[(f32, f32)]) -> [f32; 4] {
    if puntos.is_empty() {
        return [0.0; 4];
    }
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for &(x, y) in puntos {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    [x0, y0, x1 - x0, y1 - y0]
}

#[cfg(feature = "oar")]
impl Oar {
    async fn motor(&self) -> Result<std::sync::Arc<oar_ocr::oarocr::OAROCR>, BackendError> {
        self.motor
            .get_or_try_init(|| async {
                let m = self.modelos.clone();
                let dispositivo = self.dispositivo.clone();
                tokio::task::spawn_blocking(move || {
                    let mut b = oar_ocr::oarocr::OAROCRBuilder::new(m.det.as_str(), m.rec.as_str(), m.dict.as_str());
                    if dispositivo != "cpu" {
                        let cfg = oar_ocr::core::config::OrtSessionConfig::default()
                            .with_execution_providers(vec![proveedor(&dispositivo)?]);
                        b = b.ort_session(cfg);
                    }
                    b.build().map(std::sync::Arc::new).map_err(|e| {
                        BackendError::Configuracion(format!(
                            "oar-ocr no pudo cargar los modelos ({} / {} / {}): {e}",
                            m.det, m.rec, m.dict
                        ))
                    })
                })
                .await
                .map_err(|e| BackendError::Temporal(e.to_string()))?
            })
            .await
            .cloned()
    }
}

#[cfg(feature = "oar")]
fn proveedor(dispositivo: &str) -> Result<oar_ocr::core::config::OrtExecutionProvider, BackendError> {
    use oar_ocr::core::config::OrtExecutionProvider;
    let (tipo, id) = dispositivo.split_once(':').unwrap_or((dispositivo, "0"));
    let id: i32 = id.parse().map_err(|_| BackendError::Configuracion(format!("dispositivo {dispositivo:?}")))?;
    match tipo {
        #[cfg(feature = "oar-cuda")]
        "cuda" => Ok(OrtExecutionProvider::CUDA {
            device_id: Some(id),
            gpu_mem_limit: None,
            arena_extend_strategy: None,
            cudnn_conv_algo_search: None,
            cudnn_conv_use_max_workspace: None,
        }),
        #[cfg(not(feature = "oar-cuda"))]
        "cuda" => Err(BackendError::Configuracion(
            "este binario no trae CUDA para oar-ocr: compílalo con --features oar-cuda".into(),
        )),
        _ => {
            let _ = id;
            Err(BackendError::Configuracion(format!("dispositivo {dispositivo:?}: usa cpu o cuda[:N]")))
        }
    }
}

#[async_trait]
impl Backend for Oar {
    fn name(&self) -> &str {
        &self.nombre
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities { pdf: true, images: true, words: true, confidence_trusted: true, ..Default::default() }
    }

    #[cfg(not(feature = "oar"))]
    async fn read(&self, _req: &ReadRequest) -> Result<BackendOutput, BackendError> {
        Err(BackendError::Configuracion(
            "este binario de vlkr no trae oar-ocr (PP-OCRv6): compílalo con --features oar o usa Tesseract".into(),
        ))
    }

    /// Descarga (la primera vez, a `OAR_HOME`) y carga los modelos de PP-OCRv6.
    #[cfg(feature = "oar")]
    async fn warm_up(&self) -> Result<bool, BackendError> {
        self.motor().await.map(|_| true)
    }

    #[cfg(feature = "oar")]
    async fn read(&self, req: &ReadRequest) -> Result<BackendOutput, BackendError> {
        use vlkr_core::types::Word;

        let motor = self.motor().await?;
        let paginas = crate::raster::como_imagenes(&req.bytes, &req.mime, req.dpi, req.max_pages).await?;
        let es_foto = vlkr_core::mime::kind(&req.mime) == vlkr_core::mime::Kind::Image;
        let mut imagenes = Vec::with_capacity(paginas.len());
        for (bytes, _) in &paginas {
            let png = if es_foto { crate::imagen::preparar(bytes)?.png } else { bytes.clone() };
            let img = image::load_from_memory(&png)
                .map_err(|e| BackendError::Permanente(format!("imagen ilegible: {e}")))?
                .to_rgb8();
            imagenes.push(img);
        }
        let resultados = tokio::task::spawn_blocking(move || motor.predict(imagenes))
            .await
            .map_err(|e| BackendError::Temporal(e.to_string()))?
            .map_err(|e| BackendError::Permanente(format!("oar-ocr: {e}")))?;

        let mut textos = Vec::new();
        let mut palabras = Vec::new();
        for (i, pagina) in resultados.iter().enumerate() {
            let regiones = pagina
                .text_regions
                .iter()
                .filter_map(|r| {
                    let texto = r.text.as_deref()?.to_string();
                    let puntos: Vec<(f32, f32)> = r.bounding_box.points.iter().map(|p| (p.x, p.y)).collect();
                    Some(Region { texto, confianza: r.confidence, caja: caja_de(&puntos) })
                })
                .collect();
            let (texto, orden) = componer(regiones);
            textos.push(texto);
            palabras.extend(orden.into_iter().map(|r| Word {
                text: r.texto,
                confidence: r.confianza.map(|c| c.clamp(0.0, 1.0)),
                bbox: Some(r.caja),
                page: i as u32 + 1,
            }));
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

    fn r(t: &str, x: f32, y: f32) -> Region {
        Region { texto: t.into(), confianza: Some(0.9), caja: [x, y, 40.0, 10.0] }
    }

    #[test]
    fn junta_renglones_y_ordena_de_izquierda_a_derecha() {
        let (texto, orden) = componer(vec![r("mundo", 60.0, 1.0), r("Hola", 0.0, 0.0), r("abajo", 0.0, 30.0), r("  ", 0.0, 50.0)]);
        assert_eq!(texto, "Hola mundo\nabajo");
        assert_eq!(orden.len(), 3);
        assert_eq!(orden[0].texto, "Hola");
    }

    #[test]
    fn caja_de_un_poligono_inclinado() {
        assert_eq!(caja_de(&[(10.0, 5.0), (50.0, 7.0), (49.0, 20.0), (9.0, 18.0)]), [9.0, 5.0, 41.0, 15.0]);
        assert_eq!(caja_de(&[]), [0.0; 4]);
    }

    #[test]
    fn presets_conocidos() {
        for p in PRESETS {
            assert!(preset(p).is_some(), "{p}");
        }
        assert!(preset("v9").is_none());
        assert_eq!(preset("latin").unwrap().dict, "ppocrv5_latin_dict.txt");
    }

    #[cfg(not(feature = "oar"))]
    #[tokio::test]
    async fn sin_la_feature_pide_configuracion_y_la_cascada_lo_salta() {
        let b = Oar::new("oar", preset("v6-small").unwrap(), None);
        let req = ReadRequest {
            bytes: std::sync::Arc::new(vec![]),
            mime: "image/png".into(),
            filename: None,
            language: "spa".into(),
            dpi: 300,
            max_pages: None,
            document_type: None,
            wanted_fields: vec![],
        };
        assert!(matches!(b.read(&req).await, Err(BackendError::Configuracion(_))));
    }
}
