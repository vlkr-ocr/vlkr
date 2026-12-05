//! Configuración del servidor desde el entorno. Todo lo delicado viene
//! CERRADO por defecto: webhooks, ingesta por URL y retención se encienden a
//! conciencia, no se heredan de un default.
//!
//! Las variables `VEKDOCS_*` del gateway Go se aceptan de respaldo para que un
//! despliegue migrado no cambie de comportamiento sin querer.

use std::collections::BTreeSet;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Settings {
    pub listen: String,
    pub data_dir: PathBuf,
    /// Claves de clientes. Vacío = sin autenticación (solo red privada).
    pub api_keys: Vec<String>,
    /// Claves de workers, distintas de las de clientes.
    pub worker_tokens: Vec<String>,
    /// Hosts a los que se permite hacer webhook. Vacío = webhooks deshabilitados.
    pub webhook_hosts: BTreeSet<String>,
    pub webhook_secret: Option<String>,
    /// Hosts desde los que se permite descargar `source_url`. Vacío = deshabilitado.
    pub source_hosts: BTreeSet<String>,
    pub max_file_bytes: usize,
    /// Cuánto espera `POST /v1/read` antes de devolver 202 con el id del trabajo.
    pub read_wait_secs: u64,
    /// Días que se guardan documentos y resultados. 0 = no se borra nada.
    pub retention_days: u64,
    /// Días que se guarda el documento original de un trabajo terminado. El trabajo y su resultado
    /// siguen. 0 = no se borra.
    pub input_retention_days: u64,
    /// Lecturas simultáneas: protege a un VPS pequeño compartido con n8n.
    pub concurrency: usize,
    /// Segundos que un worker tiene una tarea antes de que vuelva a la cola.
    pub task_lease_secs: u64,
    /// Carpeta con el build de VLKR Studio, servido en `/studio`.
    pub studio_dir: Option<PathBuf>,
}

fn var(nombres: &[&str]) -> Option<String> {
    nombres
        .iter()
        .find_map(|n| std::env::var(n).ok())
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn lista(nombres: &[&str]) -> Vec<String> {
    var(nombres)
        .map(|v| v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
        .unwrap_or_default()
}

fn numero<T: std::str::FromStr>(nombres: &[&str], por_defecto: T) -> T {
    var(nombres).and_then(|v| v.parse().ok()).unwrap_or(por_defecto)
}

impl Settings {
    pub fn desde_entorno() -> Settings {
        let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
        Settings {
            listen: var(&["VLKR_LISTEN"]).unwrap_or_else(|| "127.0.0.1:8015".into()),
            data_dir: var(&["VLKR_DATA_DIR"]).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("./vlkr-data")),
            api_keys: lista(&["VLKR_API_KEYS", "VEKDOCS_API_KEYS"]),
            worker_tokens: lista(&["VLKR_WORKER_TOKENS"]),
            webhook_hosts: lista(&["VLKR_WEBHOOK_ALLOWED_HOSTS", "VEKDOCS_WEBHOOK_ALLOWED_HOSTS"])
                .into_iter()
                .map(|h| h.to_ascii_lowercase())
                .collect(),
            webhook_secret: var(&["VLKR_WEBHOOK_SECRET", "VEKDOCS_WEBHOOK_SECRET"]),
            source_hosts: lista(&["VLKR_SOURCE_URL_ALLOWED_HOSTS", "VEKDOCS_SOURCE_URL_ALLOWED_HOSTS"])
                .into_iter()
                .map(|h| h.to_ascii_lowercase())
                .collect(),
            max_file_bytes: numero::<usize>(&["VLKR_MAX_FILE_MB"], 25) * 1024 * 1024,
            read_wait_secs: numero(&["VLKR_READ_WAIT_SECONDS"], 25),
            retention_days: numero(&["VLKR_RETENTION_DAYS", "VEKDOCS_RETENTION_DAYS"], 0),
            input_retention_days: numero(&["VLKR_INPUT_RETENTION_DAYS"], 0),
            concurrency: numero(&["VLKR_CONCURRENCY"], (cpus / 2).max(1)),
            task_lease_secs: numero(&["VLKR_TASK_LEASE_SECONDS"], 300),
            studio_dir: var(&["VLKR_STUDIO_DIR"]).map(PathBuf::from).or_else(studio_junto_al_binario),
        }
    }

    /// Para pruebas: todo cerrado, en una carpeta dada.
    pub fn para_pruebas(data_dir: PathBuf) -> Settings {
        Settings {
            listen: "127.0.0.1:0".into(),
            data_dir,
            api_keys: vec![],
            worker_tokens: vec![],
            webhook_hosts: BTreeSet::new(),
            webhook_secret: None,
            source_hosts: BTreeSet::new(),
            max_file_bytes: 10 * 1024 * 1024,
            read_wait_secs: 10,
            retention_days: 0,
            input_retention_days: 0,
            concurrency: 2,
            task_lease_secs: 60,
            studio_dir: None,
        }
    }
}

/// Comparación en tiempo constante: que medir cuánto tarda no revele la clave.
pub fn iguales(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// ¿El host de `url` está en la lista? Solo http/https y sin credenciales.
pub fn host_permitido(url: &str, permitidos: &BTreeSet<String>) -> Result<url::Url, String> {
    if permitidos.is_empty() {
        return Err("deshabilitado en este servidor (lista de hosts vacía)".into());
    }
    let u = url::Url::parse(url).map_err(|e| format!("URL inválida: {e}"))?;
    if u.scheme() != "https" && u.scheme() != "http" {
        return Err("solo http o https".into());
    }
    if !u.username().is_empty() || u.password().is_some() {
        return Err("la URL no puede llevar credenciales".into());
    }
    let host = u.host_str().unwrap_or("").to_ascii_lowercase();
    if permitidos.contains(&host) || permitidos.iter().any(|p| p.starts_with("*.") && host.ends_with(&p[1..])) {
        Ok(u)
    } else {
        Err(format!("el host {host} no está en la lista permitida"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts() {
        let p: BTreeSet<String> = ["lookaside.fbsbx.com".to_string(), "*.whatsapp.net".to_string()].into();
        assert!(host_permitido("https://lookaside.fbsbx.com/x", &p).is_ok());
        assert!(host_permitido("https://mmg.whatsapp.net/x", &p).is_ok());
        assert!(host_permitido("https://evil.com/x", &p).is_err());
        assert!(host_permitido("file:///etc/passwd", &p).is_err());
        assert!(host_permitido("https://u:p@lookaside.fbsbx.com/", &p).is_err());
        assert!(host_permitido("https://x.com", &BTreeSet::new()).is_err());
        assert!(iguales("abc", "abc") && !iguales("abc", "abd") && !iguales("a", "ab"));
    }
}

/// Sin `VLKR_STUDIO_DIR`, Studio se sirve desde la carpeta `studio/` junto al binario, si
/// existe con su `index.html`: así viene en los archivos de cada versión publicada.
fn studio_junto_al_binario() -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.join("studio");
    dir.join("index.html").is_file().then_some(dir)
}
