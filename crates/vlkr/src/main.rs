//! `vlkr`: un binario, varios roles.
//!
//! ```text
//! vlkr serve                         API, cascada y cola (el VPS)
//! vlkr worker --server URL --pool gpu   worker que pide trabajo (el pod con GPU)
//! vlkr run documento.pdf             leer una vez, sin servidor
//! vlkr eval run --dataset gold.jsonl medir contra un set gold y aplicar el gate
//! vlkr doctor                        qué backends están listos en esta máquina
//! ```

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use clap::{Args, Parser, Subcommand};
use sha2::Digest;
use vlkr_backends::{InfraConfig, Perfil};
use vlkr_core::cascade::{Cascade, Document, Overrides};
use vlkr_core::recipe::{RecipeBook, Route};
use vlkr_eval::{metrics, Normalization, PromotionCriteria};

#[derive(Parser)]
#[command(name = "vlkr", version, about = "Lectura de documentos en CPU primero, con cascada y workers opcionales")]
struct Cli {
    /// Configuración de infraestructura (backends y niveles). Por defecto
    /// `VLKR_CONFIG`; sin ella, la del perfil (`--profile`).
    #[arg(long, global = true, env = "VLKR_CONFIG")]
    config: Option<PathBuf>,
    /// Perfil cuando no hay `--config`: `light` (todo en CPU: texto digital, PP-OCRv6 si el
    /// binario lo trae, Tesseract y las APIs con clave) o `heavy` (lo mismo más un nivel 2 en
    /// GPU: `VLKR_GPU_MODELS` y los workers de `VLKR_GPU_POOL`).
    #[arg(long, global = true, env = "VLKR_PROFILE", default_value = "light")]
    profile: String,
    /// Recetas de comportamiento por tipo de documento.
    #[arg(long, global = true, env = "VLKR_RECIPES_FILE")]
    recipes: Option<PathBuf>,
    /// Registros en JSON (para producción).
    #[arg(long, global = true, env = "VLKR_LOG_JSON")]
    log_json: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Servidor HTTP: API, cascada, cola y plano de control de los workers.
    Serve,
    /// Worker: se conecta a un `vlkr serve` y ejecuta tareas de un pool.
    Worker(WorkerArgs),
    /// Leer un documento una vez y escribir el resultado en JSON.
    Run(RunArgs),
    /// Evaluación contra un set gold.
    Eval {
        #[command(subcommand)]
        cmd: EvalCmd,
    },
    /// Comprobar qué backends funcionan en esta máquina.
    Doctor {
        /// Además, descargar y cargar los modelos (PP-OCRv6) ahora, para que la primera
        /// lectura no espere. Útil al instalar o al construir una imagen.
        #[arg(long)]
        prepare: bool,
    },
}

#[derive(Args)]
struct WorkerArgs {
    /// URL del servidor, p. ej. https://vlkr.midominio.com
    #[arg(long, env = "VLKR_SERVER")]
    server: String,
    #[arg(long, env = "VLKR_POOL", default_value = "gpu")]
    pool: String,
    /// Clave de worker (VLKR_WORKER_TOKENS en el servidor).
    #[arg(long, env = "VLKR_WORKER_TOKEN")]
    token: Option<String>,
    #[arg(long, env = "VLKR_WORKER_NAME")]
    name: Option<String>,
    /// Descripción del dispositivo para el panel (`cuda:0`, `cpu`).
    #[arg(long, env = "VLKR_DEVICE")]
    device: Option<String>,
    /// Backends de su configuración a usar, en orden. Por defecto todos los de
    /// sus niveles, del más alto al más bajo, sin `digital`.
    #[arg(long, value_delimiter = ',')]
    backends: Vec<String>,
}

#[derive(Args)]
struct RunArgs {
    archivo: PathBuf,
    #[arg(long = "type")]
    document_type: Option<String>,
    #[arg(long)]
    route: Option<String>,
    #[arg(long)]
    language: Option<String>,
    #[arg(long)]
    max_pages: Option<u32>,
    #[arg(long)]
    min_confidence: Option<f64>,
    /// Formato de salida: json (resultado completo), text o markdown.
    #[arg(long, default_value = "json")]
    format: String,
}

#[derive(Subcommand)]
enum EvalCmd {
    /// Medir sobre un set gold y, con --baseline, decidir si se promueve.
    Run {
        #[arg(long)]
        dataset: PathBuf,
        #[arg(long, default_value = "candidato")]
        label: String,
        #[arg(long)]
        out: Option<PathBuf>,
        #[arg(long)]
        baseline: Option<PathBuf>,
        #[arg(long, default_value_t = 0.0)]
        numeric_tolerance: f64,
        #[arg(long)]
        strip_accents: bool,
        #[arg(long)]
        strip_punctuation: bool,
        #[arg(long)]
        markdown: bool,
        #[command(flatten)]
        criterios: Criterios,
    },
    /// Comparar dos reportes ya generados.
    Compare {
        #[arg(long)]
        baseline: PathBuf,
        #[arg(long)]
        candidate: PathBuf,
        #[command(flatten)]
        criterios: Criterios,
    },
}

#[derive(Args)]
struct Criterios {
    #[arg(long, default_value_t = 20)]
    min_documents: usize,
    #[arg(long, default_value_t = 0.005)]
    max_cer_regression: f64,
    #[arg(long, default_value_t = 0.01)]
    max_f1_regression: f64,
    #[arg(long, default_value_t = 0.05)]
    max_failure_rate: f64,
    #[arg(long)]
    require_improvement: bool,
}

impl Criterios {
    fn criterios(&self) -> PromotionCriteria {
        PromotionCriteria {
            min_documents: self.min_documents,
            max_cer_regression: self.max_cer_regression,
            max_f1_regression: self.max_f1_regression,
            max_failure_rate: self.max_failure_rate,
            require_improvement: self.require_improvement,
            ..Default::default()
        }
    }
}

fn perfil(cli: &Cli) -> anyhow::Result<Perfil> {
    Perfil::desde(&cli.profile).with_context(|| format!("perfil {:?}: usa light o heavy", cli.profile))
}

fn infra(cli: &Cli) -> anyhow::Result<InfraConfig> {
    match &cli.config {
        Some(p) => InfraConfig::cargar(p).with_context(|| format!("configuración {}", p.display())),
        None => InfraConfig::perfil(perfil(cli)?).with_context(|| format!("perfil {}", cli.profile)),
    }
}

fn recetas(cli: &Cli) -> anyhow::Result<RecipeBook> {
    match &cli.recipes {
        Some(p) => RecipeBook::cargar(p).with_context(|| format!("recetas {}", p.display())),
        None => Ok(RecipeBook::desde_entorno()?),
    }
}

fn cascada_local(cli: &Cli) -> anyhow::Result<Cascade> {
    let hub = vlkr_server::pool::Hub::new(Duration::from_secs(300));
    vlkr_server::armar_cascada(&infra(cli)?, recetas(cli)?, &hub)
}

fn documento(ruta: &Path, tipo: Option<String>) -> anyhow::Result<Document> {
    let bytes = std::fs::read(ruta).with_context(|| format!("no se pudo leer {}", ruta.display()))?;
    let mime = vlkr_core::mime::detect(&bytes).to_string();
    let calidad = if mime.starts_with("image/") { vlkr_backends::imagen::medir(&bytes) } else { None };
    Ok(Document {
        sha256: hex::encode(sha2::Sha256::digest(&bytes)),
        bytes: Arc::new(bytes),
        mime: Some(mime),
        filename: ruta.file_name().map(|n| n.to_string_lossy().to_string()),
        document_type: tipo,
        image_quality: calidad,
    })
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    // ONNX Runtime (`ort`) registra en INFO cada reserva de memoria: por defecto, solo sus avisos.
    let filtro = tracing_subscriber::EnvFilter::try_from_env("VLKR_LOG").unwrap_or_else(|_| "info,ort=warn".into());
    if cli.log_json {
        tracing_subscriber::fmt().json().with_env_filter(filtro).with_writer(std::io::stderr).init();
    } else {
        let color = std::io::IsTerminal::is_terminal(&std::io::stderr());
        tracing_subscriber::fmt().with_env_filter(filtro).with_ansi(color).with_writer(std::io::stderr).init();
    }

    match &cli.cmd {
        Cmd::Serve => {
            let s = vlkr_server::Settings::desde_entorno();
            vlkr_server::servir(s, infra(&cli)?, recetas(&cli)?).await
        }
        Cmd::Worker(a) => {
            let cfg = infra(&cli)?;
            let construidos = cfg.construir(&BTreeMap::new())?;
            let mut lista: Vec<vlkr_core::backend::SharedBackend> = Vec::new();
            if a.backends.is_empty() {
                for (_, bs) in construidos.iter().rev() {
                    for b in bs {
                        if b.name() != "digital" && !lista.iter().any(|x| x.name() == b.name()) {
                            lista.push(b.clone());
                        }
                    }
                }
            } else {
                for n in &a.backends {
                    let b = construidos
                        .values()
                        .flatten()
                        .find(|b| b.name() == n)
                        .with_context(|| format!("el backend {n} no está en los niveles de la configuración"))?;
                    lista.push(b.clone());
                }
            }
            let nombre = a.name.clone().unwrap_or_else(|| {
                std::env::var("HOSTNAME").or_else(|_| std::env::var("COMPUTERNAME")).unwrap_or_else(|_| "worker".into())
            });
            vlkr_server::worker::correr(vlkr_server::worker::WorkerConfig {
                server: a.server.clone(),
                pool: a.pool.clone(),
                token: a.token.clone(),
                name: nombre,
                device: a.device.clone(),
                backends: lista,
            })
            .await
        }
        Cmd::Run(a) => {
            let c = cascada_local(&cli)?;
            let ov = Overrides {
                route: match &a.route {
                    Some(r) => Some(Route::desde(r).context("route: cascade, cpu-only, direct-gpu, cpu-then-api o api-only")?),
                    None => None,
                },
                min_confidence: a.min_confidence,
                language: a.language.clone(),
                max_pages: a.max_pages,
            };
            let r = c.read(documento(&a.archivo, a.document_type.clone())?, ov).await;
            match a.format.as_str() {
                "text" => println!("{}", r.text),
                "markdown" => println!("{}", r.markdown.clone().unwrap_or_else(|| r.text.clone())),
                _ => println!("{}", serde_json::to_string_pretty(&r)?),
            }
            // Código de salida útil en scripts: 0 ok, 2 revisión, 3 ilegible.
            std::process::exit(match r.status {
                vlkr_core::Status::Ok => 0,
                vlkr_core::Status::Review => 2,
                vlkr_core::Status::Unreadable => 3,
            });
        }
        Cmd::Eval { cmd } => eval(&cli, cmd).await,
        Cmd::Doctor { prepare } => doctor(&cli, *prepare).await,
    }
}

async fn eval(cli: &Cli, cmd: &EvalCmd) -> anyhow::Result<()> {
    match cmd {
        EvalCmd::Compare { baseline, candidate, criterios } => {
            let b = vlkr_eval::EvaluationReport::load(baseline).map_err(anyhow::Error::msg)?;
            let c = vlkr_eval::EvaluationReport::load(candidate).map_err(anyhow::Error::msg)?;
            let d = vlkr_eval::decide(&c, Some(&b), &criterios.criterios());
            println!("{}", d.to_markdown());
            std::process::exit(if d.promote { 0 } else { 1 });
        }
        EvalCmd::Run { dataset, label, out, baseline, numeric_tolerance, strip_accents, strip_punctuation, markdown, criterios } => {
            let docs = vlkr_eval::load_dataset(dataset, None)?;
            let faltan = vlkr_eval::missing_files(&docs);
            if !faltan.is_empty() {
                anyhow::bail!("faltan {} archivos del set, p. ej. {}", faltan.len(), faltan[0].display());
            }
            let n = Normalization { lowercase: true, strip_accents: *strip_accents, strip_punctuation: *strip_punctuation };
            let c = cascada_local(cli)?;
            let mut rep = vlkr_eval::EvaluationReport {
                label: label.clone(),
                normalization: n.as_map(),
                numeric_tolerance: *numeric_tolerance,
                ..Default::default()
            };
            rep.metadata.insert("engine".into(), serde_json::json!(format!("vlkr {}", env!("CARGO_PKG_VERSION"))));
            let mut comparaciones = Vec::new();
            for (i, g) in docs.iter().enumerate() {
                eprintln!("[{}/{}] {}", i + 1, docs.len(), g.file_label);
                let mut dr = vlkr_eval::DocumentResult {
                    file: g.file_label.clone(),
                    document_type: g.document_type.clone(),
                    ..Default::default()
                };
                match documento(&g.file, g.document_type.clone()) {
                    Err(e) => dr.error = Some(e.to_string()),
                    Ok(d) => {
                        let r = c.read(d, Overrides::default()).await;
                        dr.processing_time_ms = r.timing_ms;
                        dr.engine = Some(r.route.backend.clone());
                        dr.confidence = r.confidence.map(|x| x as f64);
                        if r.status == vlkr_core::Status::Unreadable && r.text.is_empty() {
                            dr.error = Some(r.review_reasons.join("; "));
                        } else {
                            if let Some(t) = &g.text {
                                dr.cer = Some(metrics::character_error_rate(t, &r.text, n));
                                dr.wer = Some(metrics::word_error_rate(t, &r.text, n));
                            }
                            if g.has_field_reference() {
                                let pred: BTreeMap<String, String> =
                                    r.fields.iter().map(|(k, v)| (k.clone(), v.value.clone())).collect();
                                let gold: BTreeMap<String, String> = g.fields.clone();
                                let comp = metrics::compare_fields(&gold, &pred, *numeric_tolerance, n);
                                dr.field_score = comp.total();
                                dr.mismatches = comp.mismatches.clone();
                                comparaciones.push(comp);
                            }
                        }
                    }
                }
                rep.documents.push(dr);
            }
            for comp in &comparaciones {
                for (k, s) in &comp.per_field {
                    let e = rep.field_breakdown.entry(k.clone()).or_default();
                    *e = e.add(*s);
                }
            }
            rep.field_total = rep.field_breakdown.values().fold(Default::default(), |a: vlkr_eval::FieldScore, b| a.add(*b));
            if let Some(o) = out {
                rep.save(o)?;
                eprintln!("reporte: {}", o.display());
            }
            if *markdown {
                println!("{}", rep.to_markdown());
            }
            if let Some(b) = baseline {
                let base = vlkr_eval::EvaluationReport::load(b).map_err(anyhow::Error::msg)?;
                let d = vlkr_eval::decide(&rep, Some(&base), &criterios.criterios());
                println!("{}", d.to_markdown());
                std::process::exit(if d.promote { 0 } else { 1 });
            }
            Ok(())
        }
    }
}

async fn doctor(cli: &Cli, prepare: bool) -> anyhow::Result<()> {
    let probar = |bin: String, arg: &'static str| async move {
        match tokio::process::Command::new(&bin).arg(arg).output().await {
            Ok(o) => {
                let t = String::from_utf8_lossy(if o.stdout.is_empty() { &o.stderr } else { &o.stdout }).to_string();
                format!("ok ({})", t.lines().next().unwrap_or("").trim())
            }
            Err(e) => format!("NO ENCONTRADO ({bin}): {e}"),
        }
    };
    println!("vlkr {}", env!("CARGO_PKG_VERSION"));
    println!("tesseract: {}", probar(std::env::var("VLKR_TESSERACT").unwrap_or_else(|_| "tesseract".into()), "--version").await);
    println!("pdftoppm:  {}", probar(vlkr_backends::raster::binario(), "-v").await);
    println!(
        "oar-ocr:   {}",
        match (vlkr_backends::oar::DISPONIBLE, cfg!(feature = "oar-cuda")) {
            (true, true) => "sí (PP-OCRv6, CPU y CUDA)",
            (true, false) => "sí (PP-OCRv6 en CPU)",
            _ => "no (compila con --features oar)",
        }
    );
    match &cli.config {
        Some(p) => println!("configuración: {}", p.display()),
        None => println!("perfil: {}", perfil(cli)?.nombre()),
    }
    let cfg = infra(cli)?;
    let r = recetas(cli)?;
    println!("\nniveles:");
    for (n, lista) in &cfg.tiers {
        println!("  {n}: {}", lista.join(", "));
    }
    println!("\nrecetas: {} tipos ({})", r.tipos().len(), r.tipos().join(", "));
    for (n, s) in &cfg.backends {
        let falta = match s {
            vlkr_backends::BackendSpec::Anthropic { api_key_env, .. } | vlkr_backends::BackendSpec::GoogleVision { api_key_env } => {
                std::env::var(api_key_env).is_err().then(|| format!("falta {api_key_env}"))
            }
            vlkr_backends::BackendSpec::Openai { api_key_env: Some(e), .. } => std::env::var(e).is_err().then(|| format!("falta {e}")),
            vlkr_backends::BackendSpec::Oar { .. } => (!vlkr_backends::oar::DISPONIBLE)
                .then(|| "este binario no trae oar-ocr: la cascada lo salta (compila con --features oar)".to_string()),
            _ => None,
        };
        if let Some(f) = falta {
            println!("  aviso: {n}: {f}");
        }
    }
    if prepare {
        println!("
preparando modelos:");
        let (mut fallos, mut listos) = (0, 0);
        let mut vistos = std::collections::BTreeSet::new();
        for b in cfg.construir(&BTreeMap::new())?.values().flatten() {
            if !vistos.insert(b.name().to_string()) {
                continue;
            }
            let t = std::time::Instant::now();
            match b.warm_up().await {
                Ok(true) => {
                    listos += 1;
                    println!("  {}: listo ({:.1} s)", b.name(), t.elapsed().as_secs_f32());
                }
                Ok(false) => {}
                Err(e) => {
                    fallos += 1;
                    println!("  {}: ERROR: {e}", b.name());
                }
            }
        }
        if listos + fallos == 0 {
            println!("  nada que preparar: ningún backend de esta configuración carga modelos");
        }
        if fallos > 0 {
            anyhow::bail!("{fallos} backend(s) no se pudieron preparar");
        }
    }
    Ok(())
}
