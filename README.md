<div align="center">

# ⚔️ Valkyr · `vlkr`

**Lee cédulas, facturas y comprobantes en un VPS sin GPU.<br>Valida lo que lee. Escala a un modelo caro solo cuando hace falta.**

[![Licencia MIT](https://img.shields.io/badge/licencia-MIT-2ea44f)](LICENSE)
[![Rust](https://img.shields.io/badge/hecho_en-Rust-dea584?logo=rust)](https://www.rust-lang.org)
[![Estado](https://img.shields.io/badge/estado-0.1_alpha-orange)](#-estado-y-hoja-de-ruta)
[![Binario](https://img.shields.io/badge/binario-10_MB-blue)](#-números-medidos)
[![RAM](https://img.shields.io/badge/RAM_en_reposo-~17_MB-blue)](#-números-medidos)

[Empezar en 1 minuto](#-empezar-en-1-minuto) ·
[Cómo decide](#-cómo-decide) ·
[n8n y WhatsApp](#-n8n-y-whatsapp) ·
[Workers con GPU](#-workers-con-gpu) ·
[Recetas](#-recetas) ·
[Studio](#️-vlkr-studio) ·
[API](#-api)

</div>

---

```text
foto de WhatsApp ──▶ vlkr ──▶ { "status": "ok", "fields": { "numero": "8-123-456", "nombre": "JUAN PEREZ" } }
                      │
                      ├─ ¿se leyó bien en CPU?           → responde, sin gastar nada
                      ├─ ¿dudoso? ¿RUC con dígito mal?   → sube al worker con GPU o a la API
                      └─ ¿foto movida?                   → "unreadable": pide otra foto
```

## ✨ Por qué vlkr

| Si usas… | El problema | Lo que hace vlkr |
| --- | --- | --- |
| Un LLM de visión para todo | Pagas tokens hasta por una foto nítida, y te dice "confianza 1.0" sobre un RUC mal leído | Lee primero en CPU; solo escala lo difícil; **los validadores deciden**, no la confianza del modelo |
| Tesseract a pelo | Te da texto, no campos, y no sabe cuándo se equivocó | Extrae campos por receta, los normaliza y los valida |
| Un stack de OCR en Python | GB de imagen, torch, arranque lento; no cabe junto a n8n | Un binario de 10 MB que arranca al instante |
| Un servicio en la nube | El documento sale de tu red | `cpu-only` garantiza que nada sale; cada respuesta dice si algo salió |

> **No es un modelo de OCR.** Usa los de otros —Tesseract, PaddleOCR-VL, GLM-OCR, Claude, Google— y los cambia por configuración. Lo que aporta es **la decisión**: cuándo basta, cuándo escalar y cuándo no creerle a nadie.

## 🚀 Empezar en 1 minuto

**1. Instalar.** Una línea, sin administrador. Baja la versión para tu sistema, comprueba su firma SHA-256 y deja listos PP-OCRv6 y VLKR Studio:

```powershell
# Windows (PowerShell)
irm https://raw.githubusercontent.com/vlkr-ocr/vlkr/main/install.ps1 | iex
```

```bash
# Linux y macOS (Apple Silicon)
curl -fsSL https://raw.githubusercontent.com/vlkr-ocr/vlkr/main/install.sh | sh
```

**2. Arrancar y abrir Studio.** En tu máquina no pide clave:

```bash
vlkr serve        # → http://127.0.0.1:8015/studio/
```

**3. Leer un documento**, desde Studio (Documentos → subir) o desde la terminal:

```bash
vlkr run cedula.jpg --type cedula
curl -F file=@cedula.jpg -F document_type=cedula http://127.0.0.1:8015/v1/read
```

<details>
<summary><b>Con Docker</b></summary>

```bash
curl -fsSLO https://raw.githubusercontent.com/vlkr-ocr/vlkr/main/compose.yml
echo "VLKR_API_KEYS=$(openssl rand -hex 16)" > .env
docker compose up -d      # → http://localhost:8015/studio/ (pega la clave de .env en el panel técnico)
```

Trae PP-OCRv6, Tesseract (es/en) y Poppler. Los modelos y los documentos quedan en el volumen `vlkr-data`. Para construir la imagen tú mismo: `docker build -t vlkr .`

</details>

<details>
<summary><b>Ver la respuesta completa</b></summary>

```json
{
  "job_id": "2db8e4757a0a46bb94bf470fca1f114c",
  "status": "ok",
  "document_type": "cedula",
  "fields": {
    "numero": { "value": "8-123-456", "confidence": 0.94, "valid": true, "bbox": [112, 80, 160, 24], "page": 1 },
    "nombre": { "value": "JUAN PEREZ", "confidence": 0.91 }
  },
  "text": "REPÚBLICA DE PANAMÁ ...",
  "needs_review": false,
  "route": { "route": "cpu-then-api", "tiers_tried": [1], "backends_tried": ["oar"], "backend": "oar", "tier": 1, "escalated": false },
  "cost": { "external_calls": 0, "left_server": false, "pages": 1 },
  "timing_ms": 840
}
```

- `status` es lo primero que mira un bot: `ok` sigue, `review` pide confirmación, `unreadable` pide otra foto.
- `fields` es lo que consume una app; `text` y `markdown` son para un LLM.
- `route` y `cost` dicen por dónde pasó el documento y si salió de tu servidor. Aquí lo leyó PP-OCRv6 (`oar`) en el nivel 1, sin escalar: no salió del servidor.

</details>

<details>
<summary><b>Otras formas de instalarlo</b></summary>

**Binario ya compilado.** Cada versión publica en [Releases](https://github.com/vlkr-ocr/vlkr/releases) un archivo por plataforma, con PP-OCRv6 dentro y VLKR Studio en `studio/`, junto al binario. Trae también su `.sha256`:

| Plataforma | Archivo |
| --- | --- |
| Linux x86_64 | `vlkr-<versión>-x86_64-unknown-linux-gnu.tar.gz` |
| Linux ARM64 | `vlkr-<versión>-aarch64-unknown-linux-gnu.tar.gz` |
| macOS Apple Silicon | `vlkr-<versión>-aarch64-apple-darwin.tar.gz` |
| Windows x86_64 | `vlkr-<versión>-x86_64-pc-windows-msvc.zip` |

En Linux, el binario necesita glibc 2.38 o más nueva (Ubuntu 24.04, Debian 13), porque ONNX Runtime la pide. En Windows, `DirectML.dll` va junto a `vlkr.exe` y debe quedarse ahí.

La primera vez, PP-OCRv6 baja sus modelos (unos 30 MB). Para hacerlo antes de la primera lectura:

```bash
vlkr doctor --prepare
```

**Desde el código.** Necesita Rust 1.89, o 1.95 con `--features oar`, que es lo que exige `oar-ocr`:

```bash
cargo install --git https://github.com/vlkr-ocr/vlkr vlkr                  # texto digital + Tesseract
cargo install --git https://github.com/vlkr-ocr/vlkr vlkr --features oar   # + PP-OCRv6
```

Más adelante, crates.io y PyPI. Todavía no están publicados; necesitan las cuentas del dueño:

```bash
cargo install vlkr        # crates.io
pip install vlkr          # el mismo binario, empaquetado para PyPI (como ruff y uv)
uvx vlkr run factura.pdf  # sin instalar nada
```

Fuera de Docker, los PDF escaneados necesitan `pdftoppm` (Poppler). Tesseract (con `spa`) es el respaldo de PP-OCRv6, y el lector de nivel 1 en un binario sin `oar`. `vlkr doctor` te dice qué falta.

</details>

## 🧠 Cómo decide

```mermaid
flowchart TD
    A[📄 Documento] --> Q{¿Foto legible?}
    Q -- no --> U[❌ unreadable<br/>pide otra foto]
    Q -- sí --> T0[Nivel 0 · texto digital<br/><i>gratis</i>]
    T0 -->|PDF sin texto| T1[Nivel 1 · OCR en CPU<br/><i>Tesseract, en el VPS</i>]
    T0 --> G
    T1 --> G{🛡️ Gate}
    G -- pasa --> OK[✅ ok]
    G -- dudoso --> T2[Nivel 2 · worker con GPU<br/><i>PaddleOCR-VL, GLM-OCR…</i>]
    T2 --> G2{🛡️ Gate}
    G2 -- pasa --> OK
    G2 -- dudoso --> T3[Nivel 3 · API externa<br/><i>Claude, Google, OpenAI</i>]
    T3 --> G3{🛡️ Gate}
    G3 -- pasa --> OK
    G3 -- dudoso --> R[⚠️ review<br/>el mejor candidato + motivos]
```

**El gate** combina señales; ninguna sola decide:

| Señal | De dónde sale | ¿Se cree siempre? |
| --- | --- | --- |
| Confianza del OCR | Por palabra, del nivel 1 | Solo si el backend la da y es fiable |
| Campos obligatorios | La receta | Sí |
| Validadores | Dígito verificador de CURP y NIT, cédula y RUC de Panamá, fechas posibles, montos | Sí, gane quien gane |
| Calidad de imagen | Nitidez y resolución, medidas antes del OCR | Sí |

> Un modelo de visión que dice 1.0 sobre un NIT con el dígito verificador mal **termina en `review`**. Eso es lo que vlkr vende.

**Dentro de un nivel**, el segundo backend es respaldo del primero: solo se prueba si el primero falla (caído, sin clave, sin workers). Un resultado dudoso no se reintenta en el mismo nivel: sube.

### Rutas

Elige el recorrido por receta, por tipo de documento o por petición (`route=`):

| Ruta | Recorrido | Cuándo |
| --- | --- | --- |
| `cascade` | 0 → 1 → 2 → 3 | Por defecto |
| `cpu-only` | 0 → 1 | Nada sale del servidor |
| `direct-gpu` | 2 | Hay GPU siempre; tablas complejas |
| `cpu-then-api` | 0 → 1 → 3 | Sin GPU propia; lo difícil se paga por uso |
| `api-only` | 3 | Volumen bajo, sin ganas de operar modelos |

## 📱 n8n y WhatsApp

```mermaid
sequenceDiagram
    participant W as WhatsApp
    participant N as n8n
    participant V as vlkr
    W->>N: llega una foto
    N->>W: descarga el adjunto (con el token de Meta)
    N->>V: POST /v1/read · file + document_type=cedula
    V-->>N: { status, fields, review_reasons }
    alt status = ok
        N->>W: "Listo, Juan. Cédula 8-123-456 ✅"
    else status = review
        N->>W: "¿Tu nombre es JUAN PEREZ?"
    else status = unreadable
        N->>W: "La foto salió movida, ¿me mandas otra?"
    end
```

<details>
<summary><b>Configurar el nodo HTTP Request de n8n</b></summary>

| Campo | Valor |
| --- | --- |
| Method | `POST` |
| URL | `http://vlkr:8015/v1/read?document_type=cedula` |
| Authentication | Header `x-api-key: <tu clave>` |
| Send Body | Binary file → el adjunto descargado por el nodo de WhatsApp |

Si el documento tarda más que `VLKR_READ_WAIT_SECONDS` (25 s), vlkr responde `202` con `job_id` y sigue en segundo plano: consulta `GET /v1/jobs/{id}` o usa `callback_url` para que te avise.

<details>
<summary><b>Webhooks, correcciones y <code>metadata</code></b></summary>

Con `callback_url` (su host en `VLKR_WEBHOOK_ALLOWED_HOSTS`), vlkr avisa dos veces en la vida de un documento: al terminar de leerlo (`"event": "done"`) y cada vez que una persona lo corrige en Studio o por `POST /v1/corrections` (`"event": "corrected"`). Con `VLKR_WEBHOOK_SECRET`, cada aviso lleva `x-vlkr-signature: sha256=<HMAC del cuerpo>`.

```json
{"event": "corrected", "job_id": "…", "state": "done", "status": "review", "needs_review": true,
 "reviewed": true, "document_type": "cedula", "metadata": {"source": "koe", "conversation_id": "c-1"},
 "result_url": "/v1/jobs/…"}
```

El aviso no trae los campos: se leen en `GET /v1/jobs/{id}`, que da `result` (lo leído, sin tocar), `review` (las correcciones acumuladas: cada una pisa los campos que trae) y **`fields_final`**, lo leído con las correcciones encima. Es lo que debe usar quien guarda los datos.

`metadata` es un objeto JSON plano y pequeño (16 claves, 2 KB) que vlkr guarda con el trabajo y devuelve en el resultado y en cada aviso, sin leerlo: de dónde vino el documento, a qué registro va.

</details>

> Las URL de adjuntos de WhatsApp Cloud API piden el token de Meta, y vlkr no lo tiene (ni debe). Por eso n8n descarga el archivo y lo envía como `file`. `source_url` sirve para enlaces sin credenciales.

</details>

## 🎚️ Modos: `light` y `heavy`

Sin `--config`, vlkr arma la configuración de un **perfil** (`--profile` o `VLKR_PROFILE`):

| | `light` (por defecto) | `heavy` |
| --- | --- | --- |
| **Para** | Un VPS sin GPU, junto a n8n | Una máquina o un pod con GPU |
| **Nivel 0** | Texto digital: PDF, texto, HTML | Igual |
| **Nivel 1** | PP-OCRv6 en el proceso → Tesseract de respaldo | PP-OCRv6 en la GPU (`v6-medium`) → Tesseract |
| **Nivel 2** | — | Uno o varios modelos en GPU, en orden → workers del pool |
| **Nivel 3** | Las APIs cuya clave existe: Claude, Google, OpenAI | Igual |

```bash
# light: todo en CPU
vlkr serve

# heavy con un modelo de visión servido por vLLM en la misma máquina
VLKR_PROFILE=heavy \
VLKR_GPU_MODELS="paddleocr-vl=http://localhost:8000/v1#PaddlePaddle/PaddleOCR-VL-1.6" \
vlkr serve

# heavy con varios: si el primero falla o no responde, lee el siguiente
VLKR_GPU_MODELS="paddleocr-vl=http://gpu:8000/v1#PaddlePaddle/PaddleOCR-VL-1.6,glm-ocr=http://gpu:8001/v1#zai-org/GLM-OCR"
```

`vlkr doctor` dice qué perfil quedó y qué falta. [`examples/heavy.yml`](examples/heavy.yml) es el mismo perfil escrito a mano.

<details>
<summary><b>Variables de los perfiles</b></summary>

| Variable | Por defecto | Para qué |
| --- | --- | --- |
| `VLKR_PROFILE` | `light` | `light` o `heavy` (se ignora si hay `VLKR_CONFIG`) |
| `VLKR_OAR_PRESET` | `v6-small` (`v6-medium` en heavy con CUDA) | `v6-tiny`, `v6-small`, `v6-medium` o `latin` |
| `VLKR_OAR_DEVICE` | `cuda:0` en heavy con CUDA | GPU de PP-OCRv6 |
| `OAR_HOME` | `~/.oar` (`/data/oar` en Docker) | Dónde se guardan los modelos de PP-OCRv6 |
| `VLKR_GPU_MODELS` | vacío | `nombre=URL#modelo`, separados por comas, en orden |
| `VLKR_GPU_API_KEY` | vacío | Clave de esos servidores, si la piden |
| `VLKR_GPU_POOL` | `gpu` | Pool de workers del nivel 2 |
| `VLKR_SPECIALIZED_POOLS` | vacío | Pools que solo usan las recetas que los nombran |
| `VLKR_GPU_POOL_WAIT` | `30` | Segundos de espera a que un worker tome la tarea |
| `VLKR_ANTHROPIC_KEY`, `VLKR_GOOGLE_KEY`, `VLKR_OPENAI_KEY` | vacío | Encienden el nivel 3; `VLKR_ANTHROPIC_MODEL`, `VLKR_OPENAI_MODEL`, `VLKR_OPENAI_BASE_URL` los ajustan |

</details>

<details>
<summary><b>Qué trae cada binario</b></summary>

| Compilación | Lee con | Nota |
| --- | --- | --- |
| `cargo install vlkr` | Texto digital + Tesseract | El más pequeño (10,3 MB) |
| `cargo install vlkr --features oar` | + PP-OCRv6 en CPU | ONNX Runtime dentro del binario |
| `cargo install vlkr --features oar-cuda` | + PP-OCRv6 en GPU NVIDIA | Para workers del modo heavy |
| Imagen Docker | `oar` por defecto | `--build-arg VLKR_FEATURES=` la deja solo con Tesseract |
| Archivo de [Releases](https://github.com/vlkr-ocr/vlkr/releases) | `oar` | Con VLKR Studio en `studio/`, junto al binario |

Los modelos de PP-OCRv6 no van dentro del binario. La primera vez se descargan de ModelScope a `OAR_HOME`, unos 30 MB con su SHA-256 comprobado, y según la conexión tardan de segundos a un minuto. Para que esa espera no la pague una lectura:

- **`vlkr serve`** los carga en segundo plano al arrancar. Si llega una lectura antes, espera a esa misma carga; no empieza otra.
- **`vlkr doctor --prepare`** los descarga y carga ahora, y dice cuánto tardó. Sirve al instalar, en un script de despliegue o al construir una imagen.
- **En Docker**, quedan en el volumen `/data` y no se vuelven a bajar al reiniciar.

Un binario sin `oar` acepta la misma configuración: la cascada salta ese backend y lee con Tesseract.

</details>

### 🧪 Modelos especializados

`vekocr`, el motor anterior en Python, tenía varios modelos pesados, cada uno bueno en algo. Ninguno existe en Rust. Entran a vlkr sin código nuevo de dos formas:

- **En el nivel 2:** como servidor con el contrato `POST /ocr` (`kind: ocr-http`) o en formato OpenAI (`kind: openai`).
- **Solo para un tipo de documento:** en un pool especializado. Los workers sirven el modelo y la receta del tipo lo nombra.

```yaml
# recetas.yml: las cédulas van al pool "identidad" en el nivel 2
types:
  cedula:
    pools: { "2": identidad }
# servidor: VLKR_PROFILE=heavy VLKR_SPECIALIZED_POOLS=identidad
# worker:   vlkr worker --pool identidad --config easyocr.yml   (un backend ocr-http)
```

| Modelo (en vekocr) | En qué era bueno | Cómo entra en vlkr |
| --- | --- | --- |
| **EasyOCR** (CRAFT) | Fotos de celular de cédulas: perspectiva y orientación mezcladas | `ocr-http` en un pool especializado (`identidad`) |
| **Surya** | Orden de lectura y layout en páginas complejas | `ocr-http` en el nivel 2 o en un pool |
| **docTR** | Geometría por palabra en escaneados difíciles | `ocr-http` en el nivel 2 o en un pool |
| **Docling + Granite-Docling-258M** | Tablas de estados de cuenta, fórmulas, estructura para RAG | Granite-Docling servido por vLLM en `VLKR_GPU_MODELS` |
| **PaddleOCR** (PP-OCRv5 server) | OCR general pesado | Sustituido por PP-OCRv6 en el proceso (`oar`) |
| **img2table / pdfplumber** | Tablas en imágenes y en PDF digital | Pendiente: estructura de tablas con SLANet de `oar-ocr` |
| **LLM de visión** | Último recurso | Nivel 3: `claude`, `google`, `openai` |

Además, `oar-ocr` trae modelos especializados en Rust que todavía no están conectados: **PP-DocLayout** (layout), **SLANet** (estructura de tablas), **UVDoc** (enderezar fotos de documentos), clasificadores de orientación, detección de **sellos** y **PP-FormulaNet** (fórmulas). Son los candidatos naturales para el recorte de fotos y las tablas, sin salir de CPU. Los formatos de Office (`.docx`, `.pptx`, `.xlsx`) que Docling leía tampoco están en vlkr.

## 🖥️ Workers con GPU

El modelo de Prefect: el servidor tiene colas, los workers **se conectan ellos** y piden trabajo.

```mermaid
flowchart LR
    subgraph VPS["VPS barato (con n8n)"]
        S[vlkr serve<br/>niveles 0 y 1]
    end
    subgraph POD["Pod con GPU · cualquier red"]
        W[vlkr worker --pool gpu] --> M[vLLM · PaddleOCR-VL]
    end
    W -- "GET /v1/workers/{id}/next (petición larga)" --> S
    W -- "POST resultado crudo" --> S
```

```bash
# en el pod con GPU: sin puerto abierto, sin IP fija
vllm serve PaddlePaddle/PaddleOCR-VL --port 8000 &
vlkr worker --config examples/worker-gpu.yml \
  --server https://vlkr.midominio.com --pool gpu --token "$VLKR_WORKER_TOKEN"
```

- **El worker no decide nada**: lee y devuelve el resultado crudo. Validar y escalar es trabajo del servidor.
- Si un worker deja de latir, su tarea **vuelve a la cola**; tras 3 intentos, la cascada pasa al respaldo.
- Sin workers vivos, la cascada **no espera**: sigue al siguiente backend o devuelve `review`.
- ¿Ya usas Prefect? No necesitas estos workers: un flow llama a `/v1/jobs` o ejecuta `vlkr run`.

## 🧾 Recetas

El comportamiento por tipo de documento vive en un archivo que va a git:

```yaml
types:
  cedula:
    route: cpu-then-api          # si la CPU no alcanza, directo a la API
    country: panama              # corrige O→0, S→5… solo en la parte numérica de los IDs
    fields:
      numero:
        pattern: '\b((?:\d{1,2}|PE|E|N)(?:AV|PI)?-\d{1,4}-\d{1,6})\b'
        validator: cedula_pa
        required: true
      nombre: { labels: ["Nombre"], normalize: mayusculas, required: true }
```

<details>
<summary><b>Todo lo que acepta una receta</b></summary>

| Clave | Para qué |
| --- | --- |
| `route` | `cascade`, `cpu-only`, `direct-gpu`, `cpu-then-api`, `api-only` |
| `min_confidence` | Umbral del OCR (0.8 u 80) |
| `min_image_quality` | Por debajo, `unreadable` sin gastar OCR |
| `country` | `panama`, `mexico`, `colombia`: corrección de IDs |
| `accounting` | `(1,000.00)` → `-1000.00` |
| `fields.<campo>` | `pattern` o `labels`, `validator`, `normalize` (`fecha`, `monto`, `mayusculas`), `required` |
| `required_fields`, `validators` | Atajos sin definir `fields` |
| `pools` | Qué pool atiende cada nivel: `{"2": gpu}` |
| `vision` | `max_pages` y `dpi` para niveles 2 y 3 |

**Validadores:** `cedula_pa`, `ruc_pa`, `curp_mx`, `rfc_mx`, `nit_co`, `fecha`, `monto`, `email`, `no_vacio`.

Reglas, a propósito:
- una clave desconocida **hace fallar la carga** (un typo silencioso es peor);
- una clave con pinta de secreto (`api_key`, `token`…) **se rechaza**: el archivo va a git;
- precedencia: petición → receta del tipo → `defaults` → entorno → código.

Las recetas de `vekocr` (`document_types`, `vision_llm.stage`) siguen cargando: `after_light` equivale a `cpu-then-api`.

</details>

## ⚙️ Configuración

Dos archivos, separados a propósito:

| Archivo | Qué configura | ¿Va a git? |
| --- | --- | --- |
| [`vlkr.yml`](examples/vlkr.yml) (`VLKR_CONFIG`) | **Infraestructura**: qué backends hay y en qué nivel | Sí, sin claves: solo `api_key_env` |
| [`recetas.yml`](examples/recetas.yml) (`VLKR_RECIPES_FILE`) | **Comportamiento** por tipo de documento. Sin archivo, vlkr usa estas mismas (cédula, factura, comprobante, estado financiero); uno propio las reemplaza enteras | Sí; rechaza secretos |

<details>
<summary><b>Backends disponibles</b></summary>

| `kind` | Qué lee | Dónde |
| --- | --- | --- |
| `digital` | PDF digital, texto, HTML | En el proceso |
| `oar` | PP-OCRv6 (ONNX Runtime): escaneados y fotos, con caja y confianza por línea. Feature `oar` | En el proceso |
| `tesseract` | Escaneados y fotos, con cajas y confianza por palabra | En el proceso |
| `ocr-http` | Cualquier servidor con contrato `POST /ocr` (RapidOCR, PaddleOCR, Surya…) | Donde esté |
| `openai` | vLLM, llama.cpp, Ollama, LM Studio, OpenRouter, OpenAI | Donde esté |
| `anthropic` | Claude, con PDF nativo | API |
| `google-vision` | Google Cloud Vision, con cajas y confianza | API |
| `pool` | Workers `vlkr worker` conectados | Otra máquina |

</details>

<details>
<summary><b>Variables del servidor</b> — todo lo delicado viene cerrado</summary>

| Variable | Por defecto | Para qué |
| --- | --- | --- |
| `VLKR_LISTEN` | `127.0.0.1:8015` | Fuera de localhost **exige** `VLKR_API_KEYS` |
| `VLKR_API_KEYS` | vacío | Claves de clientes (`x-api-key` o `Bearer`) |
| `VLKR_WORKER_TOKENS` | vacío | Claves de workers, distintas de las de clientes |
| `VLKR_DATA_DIR` | `./vlkr-data` | Trabajos, documentos y correcciones |
| `VLKR_SOURCE_URL_ALLOWED_HOSTS` | vacío = deshabilitado | Hosts para `source_url` |
| `VLKR_WEBHOOK_ALLOWED_HOSTS` | vacío = deshabilitado | Hosts para `callback_url` |
| `VLKR_WEBHOOK_SECRET` | vacío | Firma `x-vlkr-signature: sha256=…`. Un trabajo puede traer su propio secreto en la cabecera `x-vlkr-callback-secret` (Kitsuden lo genera solo) |
| `VLKR_RETENTION_DAYS` | `0` = no borra | Retención: decisión legal, no técnica. Borra el trabajo entero |
| `VLKR_INPUT_RETENTION_DAYS` | `0` = no borra | Borra solo el documento original de un trabajo terminado, N días después de su última actividad; el resultado y las correcciones siguen y `GET /v1/jobs/{id}/input` responde 410. Un trabajo puede traer su propio plazo (`input_retention_days`): Kitsuden lo manda, así que con Kitsuden no hace falta |
| `VLKR_CONCURRENCY` | mitad de los núcleos | Protege al VPS que comparte con n8n |
| `VLKR_READ_WAIT_SECONDS` | `25` | Espera de `/v1/read` antes del 202 |
| `VLKR_VISION_MAX_PAGES` | `5` | Tope de páginas en niveles 2 y 3 |
| `VLKR_LOG` | `info,ort=warn` | Qué se registra (sintaxis de `EnvFilter`); ONNX Runtime solo avisa |
| `VLKR_LOG_JSON` | `false` | Registros en JSON, para producción (`true` en Docker) |

Las `VEKDOCS_*` y `VEKOCR_*` del stack anterior se aceptan de respaldo.

</details>

## 🔌 API

| Método | Ruta | Uso |
| --- | --- | --- |
| `POST` | `/v1/read` | Leer con espera acotada (202 si tarda) |
| `POST` | `/v1/jobs` | Encolar; `callback_url`, `metadata`, `Idempotency-Key` |
| `GET` | `/v1/jobs/{id}` · `/llm` · `/input` | Resultado (con `review` y `fields_final`), paquete para LLM, original |
| `GET` | `/v1/events` | Flujo SSE de cambios de estado |
| `POST` | `/v1/corrections` | Correcciones humanas (`gold: true`); quedan en el trabajo y avisan por webhook |
| `GET` | `/v1/corrections/export` | Correcciones como set gold (JSONL) |
| `GET` | `/v1/corrections/stats` | Correcciones por campo y si alcanzan para entrenar |
| `POST` | `/v1/training/trigger` · `GET /v1/training/jobs` | Lanzar `VLKR_TRAINING_COMMAND` e historial |
| `GET` | `/v1/analytics/summary?days=` | Por estado, nivel, backend y tipo; tasas de revisión y escalado |
| `GET` | `/v1/schemas` · `/v1/models` · `/v1/pools` | Recetas, backends, workers |
| `POST` | `/ocr` | Contrato de servidor OCR; `?format=text` para `kon-ingesta` |
| `GET` | `/health` · `/openapi.json` · `/metrics` | Salud, contrato, Prometheus |

<details>
<summary><b>Ejemplos en Python, TypeScript y curl</b></summary>

```python
import httpx
r = httpx.post("http://localhost:8015/v1/read",
               params={"document_type": "factura"},
               headers={"x-api-key": "…"},
               files={"file": open("factura.pdf", "rb")})
doc = r.json()
if doc["status"] == "ok":
    print(doc["fields"]["total"]["value"])
```

```ts
const form = new FormData();
form.append("file", blob, "factura.pdf");
form.append("document_type", "factura");
const doc = await fetch("http://localhost:8015/v1/read", {
  method: "POST", headers: { "x-api-key": "…" }, body: form,
}).then((r) => r.json());
```

```bash
# cuerpo crudo, opciones en la query
curl --data-binary @factura.pdf -H "content-type: application/pdf" \
     "http://localhost:8015/v1/read?document_type=factura&route=cpu-only"
```

</details>

## 🖍️ VLKR Studio

La revisión humana y el entrenamiento, servidos por el propio `vlkr` en **`/studio`**. La imagen Docker y los archivos de Releases ya lo traen: sin `VLKR_STUDIO_DIR`, vlkr busca la carpeta `studio/` junto al binario.

| Página | Qué haces |
| --- | --- |
| **Documentos** | Subes documentos y ves la cola en vivo (estado, backend, nivel) |
| **Revisión** | Solo lo que vlkr marcó como dudoso: documento a un lado con las cajas de los campos, campos al otro con su validador; corriges y marcas como gold |
| **Recetas** | Qué campos espera cada tipo de documento, con qué patrón y validador |
| **Entrenamiento** | Cuántas correcciones hay, lanzar `VLKR_TRAINING_COMMAND`, historial y log; exportar el set gold |
| **Panel técnico** | Salud, workers por pool, backends por nivel y analítica (por estado, nivel, backend y tipo) |

```bash
cd studio && npm ci && npm run build
VLKR_STUDIO_DIR=studio/build vlkr serve      # desde el código → http://127.0.0.1:8015/studio/
```

Dentro de Kitsuden, el kon [`kon-vlkr`](https://github.com/Kitsuden/kitsuden-kons) lo sirve en `/api/vlkr/studio` con la sesión y los permisos de Kitsuden. Detalles en [`studio/README.md`](studio/README.md).

## 🔁 El ciclo de mejora

```mermaid
flowchart LR
    L[leer] --> V[validar] --> C[corregir<br/><i>VLKR Studio</i>] --> M[medir<br/><i>vlkr eval</i>] --> E[reentrenar] --> P{gate de<br/>promoción}
    P -- mejora --> L
    P -- empeora --> X[se descarta]
```

```bash
curl "http://localhost:8015/v1/corrections/export?gold=true" > eval/gold.jsonl
vlkr eval run --dataset eval/gold.jsonl --label baseline --out eval/baseline.json
vlkr eval run --dataset eval/gold.jsonl --label v2 --out eval/v2.json --baseline eval/baseline.json
```

CER, WER y F1 por campo, y un gate conservador: ante la duda, no promueve. Sale con código 1 si rechaza, así que sirve de paso de CI. Mismo formato que `vekocr.eval`.

## 📊 Números medidos

Release de la versión 0.1 en Windows, un solo proceso:

| Medida | Valor |
| --- | --- |
| Tamaño del binario | 10,3 MB |
| RAM del servidor en reposo | ~17 MB |
| RAM pico leyendo un PDF digital de 6 páginas | 22 MB |
| PDF digital de 6 páginas (nivel 0) | 306 ms |

> Lo que **no** está medido todavía: la calidad de lectura de fotos reales de cédulas y facturas. Para eso hace falta un set gold, y es lo siguiente.

## 🗺️ Estado y hoja de ruta

- [x] Cascada, cinco rutas y gate
- [x] Recetas, saneadores y validadores latinoamericanos (con pruebas)
- [x] Niveles 0 (PDF digital) y 1 (Tesseract)
- [x] Backends formato OpenAI, Anthropic, Google Vision y `/ocr`
- [x] Servidor con cola en disco, webhooks firmados, idempotencia, SSE
- [x] Workers por pools con plazos y reintentos
- [x] Correcciones, exportación a set gold y `vlkr eval` con gate
- [ ] Set gold de fotos reales y medición contra el motor anterior
- [x] PP-OCRv6 dentro del proceso (`oar-ocr`, feature `oar`)
- [x] Perfiles `light` (CPU) y `heavy` (uno o varios modelos en GPU) y pools especializados
- [ ] Recorte, perspectiva, layout y tablas (UVDoc, PP-DocLayout, SLANet de `oar-ocr`)
- [ ] Medir PP-OCRv6 contra Tesseract con el set gold, en español
- [ ] Almacén Postgres + S3 para varios nodos
- [ ] Nodo de comunidad de n8n
- [x] VLKR Studio (revisión, recetas, entrenamiento, analítica)
- [x] Kon de Kitsuden (`kon-vlkr`)

## 🧩 Estructura

```text
crates/
  vlkr-core      el cerebro: tipos, recetas, validadores, gate, cascada
  vlkr-backends  digital, tesseract, ocr-http, openai, anthropic, google
  vlkr-eval      CER, WER, F1 por campo, gate de promoción
  vlkr-server    API, almacén, webhooks, workers por pools
  vlkr           el binario: serve, worker, run, eval, doctor
studio/          VLKR Studio (SvelteKit estático)
examples/        vlkr.yml, worker-gpu.yml, recetas.yml
```

```bash
cargo test --workspace
```

## Licencia

[MIT](LICENSE).
