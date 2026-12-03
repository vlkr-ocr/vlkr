//! Configuración de INFRAESTRUCTURA: qué backends hay y en qué nivel.
//!
//! ```yaml
//! backends:
//!   digital:   { kind: digital }
//!   tesseract: { kind: tesseract }
//!   rapidocr:  { kind: ocr-http, url: http://localhost:9000/ocr }
//!   gpu:       { kind: pool, pool: gpu }          # workers vlkr conectados
//!   vision:    { kind: openai, base_url: http://gpu-pod:8000/v1, model: PaddleOCR-VL-1.6 }
//!   claude:    { kind: anthropic, api_key_env: VLKR_ANTHROPIC_KEY }
//!   google:    { kind: google-vision, api_key_env: VLKR_GOOGLE_KEY }
//! tiers:
//!   "0": [digital]
//!   "1": [tesseract]
//!   "2": [gpu, vision]        # el segundo es respaldo del primero
//!   "3": [claude, google]
//! ```
//!
//! Las claves NUNCA van aquí: solo el nombre de la variable de entorno
//! (`api_key_env`). Un campo `api_key` hace fallar la carga.
//!
//! Sin archivo, vlkr arma la configuración de un [`Perfil`]: `light` (todo en CPU) o
//! `heavy` (lo mismo más un nivel 2 con uno o varios modelos en GPU).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use vlkr_core::backend::SharedBackend;

use crate::{anthropic, digital, google, oar, ocr_http, openai, tesseract};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum BackendSpec {
    Digital,
    Tesseract {
        #[serde(default)]
        binary: Option<String>,
        #[serde(default)]
        psm: Option<u32>,
    },
    /// PP-OCRv6 dentro del proceso (oar-ocr). `preset`: v6-tiny, v6-small (por defecto),
    /// v6-medium o latin; `det`/`rec`/`dict` cambian un modelo suelto (nombre registrado o ruta).
    /// `device`: cpu (por defecto) o cuda[:N]. Sin la feature `oar`, la cascada lo salta.
    Oar {
        #[serde(default)]
        preset: Option<String>,
        #[serde(default)]
        det: Option<String>,
        #[serde(default)]
        rec: Option<String>,
        #[serde(default)]
        dict: Option<String>,
        #[serde(default)]
        device: Option<String>,
    },
    OcrHttp {
        url: String,
        #[serde(default)]
        external: Option<bool>,
        #[serde(default)]
        confidence_trusted: Option<bool>,
    },
    Openai {
        base_url: String,
        model: String,
        #[serde(default)]
        api_key_env: Option<String>,
        #[serde(default)]
        max_tokens: Option<u32>,
        #[serde(default)]
        external: Option<bool>,
    },
    Anthropic {
        #[serde(default)]
        model: Option<String>,
        api_key_env: String,
        #[serde(default)]
        base_url: Option<String>,
    },
    GoogleVision {
        api_key_env: String,
    },
    /// Un pool de workers `vlkr worker`. Lo construye el servidor.
    Pool {
        pool: String,
        /// Segundos de espera a que un worker tome la tarea antes de pasar al respaldo.
        #[serde(default)]
        wait_seconds: Option<u64>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct InfraConfig {
    #[serde(default)]
    pub backends: BTreeMap<String, BackendSpec>,
    #[serde(default)]
    pub tiers: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("configuración inválida: {0}")]
    Invalida(String),
}

/// Modo de despliegue cuando no hay archivo de configuración.
///
/// - `light`: todo en CPU. Nivel 0 el texto digital; nivel 1 PP-OCRv6 en el proceso (si el
///   binario trae `oar`) y Tesseract de respaldo; nivel 3 las APIs cuyas claves existan.
/// - `heavy`: lo de `light` más un nivel 2 en GPU: uno o varios modelos servidos en formato
///   OpenAI (`VLKR_GPU_MODELS`, se prueban en orden) y los workers del pool `VLKR_GPU_POOL`
///   (por defecto `gpu`). Con `oar-cuda`, PP-OCRv6 pasa a la GPU con el preset `v6-medium`.
///   `VLKR_SPECIALIZED_POOLS` declara pools que solo usan las recetas que los nombran.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Perfil {
    #[default]
    Light,
    Heavy,
}

impl Perfil {
    pub fn desde(s: &str) -> Option<Perfil> {
        match s.trim().to_ascii_lowercase().as_str() {
            "light" | "ligero" | "cpu" => Some(Perfil::Light),
            "heavy" | "pesado" | "gpu" => Some(Perfil::Heavy),
            _ => None,
        }
    }

    pub fn nombre(self) -> &'static str {
        match self {
            Perfil::Light => "light",
            Perfil::Heavy => "heavy",
        }
    }
}

/// Los modelos en GPU de `VLKR_GPU_MODELS`: `nombre=URL#modelo`, separados por comas, en el
/// orden en que se prueban. Ejemplo:
/// `paddleocr-vl=http://localhost:8000/v1#PaddlePaddle/PaddleOCR-VL-1.6,glm-ocr=http://localhost:8001/v1#zai-org/GLM-OCR`
pub fn parsear_modelos_gpu(texto: &str) -> Result<Vec<(String, String, String)>, ConfigError> {
    let mut v: Vec<(String, String, String)> = Vec::new();
    for parte in texto.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (nombre, resto) = parte
            .split_once('=')
            .ok_or_else(|| ConfigError::Invalida(format!("VLKR_GPU_MODELS: {parte:?} debe ser nombre=URL#modelo")))?;
        let (url, modelo) = resto
            .rsplit_once('#')
            .ok_or_else(|| ConfigError::Invalida(format!("VLKR_GPU_MODELS: {parte:?} no dice el modelo (URL#modelo)")))?;
        let (nombre, url, modelo) = (nombre.trim(), url.trim(), modelo.trim());
        if nombre.is_empty() || url.is_empty() || modelo.is_empty() {
            return Err(ConfigError::Invalida(format!("VLKR_GPU_MODELS: {parte:?} está incompleto")));
        }
        if v.iter().any(|(n, _, _)| n == nombre) {
            return Err(ConfigError::Invalida(format!("VLKR_GPU_MODELS: {nombre:?} está repetido")));
        }
        v.push((nombre.to_string(), url.to_string(), modelo.to_string()));
    }
    Ok(v)
}

impl InfraConfig {
    /// La configuración por defecto: PDF digital en el nivel 0 y Tesseract en
    /// el 1. Si están las variables del LLM de visión de vekocr, se suma como
    /// nivel 3 para que un despliegue migrado siga funcionando igual.
    pub fn por_defecto() -> InfraConfig {
        let mut c = InfraConfig::default();
        c.backends.insert("digital".into(), BackendSpec::Digital);
        c.backends.insert("tesseract".into(), BackendSpec::Tesseract { binary: None, psm: None });
        c.tiers.insert("0".into(), vec!["digital".into()]);
        c.tiers.insert("1".into(), vec!["tesseract".into()]);

        let var = |n: &str| std::env::var(format!("VLKR_{n}")).or_else(|_| std::env::var(format!("VEKOCR_{n}"))).ok();
        let encendido = var("VISION_LLM_ENABLED").is_some_and(|v| matches!(v.trim(), "1" | "true" | "yes" | "on"));
        if encendido {
            let proveedor = var("VISION_LLM_PROVIDER").unwrap_or_else(|| "anthropic".into());
            let clave_env = if std::env::var("VLKR_VISION_LLM_API_KEY").is_ok() {
                "VLKR_VISION_LLM_API_KEY"
            } else {
                "VEKOCR_VISION_LLM_API_KEY"
            }
            .to_string();
            let spec = if proveedor == "openai" {
                BackendSpec::Openai {
                    base_url: var("VISION_LLM_BASE_URL").unwrap_or_else(|| "https://api.openai.com/v1".into()),
                    model: var("VISION_LLM_MODEL").unwrap_or_else(|| "gpt-4o".into()),
                    api_key_env: Some(clave_env),
                    max_tokens: None,
                    external: None,
                }
            } else {
                BackendSpec::Anthropic {
                    model: var("VISION_LLM_MODEL"),
                    api_key_env: clave_env,
                    base_url: var("VISION_LLM_BASE_URL"),
                }
            };
            c.backends.insert("vision-llm".into(), spec);
            c.tiers.insert("3".into(), vec!["vision-llm".into()]);
        }
        c
    }

    /// La configuración de un perfil, leída del entorno. `light` es [`InfraConfig::por_defecto`]
    /// con PP-OCRv6 delante de Tesseract (si el binario lo trae) y las APIs con clave en el 3.
    pub fn perfil(perfil: Perfil) -> Result<InfraConfig, ConfigError> {
        // Una variable vacía (p. ej. `VLKR_ANTHROPIC_KEY=` en un compose) cuenta como ausente.
        InfraConfig::perfil_con(perfil, oar::DISPONIBLE, cfg!(feature = "oar-cuda"), |n| {
            std::env::var(n).ok().filter(|v| !v.trim().is_empty())
        })
    }

    /// [`InfraConfig::perfil`] sin tocar el entorno ni las features (para las pruebas).
    pub fn perfil_con(
        perfil: Perfil,
        con_oar: bool,
        con_cuda: bool,
        env: impl Fn(&str) -> Option<String>,
    ) -> Result<InfraConfig, ConfigError> {
        let mut c = InfraConfig::por_defecto();
        let heavy = perfil == Perfil::Heavy;

        // Nivel 1: PP-OCRv6 delante y Tesseract de respaldo.
        if con_oar {
            let gpu = heavy && con_cuda;
            let preset = env("VLKR_OAR_PRESET").unwrap_or_else(|| if gpu { "v6-medium" } else { "v6-small" }.into());
            let device = if gpu { Some(env("VLKR_OAR_DEVICE").unwrap_or_else(|| "cuda:0".into())) } else { None };
            c.backends.insert(
                "oar".into(),
                BackendSpec::Oar { preset: Some(preset), det: None, rec: None, dict: None, device },
            );
            c.tiers.insert("1".into(), vec!["oar".into(), "tesseract".into()]);
        }

        // Nivel 3: las APIs cuya clave existe, en este orden.
        let mut apis: Vec<String> = c.tiers.get("3").cloned().unwrap_or_default();
        if env("VLKR_ANTHROPIC_KEY").is_some() {
            c.backends.insert(
                "claude".into(),
                BackendSpec::Anthropic {
                    model: env("VLKR_ANTHROPIC_MODEL"),
                    api_key_env: "VLKR_ANTHROPIC_KEY".into(),
                    base_url: None,
                },
            );
            apis.push("claude".into());
        }
        if env("VLKR_GOOGLE_KEY").is_some() {
            c.backends.insert("google".into(), BackendSpec::GoogleVision { api_key_env: "VLKR_GOOGLE_KEY".into() });
            apis.push("google".into());
        }
        if env("VLKR_OPENAI_KEY").is_some() {
            c.backends.insert(
                "openai".into(),
                BackendSpec::Openai {
                    base_url: env("VLKR_OPENAI_BASE_URL").unwrap_or_else(|| "https://api.openai.com/v1".into()),
                    model: env("VLKR_OPENAI_MODEL").unwrap_or_else(|| "gpt-4o".into()),
                    api_key_env: Some("VLKR_OPENAI_KEY".into()),
                    max_tokens: None,
                    external: None,
                },
            );
            apis.push("openai".into());
        }
        if !apis.is_empty() {
            c.tiers.insert("3".into(), apis);
        }

        // Nivel 2 (solo heavy): modelos en GPU de la red propia, luego los workers del pool.
        if heavy {
            let mut gpu = Vec::new();
            let clave_gpu = env("VLKR_GPU_API_KEY").map(|_| "VLKR_GPU_API_KEY".to_string());
            for (nombre, url, modelo) in parsear_modelos_gpu(&env("VLKR_GPU_MODELS").unwrap_or_default())? {
                if c.backends.contains_key(&nombre) || nombre == "gpu-pool" {
                    return Err(ConfigError::Invalida(format!("VLKR_GPU_MODELS: {nombre:?} choca con otro backend")));
                }
                c.backends.insert(
                    nombre.clone(),
                    BackendSpec::Openai {
                        base_url: url,
                        model: modelo,
                        api_key_env: clave_gpu.clone(),
                        max_tokens: None,
                        // Servidos en la red propia: el documento no sale.
                        external: Some(false),
                    },
                );
                gpu.push(nombre);
            }
            let pool = env("VLKR_GPU_POOL").unwrap_or_else(|| "gpu".into());
            let espera = env("VLKR_GPU_POOL_WAIT").and_then(|v| v.trim().parse().ok());
            c.backends.insert("gpu-pool".into(), BackendSpec::Pool { pool: pool.clone(), wait_seconds: espera });
            gpu.push("gpu-pool".into());
            c.tiers.insert("2".into(), gpu);

            // Pools especializados: no están en ningún nivel; los usa solo la receta que los
            // nombra (`pools: {"2": identidad}`), p. ej. workers con EasyOCR para fotos de cédulas.
            let mut vistos = vec![pool];
            for nombre in env("VLKR_SPECIALIZED_POOLS").unwrap_or_default().split(',').map(str::trim) {
                if nombre.is_empty() {
                    continue;
                }
                if !nombre.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_') {
                    return Err(ConfigError::Invalida(format!(
                        "VLKR_SPECIALIZED_POOLS: {nombre:?} (solo letras, números, - y _)"
                    )));
                }
                if vistos.iter().any(|v| v == nombre) {
                    return Err(ConfigError::Invalida(format!("VLKR_SPECIALIZED_POOLS: {nombre:?} está repetido")));
                }
                vistos.push(nombre.to_string());
                c.backends.insert(
                    format!("pool-{nombre}"),
                    BackendSpec::Pool { pool: nombre.to_string(), wait_seconds: espera },
                );
            }
        }
        c.validar()?;
        Ok(c)
    }

    pub fn cargar(ruta: &Path) -> Result<InfraConfig, ConfigError> {
        let t = std::fs::read_to_string(ruta)
            .map_err(|e| ConfigError::Invalida(format!("{}: {e}", ruta.display())))?;
        let yaml = ruta.extension().is_some_and(|e| e == "yml" || e == "yaml");
        InfraConfig::parsear(&t, yaml)
    }

    pub fn parsear(texto: &str, yaml: bool) -> Result<InfraConfig, ConfigError> {
        let v: serde_json::Value = if yaml {
            serde_yaml::from_str(texto).map_err(|e| ConfigError::Invalida(format!("YAML: {e}")))?
        } else {
            serde_json::from_str(texto).map_err(|e| ConfigError::Invalida(format!("JSON: {e}")))?
        };
        if contiene_clave(&v) {
            return Err(ConfigError::Invalida(
                "la configuración no acepta claves: usa `api_key_env` con el nombre de la variable de entorno".into(),
            ));
        }
        let c: InfraConfig = serde_json::from_value(v).map_err(|e| ConfigError::Invalida(e.to_string()))?;
        c.validar()?;
        Ok(c)
    }

    fn validar(&self) -> Result<(), ConfigError> {
        for (nivel, lista) in &self.tiers {
            let n: u8 = nivel
                .parse()
                .map_err(|_| ConfigError::Invalida(format!("nivel {nivel:?}: debe ser 0, 1, 2 o 3")))?;
            if n > 3 {
                return Err(ConfigError::Invalida(format!("nivel {n}: debe ser 0, 1, 2 o 3")));
            }
            for b in lista {
                if !self.backends.contains_key(b) {
                    return Err(ConfigError::Invalida(format!("el nivel {n} usa el backend {b:?}, que no está declarado")));
                }
            }
        }
        for (nombre, spec) in &self.backends {
            if let BackendSpec::Oar { preset, device, .. } = spec {
                if let Some(p) = preset {
                    if oar::preset(p).is_none() {
                        return Err(ConfigError::Invalida(format!(
                            "{nombre}: preset {p:?} desconocido ({})",
                            oar::PRESETS.join(", ")
                        )));
                    }
                }
                if let Some(d) = device {
                    let tipo = d.split(':').next().unwrap_or("");
                    if tipo != "cpu" && tipo != "cuda" {
                        return Err(ConfigError::Invalida(format!("{nombre}: device {d:?}: usa cpu o cuda[:N]")));
                    }
                }
            }
            let url = match spec {
                BackendSpec::OcrHttp { url, .. } => Some(url),
                BackendSpec::Openai { base_url, .. } => Some(base_url),
                BackendSpec::Anthropic { base_url: Some(u), .. } => Some(u),
                _ => None,
            };
            if let Some(u) = url {
                let p = url::Url::parse(u).map_err(|e| ConfigError::Invalida(format!("{nombre}: URL inválida: {e}")))?;
                if p.scheme() != "http" && p.scheme() != "https" {
                    return Err(ConfigError::Invalida(format!("{nombre}: solo http o https")));
                }
                if !p.username().is_empty() || p.password().is_some() {
                    return Err(ConfigError::Invalida(format!("{nombre}: la URL no puede llevar credenciales")));
                }
            }
        }
        Ok(())
    }

    /// Los pools declarados: `(nombre del backend, pool, espera)`.
    pub fn pools(&self) -> Vec<(String, String, u64)> {
        self.backends
            .iter()
            .filter_map(|(n, s)| match s {
                BackendSpec::Pool { pool, wait_seconds } => Some((n.clone(), pool.clone(), wait_seconds.unwrap_or(30))),
                _ => None,
            })
            .collect()
    }

    /// Construye los backends que viven en este proceso. Los `pool` los pasa
    /// quien llama (el servidor), en `externos`.
    pub fn construir(
        &self,
        externos: &BTreeMap<String, SharedBackend>,
    ) -> Result<BTreeMap<u8, Vec<SharedBackend>>, ConfigError> {
        let mut hechos: BTreeMap<String, SharedBackend> = BTreeMap::new();
        for (nombre, spec) in &self.backends {
            let b: Option<SharedBackend> = match spec {
                BackendSpec::Digital => Some(Arc::new(digital::Digital::new(nombre))),
                BackendSpec::Tesseract { binary, psm } => {
                    let mut t = tesseract::Tesseract::new(nombre).con_psm(*psm);
                    if let Some(b) = binary {
                        t = t.con_binario(b);
                    }
                    Some(Arc::new(t))
                }
                BackendSpec::OcrHttp { url, external, confidence_trusted } => {
                    let mut o = ocr_http::OcrHttp::new(nombre, url);
                    if let Some(e) = external {
                        o.externo = *e;
                    }
                    if let Some(c) = confidence_trusted {
                        o.confianza_fiable = *c;
                    }
                    Some(Arc::new(o))
                }
                BackendSpec::Openai { base_url, model, api_key_env, max_tokens, external } => {
                    let mut o = openai::OpenAi::new(nombre, base_url, model, api_key_env.clone());
                    if let Some(m) = max_tokens {
                        o.max_tokens = *m;
                    }
                    if let Some(e) = external {
                        o.externo = *e;
                    }
                    Some(Arc::new(o))
                }
                BackendSpec::Anthropic { model, api_key_env, base_url } => Some(Arc::new(anthropic::Anthropic::new(
                    nombre,
                    model.as_deref(),
                    api_key_env,
                    base_url.as_deref(),
                ))),
                BackendSpec::GoogleVision { api_key_env } => Some(Arc::new(google::GoogleVision::new(nombre, api_key_env))),
                BackendSpec::Oar { preset, det, rec, dict, device } => {
                    let nombre_preset = preset.as_deref().unwrap_or("v6-small");
                    let mut m = oar::preset(nombre_preset).ok_or_else(|| {
                        ConfigError::Invalida(format!(
                            "{nombre}: preset {nombre_preset:?} desconocido ({})",
                            oar::PRESETS.join(", ")
                        ))
                    })?;
                    if let Some(d) = det {
                        m.det = d.clone();
                    }
                    if let Some(r) = rec {
                        m.rec = r.clone();
                    }
                    if let Some(d) = dict {
                        m.dict = d.clone();
                    }
                    Some(Arc::new(oar::Oar::new(nombre, m, device.clone())))
                }
                BackendSpec::Pool { .. } => externos.get(nombre).cloned(),
            };
            if let Some(b) = b {
                hechos.insert(nombre.clone(), b);
            }
        }
        let mut niveles = BTreeMap::new();
        for (nivel, lista) in &self.tiers {
            let n: u8 = nivel.parse().map_err(|_| ConfigError::Invalida(format!("nivel {nivel:?}")))?;
            let v: Vec<SharedBackend> = lista.iter().filter_map(|b| hechos.get(b).cloned()).collect();
            niveles.insert(n, v);
        }
        Ok(niveles)
    }
}

fn contiene_clave(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Object(m) => m.iter().any(|(k, x)| {
            let k = k.to_ascii_lowercase();
            let sospechosa = matches!(k.as_str(), "key" | "apikey" | "token" | "secret" | "password" | "bearer")
                || ["_key", "_token", "_secret", "_password"].iter().any(|s| k.ends_with(s));
            sospechosa || contiene_clave(x)
        }),
        serde_json::Value::Array(a) => a.iter().any(contiene_clave),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carga_y_construye() {
        let c = InfraConfig::parsear(
            r#"
backends:
  digital: { kind: digital }
  tess: { kind: tesseract }
  vision: { kind: openai, base_url: "http://localhost:8000/v1", model: glm-ocr }
  gpu: { kind: pool, pool: gpu }
tiers:
  "0": [digital]
  "1": [tess]
  "2": [gpu, vision]
"#,
            true,
        )
        .unwrap();
        assert_eq!(c.pools(), vec![("gpu".to_string(), "gpu".to_string(), 30)]);
        let n = c.construir(&BTreeMap::new()).unwrap();
        assert_eq!(n[&2].len(), 1, "sin el pool, solo queda el respaldo");
        assert_eq!(n[&2][0].name(), "vision");
        assert!(!n[&2][0].capabilities().external, "localhost no sale del servidor");
    }

    #[test]
    fn los_ejemplos_del_repo_cargan() {
        let c = InfraConfig::parsear(include_str!("../../../examples/vlkr.yml"), true).unwrap();
        assert_eq!(c.pools().len(), 1);
        InfraConfig::parsear(include_str!("../../../examples/worker-gpu.yml"), true).unwrap();
    }

    #[test]
    fn rechaza_claves_y_niveles_raros() {
        assert!(InfraConfig::parsear(
            "backends:\n  g: { kind: google-vision, api_key: abc }\n",
            true
        )
        .is_err());
        assert!(InfraConfig::parsear("tiers:\n  \"7\": []\n", true).is_err());
        assert!(InfraConfig::parsear("tiers:\n  \"1\": [noexiste]\n", true).is_err());
        assert!(InfraConfig::parsear(
            "backends:\n  o: { kind: openai, base_url: \"http://u:p@x/v1\", model: m }\n",
            true
        )
        .is_err());
    }

    fn entorno(pares: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: BTreeMap<String, String> = pares.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        move |n| m.get(n).cloned()
    }

    #[test]
    fn perfil_light_sin_oar_es_el_de_siempre() {
        let c = InfraConfig::perfil_con(Perfil::Light, false, false, entorno(&[])).unwrap();
        assert_eq!(c.tiers["0"], vec!["digital"]);
        assert_eq!(c.tiers["1"], vec!["tesseract"]);
        assert!(!c.tiers.contains_key("2"), "light no tiene GPU");
        assert!(!c.tiers.contains_key("3"), "sin claves no hay APIs");
    }

    #[test]
    fn perfil_light_con_oar_lo_pone_delante_de_tesseract_en_cpu() {
        let c = InfraConfig::perfil_con(Perfil::Light, true, true, entorno(&[])).unwrap();
        assert_eq!(c.tiers["1"], vec!["oar", "tesseract"]);
        match &c.backends["oar"] {
            BackendSpec::Oar { preset, device, .. } => {
                assert_eq!(preset.as_deref(), Some("v6-small"));
                assert_eq!(device, &None, "light nunca usa la GPU aunque el binario traiga CUDA");
            }
            otro => panic!("{otro:?}"),
        }
    }

    #[test]
    fn perfil_light_suma_las_apis_cuya_clave_existe() {
        let c = InfraConfig::perfil_con(
            Perfil::Light,
            false,
            false,
            entorno(&[("VLKR_GOOGLE_KEY", "x"), ("VLKR_ANTHROPIC_KEY", "y")]),
        )
        .unwrap();
        assert_eq!(c.tiers["3"], vec!["claude", "google"]);
        assert!(!c.backends.contains_key("openai"));
        // La configuración nunca guarda la clave, solo el nombre de la variable.
        assert!(!serde_json::to_string(&c).unwrap().contains("\"y\""));
    }

    #[test]
    fn perfil_heavy_con_varios_modelos_en_gpu_y_el_pool() {
        let c = InfraConfig::perfil_con(
            Perfil::Heavy,
            true,
            true,
            entorno(&[(
                "VLKR_GPU_MODELS",
                "paddleocr-vl=http://gpu:8000/v1#PaddlePaddle/PaddleOCR-VL-1.6, glm-ocr=http://gpu:8001/v1#zai-org/GLM-OCR",
            )]),
        )
        .unwrap();
        assert_eq!(c.tiers["2"], vec!["paddleocr-vl", "glm-ocr", "gpu-pool"]);
        match &c.backends["glm-ocr"] {
            BackendSpec::Openai { base_url, model, external, api_key_env, .. } => {
                assert_eq!(base_url, "http://gpu:8001/v1");
                assert_eq!(model, "zai-org/GLM-OCR");
                assert_eq!(external, &Some(false), "un modelo de la red propia no saca el documento");
                assert_eq!(api_key_env, &None);
            }
            otro => panic!("{otro:?}"),
        }
        match &c.backends["oar"] {
            BackendSpec::Oar { preset, device, .. } => {
                assert_eq!(preset.as_deref(), Some("v6-medium"));
                assert_eq!(device.as_deref(), Some("cuda:0"));
            }
            otro => panic!("{otro:?}"),
        }
        assert_eq!(c.pools(), vec![("gpu-pool".to_string(), "gpu".to_string(), 30)]);
    }

    #[test]
    fn perfil_heavy_con_un_solo_modelo_o_solo_workers() {
        let uno = InfraConfig::perfil_con(
            Perfil::Heavy,
            false,
            false,
            entorno(&[("VLKR_GPU_MODELS", "vision=http://localhost:8000/v1#GLM-OCR"), ("VLKR_GPU_POOL", "a100")]),
        )
        .unwrap();
        assert_eq!(uno.tiers["2"], vec!["vision", "gpu-pool"]);
        assert_eq!(uno.pools()[0].1, "a100");
        let workers = InfraConfig::perfil_con(Perfil::Heavy, false, false, entorno(&[])).unwrap();
        assert_eq!(workers.tiers["2"], vec!["gpu-pool"]);
    }

    #[test]
    fn perfil_heavy_declara_pools_especializados_fuera_de_los_niveles() {
        let c = InfraConfig::perfil_con(
            Perfil::Heavy,
            false,
            false,
            entorno(&[("VLKR_SPECIALIZED_POOLS", "identidad, tablas")]),
        )
        .unwrap();
        assert_eq!(c.tiers["2"], vec!["gpu-pool"], "un pool especializado no entra en el nivel");
        let pools: Vec<String> = c.pools().into_iter().map(|(_, p, _)| p).collect();
        assert_eq!(pools, vec!["gpu", "identidad", "tablas"]);
        for malo in ["gpu", "a b", "x,x"] {
            assert!(
                InfraConfig::perfil_con(Perfil::Heavy, false, false, entorno(&[("VLKR_SPECIALIZED_POOLS", malo)])).is_err(),
                "{malo}"
            );
        }
    }

    #[test]
    fn modelos_gpu_mal_escritos_se_rechazan() {
        for malo in [
            "sinigual",
            "a=http://x/v1",
            "a=#modelo",
            "a=http://x/v1#m,a=http://y/v1#m",
            "a=ftp://x/v1#m",
            "a=http://u:p@x/v1#m",
            "tesseract=http://x/v1#m",
        ] {
            assert!(
                InfraConfig::perfil_con(Perfil::Heavy, false, false, entorno(&[("VLKR_GPU_MODELS", malo)])).is_err(),
                "{malo}"
            );
        }
    }

    #[test]
    fn nombres_de_perfil() {
        assert_eq!(Perfil::desde("Heavy"), Some(Perfil::Heavy));
        assert_eq!(Perfil::desde("ligero"), Some(Perfil::Light));
        assert_eq!(Perfil::desde("turbo"), None);
        assert_eq!(Perfil::default().nombre(), "light");
    }

    #[test]
    fn oar_en_archivo_valida_preset_y_dispositivo() {
        let ok = InfraConfig::parsear(
            "backends:\n  oar: { kind: oar, preset: latin, device: cuda:1 }\ntiers:\n  \"1\": [oar]\n",
            true,
        )
        .unwrap();
        assert_eq!(ok.construir(&BTreeMap::new()).unwrap()[&1][0].name(), "oar");
        for malo in ["{ kind: oar, preset: v9 }", "{ kind: oar, device: tpu }", "{ kind: oar, modelo: x }"] {
            let t = format!("backends:\n  oar: {malo}\ntiers:\n  \"1\": [oar]\n");
            assert!(InfraConfig::parsear(&t, true).is_err(), "{malo}");
        }
    }
}
