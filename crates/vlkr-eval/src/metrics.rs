//! Métricas de texto (CER/WER) y de campos (precision/recall/F1).
//!
//! Un motor con CER 2 % pero F1 0.6 en campos es inútil en producción: lee
//! bien y extrae mal. Por eso se reportan siempre juntas. Todo es función pura.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

static PUNTUACION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\w\s]").unwrap());
static ESPACIOS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
static NO_NUMERICO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\d,.\-]").unwrap());

/// Cómo se normaliza el texto antes de comparar. Quitar acentos o puntuación
/// INFLA la métrica, así que es opt-in y queda escrito en el reporte.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Normalization {
    pub lowercase: bool,
    pub strip_accents: bool,
    pub strip_punctuation: bool,
}

impl Default for Normalization {
    fn default() -> Self {
        Normalization { lowercase: true, strip_accents: false, strip_punctuation: false }
    }
}

impl Normalization {
    pub fn as_map(&self) -> BTreeMap<String, bool> {
        BTreeMap::from([
            ("lowercase".to_string(), self.lowercase),
            ("strip_accents".to_string(), self.strip_accents),
            ("strip_punctuation".to_string(), self.strip_punctuation),
        ])
    }
}

pub fn normalize_text(texto: &str, n: Normalization) -> String {
    if texto.is_empty() {
        return String::new();
    }
    let mut t = texto.to_string();
    if n.strip_accents {
        t = t.nfd().filter(|c| !is_combining_mark(*c)).collect();
    }
    if n.strip_punctuation {
        t = PUNTUACION.replace_all(&t, " ").into_owned();
    }
    if n.lowercase {
        t = t.to_lowercase();
    }
    ESPACIOS.replace_all(&t, " ").trim().to_string()
}

/// `1.070,00` (latino) y `1,070.00` (anglo) son el mismo número.
pub fn parse_number(valor: &str) -> Option<f64> {
    let s = valor.trim();
    if s.is_empty() {
        return None;
    }
    let negativo = s.starts_with('(') && s.ends_with(')');
    let s = NO_NUMERICO.replace_all(s, "");
    let s = s.trim_matches(|c| c == '.' || c == ',');
    if s.is_empty() || !s.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    let coma = s.rfind(',');
    let punto = s.rfind('.');
    let s = match (coma, punto) {
        (Some(c), Some(p)) if c > p => s.replace('.', "").replace(',', "."),
        (Some(_), None) => s.replace(',', "."),
        (_, Some(_)) => s.replace(',', ""),
        (None, None) => s.to_string(),
    };
    // Igual que el motor Python, salvo un caso: varios puntos sin coma
    // ("1.070.000") Python lo daba por no numérico; aquí son miles.
    let numero: f64 = s.parse().ok().or_else(|| s.replace('.', "").parse().ok())?;
    Some(if negativo && numero > 0.0 { -numero } else { numero })
}

pub fn values_match(gold: &str, pred: &str, tolerancia: f64, n: Normalization) -> bool {
    if let (Some(g), Some(p)) = (parse_number(gold), parse_number(pred)) {
        if g == p {
            return true;
        }
        if tolerancia <= 0.0 {
            return false;
        }
        return (g - p).abs() / g.abs().max(1e-9) <= tolerancia;
    }
    normalize_text(gold, n) == normalize_text(pred, n)
}

/// Levenshtein con dos filas: O(min(n, m)) de memoria.
pub fn edit_distance<T: PartialEq>(referencia: &[T], hipotesis: &[T]) -> usize {
    if referencia == hipotesis {
        return 0;
    }
    if referencia.is_empty() {
        return hipotesis.len();
    }
    if hipotesis.is_empty() {
        return referencia.len();
    }
    let mut previa: Vec<usize> = (0..=hipotesis.len()).collect();
    let mut actual = vec![0; hipotesis.len() + 1];
    for (i, r) in referencia.iter().enumerate() {
        actual[0] = i + 1;
        for (j, h) in hipotesis.iter().enumerate() {
            let costo = usize::from(r != h);
            actual[j + 1] = (previa[j + 1] + 1).min(actual[j] + 1).min(previa[j] + costo);
        }
        std::mem::swap(&mut previa, &mut actual);
    }
    previa[hipotesis.len()]
}

/// CER = ediciones de carácter / caracteres de referencia. Puede pasar de 1.0
/// si el motor alucina: no se recorta, porque eso dice algo real.
pub fn character_error_rate(referencia: &str, hipotesis: &str, n: Normalization) -> f64 {
    let r: Vec<char> = normalize_text(referencia, n).chars().collect();
    let h: Vec<char> = normalize_text(hipotesis, n).chars().collect();
    if r.is_empty() {
        return if h.is_empty() { 0.0 } else { 1.0 };
    }
    edit_distance(&r, &h) as f64 / r.len() as f64
}

pub fn word_error_rate(referencia: &str, hipotesis: &str, n: Normalization) -> f64 {
    let rn = normalize_text(referencia, n);
    let hn = normalize_text(hipotesis, n);
    let r: Vec<&str> = rn.split_whitespace().collect();
    let h: Vec<&str> = hn.split_whitespace().collect();
    if r.is_empty() {
        return if h.is_empty() { 0.0 } else { 1.0 };
    }
    edit_distance(&r, &h) as f64 / r.len() as f64
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct FieldScore {
    pub true_positives: u32,
    pub false_positives: u32,
    pub false_negatives: u32,
}

impl FieldScore {
    /// Sin predicciones → 1.0: no responder no es un error de precisión.
    pub fn precision(&self) -> f64 {
        let d = self.true_positives + self.false_positives;
        if d == 0 {
            1.0
        } else {
            self.true_positives as f64 / d as f64
        }
    }
    pub fn recall(&self) -> f64 {
        let d = self.true_positives + self.false_negatives;
        if d == 0 {
            1.0
        } else {
            self.true_positives as f64 / d as f64
        }
    }
    pub fn f1(&self) -> f64 {
        let (p, r) = (self.precision(), self.recall());
        if p + r == 0.0 {
            0.0
        } else {
            2.0 * p * r / (p + r)
        }
    }
    pub fn support(&self) -> u32 {
        self.true_positives + self.false_negatives
    }
    pub fn add(self, o: FieldScore) -> FieldScore {
        FieldScore {
            true_positives: self.true_positives + o.true_positives,
            false_positives: self.false_positives + o.false_positives,
            false_negatives: self.false_negatives + o.false_negatives,
        }
    }
    pub fn as_json(&self) -> serde_json::Value {
        let r4 = |x: f64| (x * 10_000.0).round() / 10_000.0;
        serde_json::json!({
            "precision": r4(self.precision()),
            "recall": r4(self.recall()),
            "f1": r4(self.f1()),
            "support": self.support(),
            "true_positives": self.true_positives,
            "false_positives": self.false_positives,
            "false_negatives": self.false_negatives,
        })
    }
    pub fn from_json(v: &serde_json::Value) -> FieldScore {
        let g = |k: &str| v.get(k).and_then(|x| x.as_u64()).unwrap_or(0) as u32;
        FieldScore { true_positives: g("true_positives"), false_positives: g("false_positives"), false_negatives: g("false_negatives") }
    }
}

#[derive(Debug, Clone, Default)]
pub struct FieldComparison {
    pub per_field: BTreeMap<String, FieldScore>,
    pub mismatches: Vec<BTreeMap<String, String>>,
}

impl FieldComparison {
    pub fn total(&self) -> FieldScore {
        self.per_field.values().fold(FieldScore::default(), |a, b| a.add(*b))
    }
}

/// Un valor equivocado cuenta como falso positivo Y falso negativo: si no,
/// un motor que inventa saldría mejor parado que uno que se abstiene.
pub fn compare_fields(
    gold: &BTreeMap<String, String>,
    pred: &BTreeMap<String, String>,
    tolerancia: f64,
    n: Normalization,
) -> FieldComparison {
    let mut c = FieldComparison::default();
    let mut claves: Vec<&String> = gold.keys().chain(pred.keys()).collect();
    claves.sort();
    claves.dedup();
    let fallo = |campo: &str, esperado: &str, obtenido: &str| {
        BTreeMap::from([
            ("field".to_string(), campo.to_string()),
            ("expected".to_string(), esperado.to_string()),
            ("got".to_string(), obtenido.to_string()),
        ])
    };
    for clave in claves {
        let g = gold.get(clave).map(|s| s.trim()).unwrap_or("");
        let p = pred.get(clave).map(|s| s.trim()).unwrap_or("");
        let score = if !g.is_empty() && !p.is_empty() {
            if values_match(g, p, tolerancia, n) {
                FieldScore { true_positives: 1, ..Default::default() }
            } else {
                c.mismatches.push(fallo(clave, g, p));
                FieldScore { false_positives: 1, false_negatives: 1, ..Default::default() }
            }
        } else if !g.is_empty() {
            c.mismatches.push(fallo(clave, g, ""));
            FieldScore { false_negatives: 1, ..Default::default() }
        } else if !p.is_empty() {
            c.mismatches.push(fallo(clave, "", p));
            FieldScore { false_positives: 1, ..Default::default() }
        } else {
            continue;
        };
        c.per_field.insert(clave.clone(), score);
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeros_latinos_y_anglos() {
        assert_eq!(parse_number("1.070,00"), Some(1070.0));
        assert_eq!(parse_number("1,070.00"), Some(1070.0));
        assert_eq!(parse_number("(1.070,00)"), Some(-1070.0));
        assert_eq!(parse_number("abc"), None);
        assert!(values_match("1.070,00", "1070.00", 0.0, Normalization::default()));
    }

    #[test]
    fn cer_y_wer() {
        let n = Normalization::default();
        assert_eq!(character_error_rate("hola", "hola", n), 0.0);
        assert_eq!(character_error_rate("hola", "hela", n), 0.25);
        assert_eq!(word_error_rate("a b c d", "a x c d", n), 0.25);
        assert_eq!(edit_distance(&['a', 'b'], &[]), 2);
    }

    #[test]
    fn campos() {
        let g = BTreeMap::from([("total".into(), "100".into()), ("ruc".into(), "1-2-3".into())]);
        let p = BTreeMap::from([("total".into(), "100.00".into()), ("ruc".into(), "1-2-4".into())]);
        let c = compare_fields(&g, &p, 0.0, Normalization::default());
        let t = c.total();
        assert_eq!((t.true_positives, t.false_positives, t.false_negatives), (1, 1, 1));
        assert_eq!(c.mismatches.len(), 1);
    }

    #[test]
    fn acentos_opcionales() {
        let n = Normalization { strip_accents: true, ..Default::default() };
        assert_eq!(normalize_text("Cédula  NÚMERO", n), "cedula numero");
    }
}
