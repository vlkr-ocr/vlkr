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
