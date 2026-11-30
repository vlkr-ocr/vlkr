//! El prompt para modelos de visión y la lectura de su respuesta.
//!
//! Se le pide JSON con el texto transcrito y, si la receta los declara, los
//! campos. Su "confianza" no se usa para decidir (los modelos de visión dicen
//! 1.0 casi siempre): deciden los validadores.

use std::collections::BTreeMap;

use serde_json::Value;

pub fn instrucciones(campos: &[String], tipo: Option<&str>) -> String {
    let mut p = String::from(
        "Eres un motor OCR de alta fidelidad. Transcribe EXACTAMENTE el texto del documento, \
respetando el orden de lectura. Preserva las tablas como Markdown. No inventes ni corrijas: \
transcribe lo que ves. Si algo es ilegible, escribe [ilegible].\n\n",
    );
    if let Some(t) = tipo {
        p.push_str(&format!("Tipo de documento: {t}.\n"));
    }
    if campos.is_empty() {
        p.push_str("Responde ÚNICAMENTE con JSON válido, sin texto adicional:\n{\"text\":\"<transcripción en markdown>\"}");
    } else {
        p.push_str(&format!(
            "Además extrae estos campos, copiando el valor tal como aparece (cadena vacía si no está): {}.\n",
            campos.join(", ")
        ));
        p.push_str(
            "Responde ÚNICAMENTE con JSON válido, sin texto adicional:\n\
{\"text\":\"<transcripción en markdown>\",\"fields\":{\"<campo>\":\"<valor>\"}}",
        );
    }
    p
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Respuesta {
    pub texto: String,
    pub campos: BTreeMap<String, String>,
}

/// Lee la respuesta del modelo: JSON (con o sin bloque ```), y si no es JSON,
/// el texto crudo como transcripción.
pub fn leer(crudo: &str) -> Respuesta {
    let mut s = crudo.trim();
    if s.starts_with("```") {
        s = s.trim_start_matches("```").trim_start_matches("json").trim_end_matches("```").trim();
    }
    if let (Some(i), Some(f)) = (s.find('{'), s.rfind('}')) {
        if f > i {
            if let Ok(v) = serde_json::from_str::<Value>(&s[i..=f]) {
                let texto = v.get("text").and_then(Value::as_str).unwrap_or("").trim().to_string();
                let campos = v
                    .get("fields")
                    .and_then(Value::as_object)
                    .map(|m| {
                        m.iter()
                            .map(|(k, x)| {
                                (k.clone(), match x {
                                    Value::String(s) => s.trim().to_string(),
                                    Value::Null => String::new(),
                                    otro => otro.to_string(),
                                })
                            })
                            .filter(|(_, v)| !v.is_empty())
                            .collect()
                    })
                    .unwrap_or_default();
                return Respuesta { texto, campos };
            }
        }
    }
    Respuesta { texto: s.to_string(), campos: BTreeMap::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lee_json_con_bloque() {
        let r = leer("```json\n{\"text\":\"Hola\",\"fields\":{\"ruc\":\"1-2-3\",\"x\":\"\"}}\n```");
        assert_eq!(r.texto, "Hola");
        assert_eq!(r.campos.get("ruc").map(String::as_str), Some("1-2-3"));
        assert!(!r.campos.contains_key("x"));
    }

    #[test]
    fn texto_crudo_si_no_es_json() {
        assert_eq!(leer("solo texto").texto, "solo texto");
    }
}
