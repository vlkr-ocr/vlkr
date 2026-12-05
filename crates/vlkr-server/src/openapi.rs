//! El contrato HTTP, en OpenAPI 3.1. De aquí salen los clientes y las
//! operaciones del kon de Kitsuden.

use serde_json::{json, Value};

pub fn documento() -> Value {
    let formulario = json!({
        "type": "object",
        "properties": {
            "file": {"type": "string", "format": "binary", "description": "El documento. O manda `source_url`."},
            "source_url": {"type": "string", "description": "URL a descargar una sola vez (hosts en VLKR_SOURCE_URL_ALLOWED_HOSTS)."},
            "document_type": {"type": "string", "description": "Tipo de documento de la receta (cedula, factura…)."},
            "route": {"type": "string", "enum": ["cascade", "cpu-only", "direct-gpu", "cpu-then-api", "api-only"]},
            "min_confidence": {"type": "number"},
            "language": {"type": "string", "example": "spa+eng"},
            "max_pages": {"type": "integer"},
            "callback_url": {"type": "string", "description": "Webhook al terminar y al corregir (hosts en VLKR_WEBHOOK_ALLOWED_HOSTS). Cuerpo: event (done|corrected), job_id, state, status, needs_review, reviewed, document_type, metadata, result_url; firma x-vlkr-signature con el secreto del trabajo (cabecera de la petición `x-vlkr-callback-secret`, 16-256 caracteres) o, sin él, con VLKR_WEBHOOK_SECRET."},
            "input_retention_days": {"type": "integer", "minimum": 1, "maximum": 3650, "description": "Días que se guarda el original una vez terminado el trabajo; el trabajo y su resultado siguen. Pisa VLKR_INPUT_RETENTION_DAYS."},
            "metadata": {"type": "string", "description": "Objeto JSON plano (máx. 16 claves, 2 KB; valores texto ≤256, número, booleano o null) que vlkr guarda y devuelve en el trabajo y en el webhook sin leerlo."}
        }
    });
    let resultado = json!({"$ref": "#/components/schemas/ReadResult"});
    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "vlkr",
            "version": env!("CARGO_PKG_VERSION"),
            "description": "Lectura de documentos en CPU primero, con cascada, validadores y workers por pools."
        },
        "components": {
            "securitySchemes": {
                "apiKey": {"type": "apiKey", "in": "header", "name": "x-api-key"},
                "bearer": {"type": "http", "scheme": "bearer"}
            },
            "schemas": {
                "ReadResult": {
                    "type": "object",
                    "properties": {
                        "job_id": {"type": "string"},
                        "status": {"type": "string", "enum": ["ok", "review", "unreadable"]},
                        "document_type": {"type": ["string", "null"]},
                        "fields": {"type": "object", "additionalProperties": {"type": "object", "properties": {
                            "value": {"type": "string"}, "confidence": {"type": "number"}, "valid": {"type": "boolean"},
                            "bbox": {"type": "array", "items": {"type": "number"}}, "page": {"type": "integer"}
                        }}},
                        "text": {"type": "string"},
                        "markdown": {"type": "string"},
                        "words": {"type": "array"},
                        "needs_review": {"type": "boolean"},
                        "review_reasons": {"type": "array", "items": {"type": "string"}},
                        "route": {"type": "object"},
                        "cost": {"type": "object"},
                        "timing_ms": {"type": "integer"}
                    }
                }
            }
        },
        "security": [{"apiKey": []}, {"bearer": []}],
        "paths": {
            "/v1/read": {"post": {
                "summary": "Leer un documento (síncrono con espera acotada)",
                "description": "Devuelve el resultado si termina dentro de VLKR_READ_WAIT_SECONDS; si no, 202 con job_id y sigue en segundo plano. Acepta multipart, cuerpo crudo (opciones en la query) o JSON con source_url.",
                "parameters": [{"name": "Idempotency-Key", "in": "header", "schema": {"type": "string"}}],
                "requestBody": {"content": {"multipart/form-data": {"schema": formulario}}},
                "responses": {"200": {"description": "Leído", "content": {"application/json": {"schema": resultado}}}, "202": {"description": "Sigue en segundo plano"}}
            }},
            "/v1/jobs": {
                "post": {"summary": "Encolar un documento", "requestBody": {"content": {"multipart/form-data": {"schema": formulario}}}, "responses": {"202": {"description": "Encolado"}}},
                "get": {"summary": "Listar trabajos recientes", "parameters": [{"name": "limit", "in": "query", "schema": {"type": "integer"}}], "responses": {"200": {"description": "Lista"}}}
            },
            "/v1/jobs/{id}": {"get": {"summary": "Estado y resultado de un trabajo", "description": "Incluye `review` (las correcciones humanas acumuladas), `fields_final` (los campos leídos con las correcciones encima), `metadata` e `input_deleted_at` (cuándo se borró el original por retención, o null).", "responses": {"200": {"description": "Trabajo"}, "404": {"description": "No existe"}}}},
            "/v1/jobs/{id}/llm": {"get": {"summary": "Paquete listo para un LLM", "responses": {"200": {"description": "Paquete"}, "409": {"description": "Aún no termina"}}}},
            "/v1/jobs/{id}/input": {"get": {"summary": "Documento original", "responses": {"200": {"description": "Bytes"}, "410": {"description": "Borrado por retención (input_retention_days del trabajo o VLKR_INPUT_RETENTION_DAYS); el trabajo y su resultado siguen"}}}},
            "/v1/events": {"get": {"summary": "Flujo SSE de cambios de estado", "responses": {"200": {"description": "text/event-stream"}}}},
            "/v1/corrections": {"post": {
                "summary": "Guardar correcciones humanas",
                "description": "Se suman al trabajo (cada una pisa los campos que trae) y al registro de entrenamiento. Avisa por el webhook del trabajo con event=corrected.",
                "requestBody": {"content": {"application/json": {"schema": {"type": "object", "required": ["job_id"], "properties": {
                    "job_id": {"type": "string"},
                    "fields": {"type": "object", "additionalProperties": {"type": "string"}},
                    "text": {"type": "string"},
                    "reviewer": {"type": "string"},
                    "gold": {"type": "boolean"}
                }}}}},
                "responses": {"200": {"description": "Guardado; devuelve fields_final"}}
            }},
            "/v1/corrections/export": {"get": {"summary": "Correcciones como set gold (JSONL)", "parameters": [{"name": "gold", "in": "query", "schema": {"type": "boolean"}}], "responses": {"200": {"description": "application/x-ndjson"}}}},
            "/v1/corrections/stats": {"get": {"summary": "Cuántas correcciones hay, por campo, y si alcanzan para entrenar", "responses": {"200": {"description": "Estadísticas"}}}},
            "/v1/training/trigger": {"post": {"summary": "Lanzar VLKR_TRAINING_COMMAND con el dataset de correcciones", "responses": {"202": {"description": "Entrenamiento en curso"}, "409": {"description": "Sin comando o sin datos"}}}},
            "/v1/training/jobs": {"get": {"summary": "Historial de entrenamientos", "responses": {"200": {"description": "Lista"}}}},
            "/v1/analytics/summary": {"get": {"summary": "Analítica por estado, nivel, backend y tipo", "parameters": [{"name": "days", "in": "query", "schema": {"type": "integer"}}], "responses": {"200": {"description": "Resumen"}}}},
            "/v1/schemas": {"get": {"summary": "Campos esperados por tipo de documento (de las recetas)", "responses": {"200": {"description": "Esquemas"}}}},
            "/v1/schemas/{tipo}": {"get": {"summary": "Campos de un tipo", "responses": {"200": {"description": "Esquema"}}}},
            "/v1/models": {"get": {"summary": "Backends por nivel y sus capacidades", "responses": {"200": {"description": "Niveles"}}}},
            "/v1/pools": {"get": {"summary": "Workers conectados y tareas pendientes", "responses": {"200": {"description": "Pools"}}}},
            "/v1/workers/register": {"post": {"summary": "Registrar un worker (clave de worker)", "responses": {"200": {"description": "worker_id"}}}},
            "/v1/workers/{id}/heartbeat": {"post": {"summary": "Latido de un worker", "responses": {"200": {"description": "ok"}, "410": {"description": "Worker desconocido"}}}},
            "/v1/workers/{id}/next": {"get": {"summary": "Pedir trabajo (petición larga)", "parameters": [{"name": "wait", "in": "query", "schema": {"type": "integer"}}], "responses": {"200": {"description": "Tarea"}, "204": {"description": "Nada que hacer"}}}},
            "/v1/workers/{id}/tasks/{task}": {"post": {"summary": "Entregar el resultado de una tarea", "responses": {"200": {"description": "ok"}, "409": {"description": "La tarea ya no es de este worker"}}}},
            "/ocr": {"post": {"summary": "Contrato de servidor OCR (LiteParse); ?format=text responde {text} para kon-ingesta", "responses": {"200": {"description": "results"}}}},
            "/metrics": {"get": {"summary": "Métricas en formato Prometheus", "responses": {"200": {"description": "text/plain"}}}},
            "/health": {"get": {"summary": "Salud (sin autenticación)", "security": [], "responses": {"200": {"description": "ok"}}}},
            "/openapi.json": {"get": {"summary": "Este documento (sin autenticación)", "security": [], "responses": {"200": {"description": "OpenAPI"}}}}
        }
    })
}
