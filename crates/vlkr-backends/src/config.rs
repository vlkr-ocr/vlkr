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

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use vlkr_core::backend::SharedBackend;

use crate::{anthropic, digital, google, ocr_http, openai, tesseract};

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
}
