//! La cascada: recorre los niveles de la ruta hasta que el gate da el visto
//! bueno, y si nadie lo da, devuelve el mejor candidato marcado para revisión.
//!
//! Reglas:
//! - El cerebro es uno: la cascada decide; los backends (y los workers) solo leen.
//! - Dentro de un nivel, el segundo backend es RESPALDO del primero: solo se
//!   prueba si el primero falla (error, caído, sin workers). Un resultado
//!   dudoso no se reintenta en el mismo nivel: se escala al siguiente.
//! - Nunca se queda colgada: cada backend tiene tiempo máximo, y si la ruta no
//!   tiene backends configurados se recorre la cascada completa con un aviso.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tracing::{debug, info, warn};

use crate::backend::{BackendError, BackendOutput, ReadRequest, SharedBackend};
use crate::fields;
use crate::gate::{self, Senales, Veredicto};
use crate::mime::{self, Kind};
use crate::recipe::{DocumentRecipe, RecipeBook, Route};
use crate::sanitize::{self, Pais};
use crate::types::{Cost, ReadResult, RouteInfo, SourceInfo, Status};

/// Backends de un nivel, en orden de preferencia (el resto son respaldo).
#[derive(Clone)]
pub struct TierSpec {
    pub tier: u8,
    pub backends: Vec<SharedBackend>,
}

#[derive(Clone)]
pub struct CascadeConfig {
    pub tiers: BTreeMap<u8, Vec<SharedBackend>>,
    /// Pools de workers por nombre, para las recetas que dicen
    /// `pools: {"2": gpu}`.
    pub pools: BTreeMap<String, SharedBackend>,
    /// Tiempo máximo por backend local (niveles 0 y 1).
    pub timeout_local: Duration,
    /// Tiempo máximo por backend remoto (niveles 2 y 3).
    pub timeout_remoto: Duration,
}

impl Default for CascadeConfig {
    fn default() -> Self {
        CascadeConfig {
            tiers: BTreeMap::new(),
            pools: BTreeMap::new(),
            timeout_local: Duration::from_secs(120),
            timeout_remoto: Duration::from_secs(300),
        }
    }
}

/// Un documento a leer.
#[derive(Clone, Debug)]
pub struct Document {
    pub bytes: Arc<Vec<u8>>,
    /// Si es `None` se detecta por contenido.
    pub mime: Option<String>,
    pub filename: Option<String>,
    pub document_type: Option<String>,
    /// Calidad de imagen 0–1 medida antes de la cascada (fotos).
    pub image_quality: Option<f32>,
    pub sha256: String,
}

/// Lo que la petición fija por encima de la receta.
#[derive(Clone, Debug, Default)]
pub struct Overrides {
    pub route: Option<Route>,
    pub min_confidence: Option<f64>,
    pub language: Option<String>,
    pub max_pages: Option<u32>,
}

pub struct Cascade {
    cfg: CascadeConfig,
    recetas: Arc<RecipeBook>,
}

struct Candidato {
    veredicto: Veredicto,
    resultado: ReadResult,
}

impl Cascade {
    pub fn new(cfg: CascadeConfig, recetas: Arc<RecipeBook>) -> Self {
        Cascade { cfg, recetas }
    }

    pub fn recetas(&self) -> &RecipeBook {
        &self.recetas
    }

    pub fn config(&self) -> &CascadeConfig {
        &self.cfg
    }

    /// Prepara los backends de los niveles (p. ej. descarga y carga PP-OCRv6) para que la
    /// primera lectura no pague esa espera. Un fallo solo se registra: la lectura lo reintenta.
    pub async fn preparar(&self) {
        let mut vistos = std::collections::BTreeSet::new();
        for b in self.cfg.tiers.values().flatten() {
            if !vistos.insert(b.name().to_string()) {
                continue;
            }
            let t = std::time::Instant::now();
            match b.warm_up().await {
                Ok(true) => tracing::info!(backend = b.name(), ms = t.elapsed().as_millis() as u64, "backend preparado"),
                Ok(false) => {}
                Err(e) => tracing::warn!(backend = b.name(), error = %e, "no se pudo preparar; la primera lectura lo reintentará"),
            }
        }
    }

    fn backends_de(&self, nivel: u8, receta: &DocumentRecipe) -> Vec<SharedBackend> {
        let mut v = Vec::new();
        if let Some(pool) = receta
            .pools
            .as_ref()
            .and_then(|p| p.get(&nivel.to_string()))
            .and_then(|nombre| self.cfg.pools.get(nombre))
        {
            v.push(pool.clone());
        }
        if let Some(lista) = self.cfg.tiers.get(&nivel) {
            for b in lista {
                if !v.iter().any(|x| x.name() == b.name()) {
                    v.push(b.clone());
                }
            }
        }
        v
    }

    /// Lee un documento. Nunca devuelve error: lo que no se pudo leer sale
    /// como `unreadable` con su motivo.
    pub async fn read(&self, doc: Document, ov: Overrides) -> ReadResult {
        let inicio = Instant::now();
        let mime_real = doc
            .mime
            .clone()
            .filter(|m| !m.is_empty() && m != "application/octet-stream")
            .unwrap_or_else(|| mime::detect(&doc.bytes).to_string());
        let tipo_archivo = mime::kind(&mime_real);

        let mut receta = self.recetas.para(doc.document_type.as_deref());
        if let Some(c) = ov.min_confidence {
            receta.min_confidence = Some(if c > 1.0 { c / 100.0 } else { c });
        }
        if let Some(l) = &ov.language {
            receta.ocr_language = Some(l.clone());
        }
        if let Some(p) = ov.max_pages {
            receta.max_pages = Some(p);
        }
        let ruta = ov.route.unwrap_or_else(|| receta.ruta());
        let pais = receta.country.as_deref().and_then(Pais::desde);
        let contable = receta.accounting.unwrap_or(false);
        let obligatorios = receta.campos_obligatorios();
        let mut wanted: Vec<String> = receta.fields.as_ref().map(|f| f.keys().cloned().collect()).unwrap_or_default();
        for o in &obligatorios {
            if !wanted.contains(o) {
                wanted.push(o.clone());
            }
        }

        let mut avisos: Vec<String> = Vec::new();
        let mut niveles: Vec<u8> = ruta.tiers().to_vec();
        if niveles.iter().all(|n| self.backends_de(*n, &receta).is_empty()) {
            avisos.push(format!(
                "la ruta {} no tiene backends configurados; se usa la cascada completa",
                ruta.nombre()
            ));
            niveles = Route::Cascade.tiers().to_vec();
        }

        let source = SourceInfo {
            filename: doc.filename.clone(),
            mime: mime_real.clone(),
            size_bytes: doc.bytes.len() as u64,
            sha256: doc.sha256.clone(),
        };

        // Una foto ilegible se corta antes de gastar OCR.
        if tipo_archivo == Kind::Image {
            if let (Some(q), Some(min)) = (doc.image_quality, receta.min_image_quality) {
                if (q as f64) < min {
                    let v = gate::decidir(&Senales {
                        texto: "",
                        calidad_imagen: Some(q),
                        calidad_minima: Some(min),
                        confianza_minima: receta.confianza_minima(),
                        ..Default::default()
                    });
                    let mut r = ReadResult::unreadable(v.motivos.join("; "));
                    r.document_type = doc.document_type.clone();
                    r.source = source;
                    r.route.route = ruta.nombre().into();
                    r.timing_ms = inicio.elapsed().as_millis() as u64;
                    return r;
                }
            }
        }

        let mut ruta_info = RouteInfo { route: ruta.nombre().into(), ..Default::default() };
        let mut costo = Cost::default();
        let mut mejor: Option<Candidato> = None;

        'niveles: for nivel in niveles {
            let backends = self.backends_de(nivel, &receta);
            if backends.is_empty() {
                continue;
            }
            let mut intentado_en_nivel = false;
            for b in backends {
                let caps = b.capabilities();
                let acepta = match tipo_archivo {
                    Kind::Pdf => caps.pdf,
                    Kind::Image => caps.images,
                    Kind::Text => caps.text,
                    Kind::Unknown => false,
                };
                if !acepta {
                    continue;
                }
                if !intentado_en_nivel {
                    ruta_info.tiers_tried.push(nivel);
                    intentado_en_nivel = true;
                }
                ruta_info.backends_tried.push(b.name().to_string());

                let vision = receta.vision.clone().unwrap_or_default();
                let remoto = nivel >= 2;
                let req = ReadRequest {
                    bytes: doc.bytes.clone(),
                    mime: mime_real.clone(),
                    filename: doc.filename.clone(),
                    language: receta.idioma(),
                    dpi: if remoto { vision.dpi.unwrap_or(150) } else { receta.dpi() },
                    // En los niveles que cuestan (o sacan el documento), siempre
                    // hay tope: el de la receta o VLKR_VISION_MAX_PAGES (5).
                    max_pages: if remoto {
                        vision.max_pages.or(receta.max_pages).or_else(tope_remoto)
                    } else {
                        receta.max_pages
                    },
                    document_type: doc.document_type.clone(),
                    wanted_fields: wanted.clone(),
                };
                let tiempo = if remoto || caps.external { self.cfg.timeout_remoto } else { self.cfg.timeout_local };
                debug!(backend = b.name(), nivel, "leyendo");
                let r = match tokio::time::timeout(tiempo, b.read(&req)).await {
                    Ok(r) => r,
                    Err(_) => Err(BackendError::Temporal(format!("sin respuesta en {}s", tiempo.as_secs()))),
                };
                if caps.external {
                    costo.external_calls += 1;
                    costo.left_server = true;
                }
                let salida: BackendOutput = match r {
                    Ok(s) => s,
                    Err(BackendError::NoSoportado(m)) => {
                        debug!(backend = b.name(), "no soportado: {m}");
                        ruta_info.backends_tried.pop();
                        continue;
                    }
                    Err(e) => {
                        warn!(backend = b.name(), nivel, "falló: {e}");
                        avisos.push(format!("{}: {e}", b.name()));
                        continue; // respaldo dentro del nivel
                    }
                };
                if salida.needs_ocr {
                    debug!(backend = b.name(), "sin texto digital: pasa a OCR");
                    continue 'niveles;
                }

                let confianza_minima = if remoto {
                    vision.min_confidence.unwrap_or_else(|| receta.confianza_minima())
                } else {
                    receta.confianza_minima()
                };
                let candidato = self.armar(
                    salida,
                    &receta,
                    pais,
                    contable,
                    caps.confidence_trusted,
                    &obligatorios,
                    confianza_minima,
                    doc.image_quality,
                    nivel,
                    b.name(),
                );
                costo.pages = costo.pages.max(candidato.resultado.cost.pages);
                let pasa = candidato.veredicto.pasa();
                info!(backend = b.name(), nivel, status = ?candidato.veredicto.status, "candidato");
                let reemplaza = match &mejor {
                    None => true,
                    Some(m) => candidato.veredicto.puntaje > m.veredicto.puntaje
                        || m.veredicto.status == Status::Unreadable && candidato.veredicto.status != Status::Unreadable,
                };
                if reemplaza {
                    mejor = Some(candidato);
                }
                if pasa {
                    break 'niveles;
                }
                // Dudoso: no se reintenta en el mismo nivel; se escala.
                continue 'niveles;
            }
        }

        let mut r = match mejor {
            Some(c) => {
                let mut r = c.resultado;
                r.status = c.veredicto.status;
                r.needs_review = r.status != Status::Ok;
                r.review_reasons = c.veredicto.motivos;
                r
            }
            None => {
                let motivo = if avisos.is_empty() {
                    format!("ningún backend configurado lee archivos {mime_real}")
                } else {
                    "ningún backend pudo leer el documento".to_string()
                };
                ReadResult::unreadable(motivo)
            }
        };
        ruta_info.escalated = ruta_info.tiers_tried.len() > 1;
        ruta_info.backend = r.route.backend.clone();
        ruta_info.tier = r.route.tier;
        r.route = ruta_info;
        costo.pages = costo.pages.max(r.cost.pages);
        r.cost = costo;
        r.document_type = doc.document_type.clone();
        r.warnings.extend(avisos);
        r.source = source;
        r.timing_ms = inicio.elapsed().as_millis() as u64;
        r
    }

    #[allow(clippy::too_many_arguments)]
    fn armar(
        &self,
        salida: BackendOutput,
        receta: &DocumentRecipe,
        pais: Option<Pais>,
        contable: bool,
        fiable: bool,
        obligatorios: &[String],
        confianza_minima: f64,
        calidad: Option<f32>,
        nivel: u8,
        backend: &str,
    ) -> Candidato {
        let texto = sanitize::limpiar(&salida.text, pais, contable);
        let campos = fields::extraer(&texto, &salida.words, receta, &salida.fields, fiable);
        let confianza = salida.confidence.or_else(|| media_palabras(&salida));
        let veredicto = gate::decidir(&Senales {
            texto: &texto,
            confianza,
            confianza_fiable: fiable,
            campos: Some(&campos),
            obligatorios,
            confianza_minima,
            calidad_imagen: calidad,
            calidad_minima: None,
        });
        let resultado = ReadResult {
            status: veredicto.status,
            fields: campos,
            text: texto,
            markdown: salida.markdown,
            tables: salida.tables,
            words: salida.words,
            confidence: if fiable { confianza } else { None },
            warnings: salida.warnings,
            route: RouteInfo { backend: backend.to_string(), tier: nivel, ..Default::default() },
            cost: Cost { pages: salida.pages, ..Default::default() },
            ..Default::default()
        };
        Candidato { veredicto, resultado }
    }
}

fn tope_remoto() -> Option<u32> {
    Some(std::env::var("VLKR_VISION_MAX_PAGES").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(5))
}

fn media_palabras(s: &BackendOutput) -> Option<f32> {
    let c: Vec<f32> = s.words.iter().filter_map(|w| w.confidence).collect();
    if c.is_empty() {
        None
    } else {
        Some(c.iter().sum::<f32>() / c.len() as f32)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use async_trait::async_trait;

    use super::*;
    use crate::backend::{Backend, Capabilities};
    use crate::types::Word;

    struct Falso {
        nombre: &'static str,
        texto: &'static str,
        conf: f32,
        fiable: bool,
        externo: bool,
        falla: bool,
        llamadas: AtomicU32,
        preparadas: AtomicU32,
    }

    impl Falso {
        fn nuevo(nombre: &'static str, texto: &'static str, conf: f32) -> Arc<Falso> {
            Arc::new(Falso { nombre, texto, conf, fiable: true, externo: false, falla: false, llamadas: AtomicU32::new(0), preparadas: AtomicU32::new(0) })
        }
    }

    #[async_trait]
    impl Backend for Falso {
        fn name(&self) -> &str {
            self.nombre
        }
        fn capabilities(&self) -> Capabilities {
            Capabilities {
                pdf: true,
                images: true,
                text: true,
                words: true,
                confidence_trusted: self.fiable,
                external: self.externo,
                fields: false,
            }
        }
        async fn warm_up(&self) -> Result<bool, BackendError> {
            self.preparadas.fetch_add(1, Ordering::SeqCst);
            if self.falla {
                return Err(BackendError::Configuracion("sin modelos".into()));
            }
            Ok(true)
        }
        async fn read(&self, _r: &ReadRequest) -> Result<BackendOutput, BackendError> {
            self.llamadas.fetch_add(1, Ordering::SeqCst);
            if self.falla {
                return Err(BackendError::Temporal("caído".into()));
            }
            Ok(BackendOutput {
                text: self.texto.into(),
                words: self
                    .texto
                    .split_whitespace()
                    .map(|t| Word { text: t.into(), confidence: Some(self.conf), bbox: None, page: 1 })
                    .collect(),
                pages: 1,
                ..Default::default()
            })
        }
    }

    fn doc() -> Document {
        Document {
            bytes: Arc::new(vec![0xFF, 0xD8, 0xFF, 0xE0]),
            mime: None,
            filename: Some("foto.jpg".into()),
            document_type: Some("cedula".into()),
            image_quality: Some(0.9),
            sha256: String::new(),
        }
    }

    fn recetas() -> Arc<RecipeBook> {
        Arc::new(
            RecipeBook::parsear(
                r#"
defaults: { min_confidence: 0.8 }
types:
  cedula:
    fields:
      numero: { pattern: '\b(\d{1,2}-\d{1,4}-\d{1,6})\b', validator: cedula_pa, required: true }
"#,
                true,
            )
            .unwrap(),
        )
    }

    #[tokio::test]
    async fn preparar_carga_cada_backend_una_vez_y_un_fallo_no_para_a_los_demas() {
        let cpu = Falso::nuevo("cpu", "", 0.9);
        let caido = Arc::new(Falso { falla: true, ..Arc::try_unwrap(Falso::nuevo("roto", "", 0.0)).ok().unwrap() });
        let gpu = Falso::nuevo("gpu", "", 0.9);
        let mut cfg = CascadeConfig::default();
        cfg.tiers.insert(1, vec![cpu.clone(), caido.clone()]);
        cfg.tiers.insert(2, vec![gpu.clone(), cpu.clone()]);
        Cascade::new(cfg, recetas()).preparar().await;
        assert_eq!(cpu.preparadas.load(Ordering::SeqCst), 1, "en dos niveles, se prepara una vez");
        assert_eq!(caido.preparadas.load(Ordering::SeqCst), 1);
        assert_eq!(gpu.preparadas.load(Ordering::SeqCst), 1, "el fallo de otro no lo salta");
        assert_eq!(cpu.llamadas.load(Ordering::SeqCst), 0, "preparar no lee");
    }

    #[tokio::test]
    async fn para_en_cpu_si_el_nivel_1_basta() {
        let n1 = Falso::nuevo("cpu", "Cedula 8-123-456", 0.95);
        let n2 = Falso::nuevo("gpu", "Cedula 8-123-456", 0.99);
        let mut cfg = CascadeConfig::default();
        cfg.tiers.insert(1, vec![n1.clone()]);
        cfg.tiers.insert(2, vec![n2.clone()]);
        let r = Cascade::new(cfg, recetas()).read(doc(), Overrides::default()).await;
        assert_eq!(r.status, Status::Ok, "{:?}", r.review_reasons);
        assert_eq!(r.route.backend, "cpu");
        assert_eq!(r.fields["numero"].value, "8-123-456");
        assert_eq!(n2.llamadas.load(Ordering::SeqCst), 0);
        assert!(!r.cost.left_server);
    }

    #[tokio::test]
    async fn escala_si_la_confianza_no_alcanza() {
        let n1 = Falso::nuevo("cpu", "Cedula 8-123-456", 0.5);
        let n2 = Falso::nuevo("gpu", "Cedula 8-123-456", 0.97);
        let mut cfg = CascadeConfig::default();
        cfg.tiers.insert(1, vec![n1]);
        cfg.tiers.insert(2, vec![n2]);
        let r = Cascade::new(cfg, recetas()).read(doc(), Overrides::default()).await;
        assert_eq!(r.status, Status::Ok);
        assert_eq!(r.route.backend, "gpu");
        assert!(r.route.escalated);
        assert_eq!(r.route.tiers_tried, vec![1, 2]);
    }

    #[tokio::test]
    async fn respaldo_dentro_del_nivel_y_cpu_only() {
        let caido = Arc::new(Falso { falla: true, ..Arc::try_unwrap(Falso::nuevo("api-a", "", 0.0)).ok().unwrap() });
        let bueno = Falso::nuevo("api-b", "Cedula 8-123-456", 0.99);
        let cpu = Falso::nuevo("cpu", "Cedula ilegible", 0.4);
        let mut cfg = CascadeConfig::default();
        cfg.tiers.insert(1, vec![cpu]);
        cfg.tiers.insert(3, vec![caido, bueno.clone()]);
        let c = Cascade::new(cfg, recetas());

        let r = c.read(doc(), Overrides::default()).await;
        assert_eq!(r.route.backend, "api-b");
        assert_eq!(r.status, Status::Ok);
        assert!(r.warnings.iter().any(|w| w.contains("api-a")));

        let r = c.read(doc(), Overrides { route: Some(Route::CpuOnly), ..Default::default() }).await;
        assert_eq!(r.status, Status::Review);
        assert_eq!(r.route.backend, "cpu");
        assert_eq!(bueno.llamadas.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn foto_mala_no_gasta_ocr() {
        let n1 = Falso::nuevo("cpu", "x", 0.9);
        let mut cfg = CascadeConfig::default();
        cfg.tiers.insert(1, vec![n1.clone()]);
        let rec = Arc::new(RecipeBook::parsear("defaults: { min_image_quality: 0.5 }", true).unwrap());
        let mut d = doc();
        d.image_quality = Some(0.1);
        let r = Cascade::new(cfg, rec).read(d, Overrides::default()).await;
        assert_eq!(r.status, Status::Unreadable);
        assert_eq!(n1.llamadas.load(Ordering::SeqCst), 0);
    }
}
