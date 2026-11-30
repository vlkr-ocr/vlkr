//! Gate de promoción: ¿el candidato reemplaza al que está en producción?
//!
//! Conservador por diseño: ante empate o duda, no promueve. Promover un
//! modelo malo corrompe extracciones y envenena el dataset con las
//! correcciones que genere. Portado de `vekocr/eval/gate.py`.

use serde_json::{json, Value};

use crate::report::EvaluationReport;

#[derive(Debug, Clone, PartialEq)]
pub struct PromotionCriteria {
    pub min_documents: usize,
    pub max_cer_regression: f64,
    pub max_f1_regression: f64,
    pub max_failure_rate: f64,
    pub document_regression_cer: f64,
    pub max_regressed_documents: f64,
    pub require_improvement: bool,
}

impl Default for PromotionCriteria {
    fn default() -> Self {
        PromotionCriteria {
            min_documents: 20,
            max_cer_regression: 0.005,
            max_f1_regression: 0.01,
            max_failure_rate: 0.05,
            document_regression_cer: 0.05,
            max_regressed_documents: 0.10,
            require_improvement: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    pub name: String,
    pub passed: bool,
    pub detail: String,
}

fn check(name: &str, passed: bool, detail: String) -> Check {
    Check { name: name.into(), passed, detail }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PromotionDecision {
    pub promote: bool,
    pub checks: Vec<Check>,
    pub baseline_label: Option<String>,
    pub candidate_label: String,
    pub regressed_documents: Vec<String>,
    pub improved_documents: Vec<String>,
}

impl PromotionDecision {
    pub fn failures(&self) -> Vec<&Check> {
        self.checks.iter().filter(|c| !c.passed).collect()
    }

    pub fn as_json(&self) -> Value {
        json!({
            "promote": self.promote,
            "baseline": self.baseline_label,
            "candidate": self.candidate_label,
            "checks": self.checks.iter().map(|c| json!({"name": c.name, "passed": c.passed, "detail": c.detail})).collect::<Vec<_>>(),
            "regressed_documents": self.regressed_documents,
            "improved_documents": self.improved_documents,
        })
    }

    pub fn to_markdown(&self) -> String {
        let titulo = if self.promote { "✅ PROMOVER" } else { "❌ NO PROMOVER" };
        let mut l = vec![
            format!("# {titulo} — {}", self.candidate_label),
            String::new(),
            format!(
                "Línea base: `{}`",
                self.baseline_label.clone().unwrap_or_else(|| "ninguna (primer modelo)".into())
            ),
            String::new(),
        ];
        for c in &self.checks {
            l.push(format!("- {} **{}** — {}", if c.passed { "✅" } else { "❌" }, c.name, c.detail));
        }
        if !self.regressed_documents.is_empty() {
            l.push(String::new());
            l.push("## Documentos que empeoraron".into());
            l.push(String::new());
            for f in &self.regressed_documents {
                l.push(format!("- `{f}`"));
            }
        }
        l.join("\n")
    }
}

fn pct(x: f64) -> String {
    format!("{:.2}%", x * 100.0)
}

pub fn decide(
    candidato: &EvaluationReport,
    base: Option<&EvaluationReport>,
    criterios: &PromotionCriteria,
) -> PromotionDecision {
    let mut d = PromotionDecision {
        baseline_label: base.map(|b| b.label.clone()),
        candidate_label: candidato.label.clone(),
        ..Default::default()
    };

    let n = candidato.evaluated();
    let ok = n >= criterios.min_documents;
    d.checks.push(check(
        "tamaño de muestra",
        ok,
        format!(
            "{n} documentos evaluados (mínimo {}){}",
            criterios.min_documents,
            if ok { "" } else { " — muestra insuficiente para distinguir mejora de ruido" }
        ),
    ));

    let tasa = candidato.failure_rate();
    d.checks.push(check(
        "tasa de fallos",
        tasa <= criterios.max_failure_rate,
        format!("{} de documentos fallaron (máximo {})", pct(tasa), pct(criterios.max_failure_rate)),
    ));

    if let Some(b) = base {
        let misma_norm = candidato.normalization == b.normalization;
        let misma_tol = candidato.numeric_tolerance == b.numeric_tolerance;
        d.checks.push(check(
            "comparabilidad",
            misma_norm && misma_tol,
            if misma_norm && misma_tol {
                "candidato y línea base se midieron con la misma configuración".into()
            } else {
                format!(
                    "configuraciones distintas — normalización {:?} vs {:?}, tolerancia {} vs {}",
                    candidato.normalization, b.normalization, candidato.numeric_tolerance, b.numeric_tolerance
                )
            },
        ));

        d.checks.push(match (candidato.mean_cer(), b.mean_cer()) {
            (Some(c), Some(bc)) => {
                let delta = c - bc;
                check(
                    "CER",
                    delta <= criterios.max_cer_regression,
                    format!(
                        "{} → {} ({} {}; regresión máxima tolerada {})",
                        pct(bc),
                        pct(c),
                        if delta < 0.0 { "mejoró" } else { "empeoró" },
                        pct(delta.abs()),
                        pct(criterios.max_cer_regression)
                    ),
                )
            }
            _ => check("CER", true, "sin referencia de texto en el set — no aplica".into()),
        });

        if b.field_total.support() == 0 && candidato.field_total.support() == 0 {
            d.checks.push(check("F1 de campos", true, "sin campos anotados en el set — no aplica".into()));
        } else {
            let delta = b.field_f1() - candidato.field_f1();
            d.checks.push(check(
                "F1 de campos",
                delta <= criterios.max_f1_regression,
                format!(
                    "{:.3} → {:.3} ({} {:.3}; caída máxima tolerada {:.3})",
                    b.field_f1(),
                    candidato.field_f1(),
                    if delta < 0.0 { "mejoró" } else { "empeoró" },
                    delta.abs(),
                    criterios.max_f1_regression
                ),
            ));
        }

        let previos: std::collections::HashMap<&str, _> =
            b.documents.iter().map(|x| (x.file.as_str(), x)).collect();
        for doc in &candidato.documents {
            let Some(previo) = previos.get(doc.file.as_str()) else { continue };
            let Some(cer_previo) = previo.cer else { continue };
            if doc.failed() && !previo.failed() {
                // Dejar de procesar lo que antes se procesaba es la peor regresión.
                d.regressed_documents.push(doc.file.clone());
                continue;
            }
            let Some(cer) = doc.cer else { continue };
            let delta = cer - cer_previo;
            if delta >= criterios.document_regression_cer {
                d.regressed_documents.push(doc.file.clone());
            } else if delta <= -criterios.document_regression_cer {
                d.improved_documents.push(doc.file.clone());
            }
        }
        let total = candidato.evaluated().max(1);
        let fraccion = d.regressed_documents.len() as f64 / total as f64;
        d.checks.push(check(
            "regresiones por documento",
            fraccion <= criterios.max_regressed_documents,
            format!(
                "{}/{total} documentos empeoraron más de {} de CER ({}; máximo {})",
                d.regressed_documents.len(),
                pct(criterios.document_regression_cer),
                pct(fraccion),
                pct(criterios.max_regressed_documents)
            ),
        ));

        if criterios.require_improvement {
            let mejor_cer = matches!((candidato.mean_cer(), b.mean_cer()), (Some(c), Some(bc)) if c < bc);
            let mejor_f1 = candidato.field_f1() > b.field_f1();
            let ok = mejor_cer || mejor_f1;
            d.checks.push(check(
                "mejora estricta",
                ok,
                if ok { "el candidato mejora CER o F1" } else { "el candidato no mejora ninguna métrica" }.into(),
            ));
        }
    }

    d.promote = d.checks.iter().all(|c| c.passed);
    d
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::DocumentResult;

    fn rep(label: &str, cers: &[f64]) -> EvaluationReport {
        EvaluationReport {
            label: label.into(),
            documents: cers
                .iter()
                .enumerate()
                .map(|(i, c)| DocumentResult { file: format!("d{i}"), cer: Some(*c), ..Default::default() })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn promueve_si_no_empeora() {
        let b = rep("base", &[0.1; 25]);
        let c = rep("v2", &[0.09; 25]);
        assert!(decide(&c, Some(&b), &PromotionCriteria::default()).promote);
    }

    #[test]
    fn rechaza_regresion_y_muestra_chica() {
        let b = rep("base", &[0.1; 25]);
        let c = rep("v2", &[0.2; 25]);
        let d = decide(&c, Some(&b), &PromotionCriteria::default());
        assert!(!d.promote);
        assert_eq!(d.regressed_documents.len(), 25);
        assert!(!decide(&rep("x", &[0.1; 3]), None, &PromotionCriteria::default()).promote);
    }
}
