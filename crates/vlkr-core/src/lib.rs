//! vlkr-core — el cerebro de vlkr.
//!
//! Aquí vive todo lo que decide y nada que lea píxeles:
//!
//! - [`types`]: la forma del resultado (la misma para todas las rutas).
//! - [`recipe`]: configuración de COMPORTAMIENTO por tipo de documento.
//! - [`sanitize`]: corrección de errores típicos de OCR en números e IDs.
//! - [`validators`]: validadores de campos (cédula, RUC, CURP, NIT, fechas, montos).
//! - [`fields`]: extracción de campos por receta.
//! - [`gate`]: decide si un resultado es `ok`, `review` o `unreadable`.
//! - [`backend`]: la interfaz que cumple cualquier cosa capaz de leer una página.
//! - [`cascade`]: recorre los niveles hasta que el gate da el visto bueno.
//!
//! Los backends concretos (Tesseract, formato OpenAI, Google, workers…) viven
//! en `vlkr-backends`; el servidor HTTP, la cola y los workers en `vlkr-server`.

pub mod backend;
pub mod cascade;
pub mod fields;
pub mod gate;
pub mod mime;
pub mod recipe;
pub mod sanitize;
pub mod types;
pub mod validators;

pub use backend::{Backend, BackendError, BackendOutput, Capabilities, ReadRequest};
pub use cascade::{Cascade, CascadeConfig, TierSpec};
pub use recipe::{DocumentRecipe, RecipeBook, RecipeError, Route};
pub use types::*;
