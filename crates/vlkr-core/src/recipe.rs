//! Recetas: configuración de COMPORTAMIENTO por tipo de documento.
//!
//! Dos clases de configuración, y mezclarlas se paga caro:
//!
//! - **Infraestructura** (dónde está cada backend, sus claves): `vlkr.yml` y
//!   variables de entorno. Cambia por despliegue y trae secretos.
//! - **Comportamiento** (qué confianza exijo a una factura, qué ruta toma una
//!   cédula, qué campos son obligatorios): este archivo. Cambia por tipo de
//!   documento, se revisa en un PR y se versiona junto al set gold.
//!
//! Reglas heredadas del motor Python, a propósito:
//! - Una clave desconocida FALLA al cargar: un typo silencioso es justo el
//!   problema que las recetas vienen a resolver.
//! - Los secretos se rechazan: el archivo va a git.
//! - Precedencia: petición explícita → receta del tipo → receta `defaults`
//!   → variable de entorno → default del código.

use std::collections::BTreeMap;
use std::path::Path;

/// Copia de `examples/recetas.yml` dentro del crate (para que `cargo publish` la lleve); una
/// prueba comprueba que las dos son iguales.
const RECETAS_POR_DEFECTO: &str = include_str!("recetas.yml");

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::validators;

#[derive(Debug, thiserror::Error)]
pub enum RecipeError {
    #[error("receta inválida: {0}")]
    Invalida(String),
    #[error("no se pudo leer la receta {0}: {1}")]
    Lectura(String, String),
}

/// Qué niveles recorre un documento.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Route {
    /// 0 → 1 → 2 → 3, parando cuando pasa el gate.
    #[default]
    Cascade,
    /// 0 → 1 y nada más: nada sale del servidor.
    CpuOnly,
    /// Directo al nivel 2 (worker con GPU).
    DirectGpu,
    /// 0 → 1 → nivel 3 (API externa), saltando el 2.
    CpuThenApi,
    /// Directo al nivel 3.
    ApiOnly,
}

impl Route {
    /// Niveles en orden. El nivel 0 (texto digital) siempre se intenta
    /// primero cuando la ruta pasa por CPU: es gratis.
    pub fn tiers(self) -> &'static [u8] {
        match self {
            Route::Cascade => &[0, 1, 2, 3],
            Route::CpuOnly => &[0, 1],
            Route::DirectGpu => &[2],
            Route::CpuThenApi => &[0, 1, 3],
            Route::ApiOnly => &[3],
        }
    }

    pub fn nombre(self) -> &'static str {
        match self {
            Route::Cascade => "cascade",
            Route::CpuOnly => "cpu-only",
            Route::DirectGpu => "direct-gpu",
            Route::CpuThenApi => "cpu-then-api",
            Route::ApiOnly => "api-only",
        }
    }

    pub fn desde(s: &str) -> Option<Route> {
        serde_json::from_value(Value::String(s.trim().to_ascii_lowercase())).ok()
    }
}

/// Cómo se encuentra un campo en el texto.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct FieldSpec {
    /// Expresión regular. Si tiene un grupo con nombre `v` o un primer grupo,
    /// ese es el valor; si no, la coincidencia completa.
    #[serde(default)]
    pub pattern: Option<String>,
    /// Etiquetas que preceden al valor ("RUC", "Total a pagar"). El valor es
    /// lo que sigue a la etiqueta en la misma línea o en la siguiente.
    #[serde(default)]
    pub labels: Vec<String>,
    /// Validador de `validators::NOMBRES`.
    #[serde(default)]
    pub validator: Option<String>,
    #[serde(default)]
    pub required: bool,
    /// Normalización del valor: `fecha` → AAAA-MM-DD, `monto` → número.
    #[serde(default)]
    pub normalize: Option<String>,
}

/// Opciones para los niveles que leen con modelos de visión o API externa.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct VisionRecipe {
    /// Tope de páginas que se envían (control de costo). Se APLICA antes de enviar.
    #[serde(default)]
    pub max_pages: Option<u32>,
    /// Resolución para rasterizar PDF en backends que solo aceptan imágenes.
    #[serde(default)]
    pub dpi: Option<u32>,
    /// Compatibilidad con recetas de vekocr: `after_light` salta el nivel 2.
    #[serde(default)]
    pub stage: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub min_confidence: Option<f64>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
}

/// Comportamiento para un tipo de documento. Todo opcional: lo que falta se
/// hereda de `defaults` y, después, del entorno y del código.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct DocumentRecipe {
    #[serde(default)]
    pub route: Option<Route>,
    /// Confianza mínima del OCR (0–1 o 0–100).
    #[serde(default)]
    pub min_confidence: Option<f64>,
    #[serde(default)]
    pub ocr_language: Option<String>,
    #[serde(default)]
    pub ocr_dpi: Option<u32>,
    #[serde(default)]
    pub max_pages: Option<u32>,
    /// País para corregir IDs (`panama`, `mexico`, `colombia`).
    #[serde(default)]
    pub country: Option<String>,
    /// Normalizar negativos contables `(1,000.00)` → `-1000.00`.
    #[serde(default)]
    pub accounting: Option<bool>,
    #[serde(default)]
    pub required_fields: Option<Vec<String>>,
    /// Validadores por campo, para campos declarados sin `fields`.
    #[serde(default)]
    pub validators: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub fields: Option<BTreeMap<String, FieldSpec>>,
    /// Pool de workers por nivel: `{"2": gpu, "3": gpu-grande}` (claves entre comillas).
    #[serde(default)]
    pub pools: Option<BTreeMap<String, String>>,
    #[serde(default, alias = "vision_llm")]
    pub vision: Option<VisionRecipe>,
    /// Calidad mínima de imagen (0–1) por debajo de la cual se responde
    /// `unreadable` sin gastar OCR.
    #[serde(default)]
    pub min_image_quality: Option<f64>,
    // Claves de recetas de vekocr que se aceptan para no romper archivos
    // existentes. No tienen efecto en vlkr.
    #[serde(default, skip_serializing)]
    pub det_limit_side_len: Option<u32>,
    #[serde(default, skip_serializing)]
    pub paddle_variant: Option<String>,
}

impl DocumentRecipe {
    /// `self` con lo definido en `otra` encima.
    pub fn merge(&self, otra: &DocumentRecipe) -> DocumentRecipe {
        fn o<T: Clone>(base: &Option<T>, encima: &Option<T>) -> Option<T> {
            encima.clone().or_else(|| base.clone())
        }
        let fields = match (&self.fields, &otra.fields) {
            (Some(a), Some(b)) => {
                let mut m = a.clone();
                m.extend(b.clone());
                Some(m)
            }
            (a, b) => o(a, b),
        };
        let validators = match (&self.validators, &otra.validators) {
            (Some(a), Some(b)) => {
                let mut m = a.clone();
                m.extend(b.clone());
                Some(m)
            }
            (a, b) => o(a, b),
        };
        let pools = match (&self.pools, &otra.pools) {
            (Some(a), Some(b)) => {
                let mut m = a.clone();
                m.extend(b.clone());
                Some(m)
            }
            (a, b) => o(a, b),
        };
        let vision = match (&self.vision, &otra.vision) {
            (Some(a), Some(b)) => Some(VisionRecipe {
                max_pages: o(&a.max_pages, &b.max_pages),
                dpi: o(&a.dpi, &b.dpi),
                stage: o(&a.stage, &b.stage),
                enabled: o(&a.enabled, &b.enabled),
                min_confidence: o(&a.min_confidence, &b.min_confidence),
                model: o(&a.model, &b.model),
                provider: o(&a.provider, &b.provider),
            }),
            (a, b) => o(a, b),
        };
        DocumentRecipe {
            route: o(&self.route, &otra.route),
            min_confidence: o(&self.min_confidence, &otra.min_confidence),
            ocr_language: o(&self.ocr_language, &otra.ocr_language),
            ocr_dpi: o(&self.ocr_dpi, &otra.ocr_dpi),
            max_pages: o(&self.max_pages, &otra.max_pages),
            country: o(&self.country, &otra.country),
            accounting: o(&self.accounting, &otra.accounting),
            required_fields: o(&self.required_fields, &otra.required_fields),
            validators,
            fields,
            pools,
            vision,
            min_image_quality: o(&self.min_image_quality, &otra.min_image_quality),
            det_limit_side_len: o(&self.det_limit_side_len, &otra.det_limit_side_len),
            paddle_variant: o(&self.paddle_variant, &otra.paddle_variant),
        }
    }

    /// La ruta efectiva. Una receta de vekocr con `vision_llm.stage:
    /// after_light` equivale a `cpu-then-api`.
    pub fn ruta(&self) -> Route {
        if let Some(r) = self.route {
            return r;
        }
        match self.vision.as_ref().and_then(|v| v.stage.as_deref()) {
            Some("after_light") => Route::CpuThenApi,
            _ => Route::Cascade,
        }
    }

    pub fn confianza_minima(&self) -> f64 {
        self.min_confidence
            .or_else(|| env_f64("VLKR_MIN_CONFIDENCE"))
            .unwrap_or(0.80)
    }

    pub fn idioma(&self) -> String {
        self.ocr_language
            .clone()
            .or_else(|| std::env::var("VLKR_OCR_LANGUAGE").ok())
            .unwrap_or_else(|| "spa".into())
    }

    pub fn dpi(&self) -> u32 {
        self.ocr_dpi.unwrap_or(300)
    }

    /// Campos obligatorios: los de `required_fields` más los `required: true`.
    pub fn campos_obligatorios(&self) -> Vec<String> {
        let mut v = self.required_fields.clone().unwrap_or_default();
        if let Some(f) = &self.fields {
            for (nombre, spec) in f {
                if spec.required && !v.contains(nombre) {
                    v.push(nombre.clone());
                }
            }
        }
        v
    }

    /// El validador de un campo: el de `fields.x.validator` o el de `validators.x`.
    pub fn validador_de(&self, campo: &str) -> Option<String> {
        self.fields
            .as_ref()
            .and_then(|f| f.get(campo))
            .and_then(|s| s.validator.clone())
            .or_else(|| self.validators.as_ref().and_then(|v| v.get(campo).cloned()))
    }
}

fn env_f64(nombre: &str) -> Option<f64> {
    std::env::var(nombre).ok()?.trim().parse().ok()
}

/// Las recetas cargadas: `defaults` + sobreescrituras por tipo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct RecipeBook {
    #[serde(default)]
    pub defaults: DocumentRecipe,
    #[serde(default, alias = "document_types")]
    pub types: BTreeMap<String, DocumentRecipe>,
}

impl RecipeBook {
    /// Receta efectiva para un tipo: `defaults` con el tipo encima.
    pub fn para(&self, tipo: Option<&str>) -> DocumentRecipe {
        match tipo.map(|t| t.trim().to_lowercase()) {
            Some(t) => match self.types.get(&t) {
                Some(esp) => self.defaults.merge(esp),
                None => self.defaults.clone(),
            },
            None => self.defaults.clone(),
        }
    }

    pub fn tipos(&self) -> Vec<String> {
        self.types.keys().cloned().collect()
    }

    /// Lee una receta de disco. YAML o JSON según la extensión.
    pub fn cargar(ruta: &Path) -> Result<RecipeBook, RecipeError> {
        let contenido = std::fs::read_to_string(ruta)
            .map_err(|e| RecipeError::Lectura(ruta.display().to_string(), e.to_string()))?;
        let ext = ruta
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        RecipeBook::parsear(&contenido, ext == "yml" || ext == "yaml")
    }

    /// Lee la receta de `VLKR_RECIPES_FILE` (o `VEKOCR_RECIPES_FILE`, de
    /// respaldo). Sin archivo, un libro vacío: todo cae al entorno y al código.
    pub fn desde_entorno() -> Result<RecipeBook, RecipeError> {
        let ruta = std::env::var("VLKR_RECIPES_FILE")
            .or_else(|_| std::env::var("VEKOCR_RECIPES_FILE"))
            .ok()
            .filter(|s| !s.trim().is_empty());
        match ruta {
            Some(r) => RecipeBook::cargar(Path::new(&r)),
            None => Ok(RecipeBook::por_defecto()),
        }
    }

    /// Las recetas que trae el binario: cédula, factura, comprobante y estado financiero, las
    /// mismas de `examples/recetas.yml`. Así `document_type=cedula` funciona sin configurar
    /// nada; un archivo en `VLKR_RECIPES_FILE` (o `--recipes`) las reemplaza enteras.
    pub fn por_defecto() -> RecipeBook {
        RecipeBook::parsear(RECETAS_POR_DEFECTO, true).expect("las recetas incluidas son válidas (lo prueba CI)")
    }

    pub fn parsear(contenido: &str, yaml: bool) -> Result<RecipeBook, RecipeError> {
        if contenido.trim().is_empty() {
            return Ok(RecipeBook::default());
        }
        let valor: Value = if yaml {
            serde_yaml::from_str(contenido)
                .map_err(|e| RecipeError::Invalida(format!("YAML inválido: {e}")))?
        } else {
            serde_json::from_str(contenido)
                .map_err(|e| RecipeError::Invalida(format!("JSON inválido: {e}")))?
        };
        if valor.is_null() {
            return Ok(RecipeBook::default());
        }
        rechazar_secretos(&valor, "")?;
        let mut libro: RecipeBook = serde_json::from_value(valor)
            .map_err(|e| RecipeError::Invalida(e.to_string()))?;
        libro.types = libro
            .types
            .into_iter()
            .map(|(k, v)| (k.trim().to_lowercase(), v))
            .collect();
        libro.normalizar_y_validar()?;
        Ok(libro)
    }

    fn normalizar_y_validar(&mut self) -> Result<(), RecipeError> {
        validar_receta(&mut self.defaults, "defaults")?;
        for (nombre, r) in self.types.iter_mut() {
            validar_receta(r, &format!("types.{nombre}"))?;
        }
        Ok(())
    }
}

/// Acepta 0.90 o 90: las dos notaciones se usan en la práctica.
fn confianza(valor: &mut Option<f64>, ctx: &str) -> Result<(), RecipeError> {
    if let Some(v) = valor {
        let mut n = *v;
        if n > 1.0 {
            n /= 100.0;
        }
        if !(0.0..=1.0).contains(&n) {
            return Err(RecipeError::Invalida(format!(
                "{ctx}: fuera de rango (0-1 o 0-100): {v}"
            )));
        }
        *valor = Some(n);
    }
    Ok(())
}

fn validar_receta(r: &mut DocumentRecipe, ctx: &str) -> Result<(), RecipeError> {
    confianza(&mut r.min_confidence, &format!("{ctx}.min_confidence"))?;
    confianza(&mut r.min_image_quality, &format!("{ctx}.min_image_quality"))?;
    if let Some(v) = r.vision.as_mut() {
        confianza(&mut v.min_confidence, &format!("{ctx}.vision.min_confidence"))?;
        if let Some(s) = &v.stage {
            if s != "after_light" && s != "after_heavy" {
                return Err(RecipeError::Invalida(format!(
                    "{ctx}.vision.stage: debe ser after_light o after_heavy, llegó {s:?}"
                )));
            }
        }
        if let Some(dpi) = v.dpi {
            if !(72..=600).contains(&dpi) {
                return Err(RecipeError::Invalida(format!("{ctx}.vision.dpi: 72-600, llegó {dpi}")));
            }
        }
        if v.max_pages == Some(0) {
            return Err(RecipeError::Invalida(format!("{ctx}.vision.max_pages: mínimo 1")));
        }
    }
    if let Some(dpi) = r.ocr_dpi {
        if !(72..=600).contains(&dpi) {
            return Err(RecipeError::Invalida(format!("{ctx}.ocr_dpi: 72-600, llegó {dpi}")));
        }
    }
    if r.max_pages == Some(0) {
        return Err(RecipeError::Invalida(format!("{ctx}.max_pages: mínimo 1")));
    }
    if let Some(p) = &r.country {
        if crate::sanitize::Pais::desde(p).is_none() {
            return Err(RecipeError::Invalida(format!(
                "{ctx}.country: panama, mexico o colombia, llegó {p:?}"
            )));
        }
    }
    let revisar_validador = |nombre: &str, campo: &str| -> Result<(), RecipeError> {
        if !validators::existe(nombre) {
            return Err(RecipeError::Invalida(format!(
                "{ctx}: validador desconocido {nombre:?} en el campo {campo:?} (válidos: {})",
                validators::NOMBRES.join(", ")
            )));
        }
        Ok(())
    };
    if let Some(vs) = &r.validators {
        for (campo, v) in vs {
            revisar_validador(v, campo)?;
        }
    }
    if let Some(fs) = &r.fields {
        for (campo, spec) in fs {
            if let Some(v) = &spec.validator {
                revisar_validador(v, campo)?;
            }
            if let Some(p) = &spec.pattern {
                regex::Regex::new(p).map_err(|e| {
                    RecipeError::Invalida(format!("{ctx}.fields.{campo}.pattern: {e}"))
                })?;
            }
            if spec.pattern.is_none() && spec.labels.is_empty() {
                return Err(RecipeError::Invalida(format!(
                    "{ctx}.fields.{campo}: necesita `pattern` o `labels`"
                )));
            }
            if let Some(n) = &spec.normalize {
                if n != "fecha" && n != "monto" && n != "mayusculas" {
                    return Err(RecipeError::Invalida(format!(
                        "{ctx}.fields.{campo}.normalize: fecha, monto o mayusculas, llegó {n:?}"
                    )));
                }
            }
        }
    }
    Ok(())
}

const PALABRAS_SECRETAS: &[&str] = &["api_key", "apikey", "secret", "token", "password", "passwd", "credential"];

/// Una clave con pinta de secreto aborta la carga con un mensaje claro, antes
/// de que el archivo llegue a git con la clave dentro.
fn rechazar_secretos(v: &Value, ruta: &str) -> Result<(), RecipeError> {
    match v {
        Value::Object(m) => {
            for (k, hijo) in m {
                let kl = k.to_ascii_lowercase();
                let aqui = if ruta.is_empty() { k.clone() } else { format!("{ruta}.{k}") };
                if PALABRAS_SECRETAS.iter().any(|p| kl.contains(p)) {
                    return Err(RecipeError::Invalida(format!(
                        "{aqui}: las recetas no aceptan secretos (van a git). Pon la clave en el entorno."
                    )));
                }
                rechazar_secretos(hijo, &aqui)?;
            }
            Ok(())
        }
        Value::Array(a) => {
            for (i, hijo) in a.iter().enumerate() {
                rechazar_secretos(hijo, &format!("{ruta}[{i}]"))?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EJEMPLO: &str = r#"
defaults:
  min_confidence: 80
  route: cascade
types:
  cedula:
    route: cpu-then-api
    country: panama
    fields:
      numero:
        pattern: '\b(\d{1,2}-\d{1,4}-\d{1,6})\b'
        validator: cedula_pa
        required: true
  factura:
    required_fields: [ruc, total]
    validators: { ruc: ruc_pa, total: monto }
"#;

    #[test]
    fn carga_y_mezcla() {
        let l = RecipeBook::parsear(EJEMPLO, true).unwrap();
        assert_eq!(l.defaults.min_confidence, Some(0.80));
        let c = l.para(Some("Cedula"));
        assert_eq!(c.ruta(), Route::CpuThenApi);
        assert_eq!(c.confianza_minima(), 0.80);
        assert_eq!(c.campos_obligatorios(), vec!["numero".to_string()]);
        let f = l.para(Some("factura"));
        assert_eq!(f.ruta(), Route::Cascade);
        assert_eq!(f.validador_de("ruc").as_deref(), Some("ruc_pa"));
        assert_eq!(l.para(Some("otro")).ruta(), Route::Cascade);
    }

    #[test]
    fn clave_desconocida_falla() {
        let e = RecipeBook::parsear("defaults:\n  min_confidense: 0.8\n", true).unwrap_err();
        assert!(e.to_string().contains("min_confidense"));
    }

    #[test]
    fn rechaza_secretos() {
        let e = RecipeBook::parsear("defaults:\n  vision:\n    api_key: sk-123\n", true).unwrap_err();
        assert!(e.to_string().contains("secretos"));
    }

    #[test]
    fn validador_desconocido_falla() {
        let e = RecipeBook::parsear(
            r#"{"types":{"x":{"validators":{"a":"inventado"}}}}"#,
            false,
        )
        .unwrap_err();
        assert!(e.to_string().contains("inventado"));
    }

    #[test]
    fn el_ejemplo_del_repo_carga() {
        let l = RecipeBook::parsear(include_str!("../../../examples/recetas.yml"), true).unwrap();
        assert_eq!(l.para(Some("cedula")).ruta(), Route::CpuThenApi);
        assert_eq!(l.para(Some("estado_financiero")).ruta(), Route::DirectGpu);
        assert!(l.para(Some("factura")).campos_obligatorios().contains(&"total".to_string()));
    }

    #[test]
    fn receta_de_vekocr_sigue_valiendo() {
        let r = r#"
defaults:
  min_confidence: 0.80
  vision_llm:
    stage: after_heavy
    max_pages: 3
    dpi: 150
document_types:
  kyc_form:
    det_limit_side_len: 1280
    vision_llm:
      stage: after_light
      min_confidence: 0.95
"#;
        let l = RecipeBook::parsear(r, true).unwrap();
        assert_eq!(l.para(Some("kyc_form")).ruta(), Route::CpuThenApi);
        assert_eq!(l.para(None).ruta(), Route::Cascade);
        assert_eq!(l.para(Some("kyc_form")).vision.unwrap().max_pages, Some(3));
    }

    #[test]
    fn las_recetas_incluidas_son_las_de_ejemplo_y_cargan() {
        let ejemplo = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/recetas.yml")).unwrap();
        assert_eq!(
            ejemplo.replace("
", "
"),
            RECETAS_POR_DEFECTO.replace("
", "
"),
            "copia examples/recetas.yml a crates/vlkr-core/src/recetas.yml"
        );
        let r = RecipeBook::por_defecto();
        for tipo in ["cedula", "factura", "comprobante", "estado_financiero"] {
            assert!(r.tipos().iter().any(|t| t == tipo), "{tipo}");
        }
    }
}
