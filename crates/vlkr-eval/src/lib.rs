//! Evaluación: lo que convierte "reentrenar" en ingeniería y no en fe.
//!
//! Portado de `vekocr/eval` con el mismo formato de set gold (JSONL) y de
//! reporte (`schema_version: 1`), para que una línea base medida con el motor
//! Python se pueda comparar con una medida con vlkr.

pub mod dataset;
pub mod gate;
pub mod metrics;
pub mod report;

pub use dataset::{load_dataset, missing_files, DatasetError, GoldDocument};
pub use gate::{decide, Check, PromotionCriteria, PromotionDecision};
pub use metrics::{
    character_error_rate, compare_fields, edit_distance, normalize_text, parse_number, values_match,
    word_error_rate, FieldComparison, FieldScore, Normalization,
};
pub use report::{DocumentResult, EvaluationReport, REPORT_SCHEMA_VERSION};
