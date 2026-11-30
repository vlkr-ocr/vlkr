//! Extracción de campos por receta.
//!
//! Un bot no quiere un Markdown: quiere `{numero, nombre, total, fecha}`. Cada
//! campo se busca en el texto limpio por patrón o por etiqueta, se normaliza,
//! se valida y se le asigna confianza y caja a partir de las palabras del OCR
//! cuando existen.

use std::collections::BTreeMap;

use regex::{Regex, RegexBuilder};

use crate::recipe::{DocumentRecipe, FieldSpec};
use crate::sanitize::numero_contable;
use crate::types::{BBox, FieldValue, Word};
use crate::validators;

/// Busca un campo en el texto. Devuelve el valor crudo.
pub fn buscar(texto: &str, spec: &FieldSpec) -> Option<String> {
    if let Some(p) = &spec.pattern {
        let re = RegexBuilder::new(p).case_insensitive(true).multi_line(true).build().ok()?;
        if let Some(c) = re.captures(texto) {
            let m = c
                .name("v")
                .or_else(|| c.get(1))
                .or_else(|| c.get(0))
                .map(|m| m.as_str().trim().to_string());
            if let Some(v) = m.filter(|v| !v.is_empty()) {
                return Some(v);
            }
        }
    }
    for etiqueta in &spec.labels {
        if let Some(v) = tras_etiqueta(texto, etiqueta) {
            return Some(v);
        }
    }
    None
}

/// Lo que sigue a `etiqueta` en la misma línea (tras `:` o espacios) o, si
/// la línea termina en la etiqueta, la línea siguiente no vacía.
fn tras_etiqueta(texto: &str, etiqueta: &str) -> Option<String> {
    let patron = format!(r"(?im)^.*?\b{}\b\s*[:#\-.]*\s*(.*)$", regex::escape(etiqueta.trim()));
    let re = Regex::new(&patron).ok()?;
    let lineas: Vec<&str> = texto.lines().collect();
    for (i, linea) in lineas.iter().enumerate() {
        if let Some(c) = re.captures(linea) {
            let resto = c.get(1).map(|m| m.as_str().trim()).unwrap_or("");
            if !resto.is_empty() {
                return Some(resto.to_string());
            }
            if let Some(sig) = lineas[i + 1..].iter().map(|l| l.trim()).find(|l| !l.is_empty()) {
                return Some(sig.to_string());
            }
        }
    }
    None
}

/// Aplica la normalización declarada en la receta.
pub fn normalizar(valor: &str, como: Option<&str>) -> String {
    match como {
        Some("fecha") => validators::fecha(valor).unwrap_or_else(|| valor.to_string()),
        Some("monto") => match numero_contable(valor, 1.0) {
            Some(n) => format!("{n:.2}"),
            None => valor.to_string(),
        },
        Some("mayusculas") => valor.to_uppercase(),
        _ => valor.to_string(),
    }
}

/// Confianza y caja de un valor a partir de las palabras del OCR que lo forman.
fn ubicar(valor: &str, palabras: &[Word]) -> (Option<f32>, Option<BBox>, Option<u32>) {
    let piezas: Vec<String> = valor
        .split_whitespace()
        .map(|p| p.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase())
        .filter(|p| !p.is_empty())
        .collect();
    if piezas.is_empty() || palabras.is_empty() {
        return (None, None, None);
    }
    let mut confianzas = Vec::new();
    let mut caja: Option<BBox> = None;
    let mut pagina = None;
    for p in &piezas {
        let encontrada = palabras.iter().find(|w| {
            let t = w.text.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
            !t.is_empty() && (t == *p || (p.len() >= 4 && (t.contains(p.as_str()) || p.contains(t.as_str()))))
        });
        let Some(w) = encontrada else {
            continue;
        };
        if let Some(c) = w.confidence {
            confianzas.push(c);
        }
        if let Some(b) = w.bbox {
            if pagina.is_none() || pagina == Some(w.page) {
                pagina = Some(w.page);
                caja = Some(match caja {
                    None => b,
                    Some(a) => {
                        let x0 = a[0].min(b[0]);
                        let y0 = a[1].min(b[1]);
                        let x1 = (a[0] + a[2]).max(b[0] + b[2]);
                        let y1 = (a[1] + a[3]).max(b[1] + b[3]);
                        [x0, y0, x1 - x0, y1 - y0]
                    }
                });
            }
        }
    }
    let conf = confianzas.iter().cloned().reduce(f32::min);
    (conf, caja, pagina)
}

/// Extrae los campos de la receta. Los que el backend ya trajo (un LLM) se
/// respetan si la receta no los encuentra por su cuenta en el texto.
pub fn extraer(
    texto: &str,
    palabras: &[Word],
    receta: &DocumentRecipe,
    del_backend: &BTreeMap<String, String>,
    confianza_fiable: bool,
) -> BTreeMap<String, FieldValue> {
    let mut out = BTreeMap::new();
    let specs = receta.fields.clone().unwrap_or_default();

    let mut nombres: Vec<String> = specs.keys().cloned().collect();
    for n in del_backend.keys().chain(receta.campos_obligatorios().iter()) {
        if !nombres.contains(n) {
            nombres.push(n.clone());
        }
    }

    for nombre in nombres {
        let spec = specs.get(&nombre);
        let crudo = spec
            .and_then(|s| buscar(texto, s))
            .or_else(|| del_backend.get(&nombre).cloned().filter(|v| !v.trim().is_empty()));
        let Some(crudo) = crudo else {
            continue;
        };
        let valor = normalizar(&crudo, spec.and_then(|s| s.normalize.as_deref()));
        let valid = receta
            .validador_de(&nombre)
            .and_then(|v| validators::validar(&v, &valor));
        let (conf, bbox, page) = ubicar(&crudo, palabras);
        out.insert(
            nombre,
            FieldValue {
                value: valor,
                confidence: if confianza_fiable { conf } else { None },
                valid,
                bbox,
                page,
            },
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recipe::RecipeBook;

    #[test]
    fn extrae_por_patron_y_etiqueta() {
        let receta = RecipeBook::parsear(
            r#"
defaults:
  fields:
    cedula:
      pattern: '\b(\d{1,2}-\d{1,4}-\d{1,6})\b'
      validator: cedula_pa
      required: true
    total:
      labels: ["Total a pagar", "Total"]
      normalize: monto
      validator: monto
    fecha:
      labels: ["Fecha"]
      normalize: fecha
      validator: fecha
"#,
            true,
        )
        .unwrap()
        .para(None);
        let texto = "Cliente: Juan\nCédula 8-123-456\nFecha: 12/01/2024\nTotal a pagar: B/. 1,070.00\n";
        let campos = extraer(texto, &[], &receta, &BTreeMap::new(), true);
        assert_eq!(campos["cedula"].value, "8-123-456");
        assert_eq!(campos["cedula"].valid, Some(true));
        assert_eq!(campos["total"].value, "1070.00");
        assert_eq!(campos["fecha"].value, "2024-01-12");
    }

    #[test]
    fn etiqueta_con_valor_en_la_linea_siguiente() {
        assert_eq!(tras_etiqueta("NOMBRE\n\nJUAN PEREZ\n", "nombre").as_deref(), Some("JUAN PEREZ"));
    }

    #[test]
    fn confianza_desde_palabras() {
        let w = |t: &str, c: f32, x: f32| Word {
            text: t.into(),
            confidence: Some(c),
            bbox: Some([x, 10.0, 20.0, 10.0]),
            page: 1,
        };
        let (c, b, p) = ubicar("JUAN PEREZ", &[w("JUAN", 0.9, 0.0), w("PEREZ", 0.6, 30.0)]);
        assert_eq!(c, Some(0.6));
        assert_eq!(b, Some([0.0, 10.0, 50.0, 10.0]));
        assert_eq!(p, Some(1));
    }
}
