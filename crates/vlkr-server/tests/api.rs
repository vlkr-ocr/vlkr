//! Pruebas de la API de punta a punta, sin red: el router se llama en memoria.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;
use vlkr_backends::InfraConfig;
use vlkr_core::recipe::RecipeBook;
use vlkr_server::{api, armar_cascada, pool::Hub, App, Settings};

async fn app_con(settings: Settings, infra: &str, recetas: &str) -> (axum::Router, Arc<Hub>) {
    let hub = Hub::new(Duration::from_secs(30));
    let infra = InfraConfig::parsear(infra, true).unwrap();
    let rec = RecipeBook::parsear(recetas, true).unwrap();
    let c = Arc::new(armar_cascada(&infra, rec, &hub).unwrap());
    let app = App::new(settings, c, hub.clone()).await.unwrap();
    (api::router(app), hub)
}

const INFRA: &str = "backends:\n  digital: { kind: digital }\n  gpu: { kind: pool, pool: gpu, wait_seconds: 5 }\ntiers:\n  \"0\": [digital]\n  \"2\": [gpu]\n";
const RECETAS: &str = r#"
types:
  factura:
    fields:
      ruc: { labels: ["RUC"], validator: ruc_pa, required: true }
      total: { labels: ["Total"], normalize: monto, validator: monto, required: true }
"#;

async fn json_de(r: axum::response::Response) -> Value {
    let b = r.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&b).unwrap_or(Value::Null)
}

fn temp() -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("vlkr-test-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[tokio::test]
async fn lee_texto_y_extrae_campos() {
    let (r, _) = app_con(Settings::para_pruebas(temp()), INFRA, RECETAS).await;
    let resp = r
        .oneshot(
            Request::post("/v1/read?document_type=factura")
                .header("content-type", "text/plain")
                .body(Body::from("Factura 001\nRUC: 155612345-2-2015\nTotal: B/. 1,070.00\n"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let v = json_de(resp).await;
    assert_eq!(v["status"], "ok", "{v}");
    assert_eq!(v["fields"]["total"]["value"], "1070.00");
    assert_eq!(v["fields"]["ruc"]["valid"], true);
    assert_eq!(v["route"]["backend"], "digital");
    assert!(v["job_id"].as_str().is_some());
}

#[tokio::test]
async fn pide_clave_si_hay_claves() {
    let mut s = Settings::para_pruebas(temp());
    s.api_keys = vec!["secreta".into()];
    let (r, _) = app_con(s, INFRA, RECETAS).await;
    let sin = r.clone().oneshot(Request::get("/v1/jobs").body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(sin.status(), StatusCode::UNAUTHORIZED);
    let con = r
        .clone()
        .oneshot(Request::get("/v1/jobs").header("x-api-key", "secreta").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(con.status(), StatusCode::OK);
    let salud = r.oneshot(Request::get("/health").body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(salud.status(), StatusCode::OK);
}

#[tokio::test]
async fn source_url_y_callback_cerrados_por_defecto() {
    let (r, _) = app_con(Settings::para_pruebas(temp()), INFRA, RECETAS).await;
    let resp = r
        .clone()
        .oneshot(
            Request::post("/v1/jobs")
                .header("content-type", "application/json")
                .body(Body::from(json!({"source_url": "https://example.com/a.jpg"}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let resp = r
        .oneshot(
            Request::post("/v1/jobs?callback_url=https://example.com/hook")
                .header("content-type", "text/plain")
                .body(Body::from("hola"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn idempotencia() {
    let (r, _) = app_con(Settings::para_pruebas(temp()), INFRA, RECETAS).await;
    let pedir = || {
        Request::post("/v1/jobs")
            .header("content-type", "text/plain")
            .header("idempotency-key", "abc-1")
            .body(Body::from("RUC: 1-2-3"))
            .unwrap()
    };
    let a = json_de(r.clone().oneshot(pedir()).await.unwrap()).await;
    let b = json_de(r.oneshot(pedir()).await.unwrap()).await;
    assert_eq!(a["job_id"], b["job_id"]);
    assert_eq!(b["idempotent_replay"], true);
}

#[tokio::test]
async fn un_worker_resuelve_el_nivel_2() {
    // Un "PDF" sin texto digital: el nivel 0 dice needs_ocr y la cascada va al pool.
    let (r, hub) = app_con(Settings::para_pruebas(temp()), INFRA, RECETAS).await;
    let reg = json_de(
        r.clone()
            .oneshot(
                Request::post("/v1/workers/register")
                    .header("content-type", "application/json")
                    .body(Body::from(json!({"name": "w1", "pool": "gpu"}).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    let wid = reg["worker_id"].as_str().unwrap().to_string();

    // El worker atiende en segundo plano.
    let r2 = r.clone();
    let w = wid.clone();
    tokio::spawn(async move {
        loop {
            let resp = r2
                .clone()
                .oneshot(Request::get(format!("/v1/workers/{w}/next?wait=2")).body(Body::empty()).unwrap())
                .await
                .unwrap();
            if resp.status() != StatusCode::OK {
                continue;
            }
            let t = json_de(resp).await;
            let id = t["task_id"].as_str().unwrap();
            let salida = json!({"ok": {"text": "RUC: 155612345-2-2015\nTotal: 25.00", "pages": 1}});
            r2.clone()
                .oneshot(
                    Request::post(format!("/v1/workers/{w}/tasks/{id}"))
                        .header("content-type", "application/json")
                        .body(Body::from(salida.to_string()))
                        .unwrap(),
                )
                .await
                .unwrap();
            break;
        }
    });

    let pdf_vacio = b"%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]>>endobj\nxref\n0 4\n0000000000 65535 f \n0000000009 00000 n \n0000000052 00000 n \n0000000101 00000 n \ntrailer<</Size 4/Root 1 0 R>>\nstartxref\n164\n%%EOF\n".to_vec();
    let resp = r
        .oneshot(
            Request::post("/v1/read?document_type=factura")
                .header("content-type", "application/pdf")
                .body(Body::from(pdf_vacio))
                .unwrap(),
        )
        .await
        .unwrap();
    let v = json_de(resp).await;
    assert_eq!(v["route"]["backend"], "gpu", "{v}");
    assert_eq!(v["status"], "ok", "{v}");
    assert_eq!(v["cost"]["left_server"], true);
    assert_eq!(hub.estado_workers().await.len(), 1);
}

#[tokio::test]
async fn correcciones_se_exportan_como_gold() {
    let (r, _) = app_con(Settings::para_pruebas(temp()), INFRA, RECETAS).await;
    let v = json_de(
        r.clone()
            .oneshot(
                Request::post("/v1/read?document_type=factura")
                    .header("content-type", "text/plain")
                    .body(Body::from("RUC: 1-2-3\nTotal: 9.99"))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    let id = v["job_id"].as_str().unwrap();
    let c = r
        .clone()
        .oneshot(
            Request::post("/v1/corrections")
                .header("content-type", "application/json")
                .body(Body::from(json!({"job_id": id, "fields": {"total": "10.99"}, "gold": true}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(c.status(), StatusCode::OK);
    let e = r.oneshot(Request::get("/v1/corrections/export?gold=true").body(Body::empty()).unwrap()).await.unwrap();
    let t = String::from_utf8(e.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    let linea: Value = serde_json::from_str(t.lines().next().unwrap()).unwrap();
    let campos: BTreeMap<String, String> = serde_json::from_value(linea["fields"].clone()).unwrap();
    assert_eq!(campos["total"], "10.99");
    assert_eq!(campos["ruc"], "1-2-3");
}

#[tokio::test]
async fn estadisticas_analitica_y_entrenamiento() {
    let (r, _) = app_con(Settings::para_pruebas(temp()), INFRA, RECETAS).await;
    let v = json_de(
        r.clone()
            .oneshot(
                Request::post("/v1/read?document_type=factura")
                    .header("content-type", "text/plain")
                    .body(Body::from("RUC: 1-2-3"))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(v["status"], "review", "falta el total: {v}");
    let id = v["job_id"].as_str().unwrap();
    r.clone()
        .oneshot(
            Request::post("/v1/corrections")
                .header("content-type", "application/json")
                .body(Body::from(json!({"job_id": id, "fields": {"total": "5.00"}}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let s = json_de(r.clone().oneshot(Request::get("/v1/corrections/stats").body(Body::empty()).unwrap()).await.unwrap()).await;
    assert_eq!(s["total"], 1);
    assert_eq!(s["by_field"]["total"], 1);
    let a = json_de(r.clone().oneshot(Request::get("/v1/analytics/summary?days=1").body(Body::empty()).unwrap()).await.unwrap()).await;
    assert_eq!(a["total"], 1);
    assert_eq!(a["by_status"]["review"], 1);
    assert_eq!(a["by_tier"]["0"], 1);
    // Sin VLKR_TRAINING_COMMAND, entrenar es un 409 claro, no un fallo mudo.
    if std::env::var("VLKR_TRAINING_COMMAND").is_err() {
        let t = r.oneshot(Request::post("/v1/training/trigger").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(t.status(), StatusCode::CONFLICT);
    }
}

/// Un receptor de webhooks de verdad, en 127.0.0.1: devuelve su URL y los avisos que llegan
/// (firma, cuerpo).
async fn receptor() -> (String, tokio::sync::mpsc::UnboundedReceiver<(Option<String>, Value)>) {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let app = axum::Router::new().route(
        "/hook",
        axum::routing::post(move |h: axum::http::HeaderMap, cuerpo: axum::body::Bytes| {
            let tx = tx.clone();
            async move {
                let firma = h.get("x-vlkr-signature").and_then(|v| v.to_str().ok()).map(str::to_string);
                let _ = tx.send((firma, serde_json::from_slice(&cuerpo).unwrap_or(Value::Null)));
                StatusCode::OK
            }
        }),
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dir = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (format!("http://{dir}/hook"), rx)
}

fn firma_de(secreto: &str, cuerpo: &Value) -> String {
    use hmac::{Hmac, Mac};
    let mut mac = Hmac::<sha2::Sha256>::new_from_slice(secreto.as_bytes()).unwrap();
    mac.update(&serde_json::to_vec(cuerpo).unwrap());
    format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
}

async fn siguiente(rx: &mut tokio::sync::mpsc::UnboundedReceiver<(Option<String>, Value)>) -> (Option<String>, Value) {
    tokio::time::timeout(Duration::from_secs(10), rx.recv()).await.expect("no llegó el webhook").unwrap()
}

#[tokio::test]
async fn la_correccion_queda_en_el_trabajo_y_avisa_por_webhook() {
    let (url, mut rx) = receptor().await;
    let mut s = Settings::para_pruebas(temp());
    s.webhook_hosts = ["127.0.0.1".to_string()].into();
    s.webhook_secret = Some("s3creto".into());
    let (r, _) = app_con(s, INFRA, RECETAS).await;

    let md = json!({"source": "koe", "conversation_id": "c-1", "attempt": 1});
    let q = format!(
        "/v1/jobs?document_type=factura&callback_url={}&metadata={}",
        url::form_urlencoded::byte_serialize(url.as_bytes()).collect::<String>(),
        url::form_urlencoded::byte_serialize(md.to_string().as_bytes()).collect::<String>()
    );
    let v = json_de(
        r.clone()
            .oneshot(Request::post(q).header("content-type", "text/plain").body(Body::from("RUC: 1-2-3\nTotal: 9.99")).unwrap())
            .await
            .unwrap(),
    )
    .await;
    let id = v["job_id"].as_str().unwrap().to_string();

    // Al terminar: event=done, con la metadata tal cual y la firma correcta.
    let (firma, aviso) = siguiente(&mut rx).await;
    assert_eq!(aviso["event"], "done", "{aviso}");
    assert_eq!(aviso["job_id"], id.as_str());
    assert_eq!(aviso["metadata"], md);
    assert_eq!(aviso["reviewed"], false);
    assert_eq!(firma.as_deref(), Some(firma_de("s3creto", &aviso).as_str()));

    // Dos correcciones: la segunda pisa solo lo que trae.
    for cuerpo in [json!({"job_id": id, "fields": {"total": "10.99", "ruc": "8-1-2"}}), json!({"job_id": id, "fields": {"total": "11.50"}, "gold": true, "reviewer": "ana"})] {
        let c = r
            .clone()
            .oneshot(Request::post("/v1/corrections").header("content-type", "application/json").body(Body::from(cuerpo.to_string())).unwrap())
            .await
            .unwrap();
        assert_eq!(c.status(), StatusCode::OK);
        let (_, aviso) = siguiente(&mut rx).await;
        assert_eq!(aviso["event"], "corrected", "{aviso}");
        assert_eq!(aviso["reviewed"], true);
        assert_eq!(aviso["metadata"]["source"], "koe");
    }

    let j = json_de(r.clone().oneshot(Request::get(format!("/v1/jobs/{id}")).body(Body::empty()).unwrap()).await.unwrap()).await;
    assert_eq!(j["fields_final"]["total"], "11.50", "{j}");
    assert_eq!(j["fields_final"]["ruc"], "8-1-2");
    assert_eq!(j["result"]["fields"]["total"]["value"], "9.99", "el resultado original no se toca");
    assert_eq!(j["review"]["corrections"], 2);
    assert_eq!(j["review"]["gold"], true);
    assert_eq!(j["review"]["reviewer"], "ana");
    assert_eq!(j["reviewed"], true);
    assert_eq!(j["metadata"]["conversation_id"], "c-1");

    // El set gold sigue saliendo del registro de correcciones.
    let e = r.oneshot(Request::get("/v1/corrections/export?gold=true").body(Body::empty()).unwrap()).await.unwrap();
    let t = String::from_utf8(e.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    assert_eq!(t.lines().count(), 1, "{t}");
}

#[tokio::test]
async fn metadata_solo_plana_y_pequena() {
    let (r, _) = app_con(Settings::para_pruebas(temp()), INFRA, RECETAS).await;
    let enviar = |md: Value| {
        let r = r.clone();
        async move {
            r.oneshot(
                Request::post("/v1/read")
                    .header("content-type", "application/json")
                    .body(Body::from(json!({"source_url": null, "metadata": md}).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap()
        }
    };
    for mala in [json!({"a": {"b": 1}}), json!({"a": [1]}), json!(["x"]), json!({"mal clave": 1}), json!({"x": "y".repeat(300)})] {
        let resp = enviar(mala.clone()).await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{mala}");
        let v = json_de(resp).await;
        assert!(v.to_string().contains("metadata"), "{v}");
    }
    // Plana y válida: pasa la validación y el error es otro (falta el archivo).
    let v = json_de(enviar(json!({"source": "koe", "n": 2, "ok": true})).await).await;
    assert!(!v.to_string().contains("metadata"), "{v}");
}

#[tokio::test]
async fn la_retencion_de_originales_borra_solo_el_archivo() {
    let dir = temp();
    let hub = Hub::new(Duration::from_secs(30));
    let infra = InfraConfig::parsear(INFRA, true).unwrap();
    let rec = RecipeBook::parsear(RECETAS, true).unwrap();
    let c = Arc::new(armar_cascada(&infra, rec, &hub).unwrap());
    let app = App::new(Settings::para_pruebas(dir.clone()), c, hub).await.unwrap();
    let r = api::router(app.clone());

    let leer = |cuerpo: &'static str| {
        Request::post("/v1/read?document_type=factura").header("content-type", "text/plain").body(Body::from(cuerpo)).unwrap()
    };
    let viejo = json_de(r.clone().oneshot(leer("Factura 001\nRUC: 155612345-2-2015\nTotal: B/. 1,070.00\n")).await.unwrap()).await;
    let nuevo = json_de(r.clone().oneshot(leer("Factura 002\nRUC: 155612345-2-2015\nTotal: B/. 20.00\n")).await.unwrap()).await;
    let (viejo, nuevo) = (viejo["job_id"].as_str().unwrap().to_string(), nuevo["job_id"].as_str().unwrap().to_string());

    // El primero terminó hace 31 días.
    let mut j = app.store.obtener(&viejo).await.unwrap();
    j.updated_at -= 31 * 86_400;
    app.store.guardar(&j).await.unwrap();

    assert_eq!(app.store.purgar_entradas(0).await, 0, "0 = no borra");
    assert_eq!(app.store.purgar_entradas(30).await, 1);
    assert_eq!(app.store.purgar_entradas(30).await, 0, "una vez");

    let entrada = |id: &str| Request::get(format!("/v1/jobs/{id}/input")).body(Body::empty()).unwrap();
    let resp = r.clone().oneshot(entrada(&viejo)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::GONE);
    assert_eq!(json_de(resp).await["code"], "VLKR_E_INPUT_DELETED");
    assert_eq!(r.clone().oneshot(entrada(&nuevo)).await.unwrap().status(), StatusCode::OK);
    assert!(!dir.join("inputs").join(&viejo).exists());

    // El trabajo y su resultado siguen: Kitsuden los sigue leyendo.
    let v = json_de(r.clone().oneshot(Request::get(format!("/v1/jobs/{viejo}")).body(Body::empty()).unwrap()).await.unwrap()).await;
    assert_eq!(v["state"], "done", "{v}");
    assert_eq!(v["result"]["fields"]["total"]["value"], "1070.00");
    assert!(v["input_deleted_at"].as_u64().is_some());
}

#[tokio::test]
async fn el_trabajo_trae_su_secreto_y_su_plazo() {
    let (url, mut rx) = receptor().await;
    let dir = temp();
    let mut s = Settings::para_pruebas(dir.clone());
    s.webhook_hosts = ["127.0.0.1".to_string()].into();
    s.webhook_secret = Some("el-del-servidor".into());
    let hub = Hub::new(Duration::from_secs(30));
    let infra = InfraConfig::parsear(INFRA, true).unwrap();
    let rec = RecipeBook::parsear(RECETAS, true).unwrap();
    let c = Arc::new(armar_cascada(&infra, rec, &hub).unwrap());
    let app = App::new(s, c, hub).await.unwrap();
    let r = api::router(app.clone());

    let q = format!(
        "/v1/jobs?document_type=factura&input_retention_days=30&callback_url={}",
        url::form_urlencoded::byte_serialize(url.as_bytes()).collect::<String>()
    );
    let enviar = |secreto: &'static str| {
        Request::post(q.clone()).header("content-type", "text/plain").header("x-vlkr-callback-secret", secreto).body(Body::from("RUC: 1-2-3
Total: 9.99")).unwrap()
    };
    assert_eq!(r.clone().oneshot(enviar("corto")).await.unwrap().status(), StatusCode::BAD_REQUEST);
    let v = json_de(r.clone().oneshot(enviar("secreto-de-este-trabajo-1234")).await.unwrap()).await;
    let id = v["job_id"].as_str().unwrap().to_string();

    // Firmado con el secreto del trabajo, no con el del servidor.
    let (firma, aviso) = siguiente(&mut rx).await;
    assert_eq!(firma.as_deref(), Some(firma_de("secreto-de-este-trabajo-1234", &aviso).as_str()));
    assert!(!aviso.to_string().contains("secreto-de-este"));

    // El secreto nunca sale en una respuesta.
    let j = r.clone().oneshot(Request::get(format!("/v1/jobs/{id}")).body(Body::empty()).unwrap()).await.unwrap();
    let t = String::from_utf8(j.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    assert!(!t.contains("secreto-de-este"), "{t}");
    let l = r.clone().oneshot(Request::get("/v1/jobs").body(Body::empty()).unwrap()).await.unwrap();
    let t = String::from_utf8(l.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    assert!(!t.contains("secreto-de-este"), "{t}");

    // Sin VLKR_INPUT_RETENTION_DAYS (0), el plazo del trabajo basta.
    let mut job = app.store.obtener(&id).await.unwrap();
    assert_eq!(job.input_retention_days, Some(30));
    job.updated_at -= 29 * 86_400;
    app.store.guardar(&job).await.unwrap();
    assert_eq!(app.store.purgar_entradas(0).await, 0, "aún no");
    job.updated_at -= 2 * 86_400;
    app.store.guardar(&job).await.unwrap();
    assert_eq!(app.store.purgar_entradas(0).await, 1);

    let mala = Request::post("/v1/jobs?input_retention_days=0").header("content-type", "text/plain").body(Body::from("x")).unwrap();
    assert_eq!(r.oneshot(mala).await.unwrap().status(), StatusCode::BAD_REQUEST);
}
