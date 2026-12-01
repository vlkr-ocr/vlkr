//! Backends concretos de vlkr.
//!
//! | Backend | Nivel típico | Dónde lee |
//! | --- | --- | --- |
//! | [`digital::Digital`] | 0 | En el proceso: texto de PDF digital, texto y HTML |
//! | [`oar::Oar`] | 1 | En el proceso: PP-OCRv6 con ONNX Runtime (feature `oar`) |
//! | [`tesseract::Tesseract`] | 1 | En el proceso: binario `tesseract` |
//! | [`ocr_http::OcrHttp`] | 1 o 2 | Cualquier servidor con contrato `POST /ocr` |
//! | [`openai::OpenAi`] | 2 o 3 | vLLM, llama.cpp, Ollama, OpenAI, OpenRouter |
//! | [`anthropic::Anthropic`] | 3 | API de Anthropic (PDF nativo) |
//! | [`google::GoogleVision`] | 3 | Google Cloud Vision |
//!
//! Los workers remotos (pools) viven en `vlkr-server`, porque necesitan la cola.

pub mod anthropic;
pub mod config;
pub mod digital;
pub mod google;
pub mod imagen;
pub mod oar;
pub mod ocr_http;
pub mod openai;
pub mod prompt;
pub mod raster;
pub mod tesseract;

pub use config::{BackendSpec, InfraConfig, Perfil};
