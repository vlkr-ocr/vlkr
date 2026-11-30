//! El gate: decide si un resultado es `ok`, `review` o `unreadable`.
//!
//! Combina varias señales, no solo la confianza del modelo:
//! - confianza del OCR, SOLO si el backend la da y es fiable;
//! - campos obligatorios presentes;
//! - validadores (dígito verificador, fechas posibles, montos que parsean);
//! - calidad de la imagen medida antes del OCR.
//!
//! Un modelo de visión que dice 1.0 sobre un RUC con el dígito mal sigue
//! terminando en `review`: eso es lo que vlkr vende.

use std::collections::BTreeMap;

use crate::types::{FieldValue, Status};

#[derive(Debug, Clone, Default)]
pub struct Senales<'a> {
    pub texto: &'a str,
    pub confianza: Option<f32>,
    pub confianza_fiable: bool,
    pub campos: Option<&'a BTreeMap<String, FieldValue>>,
    pub obligatorios: &'a [String],
    pub confianza_minima: f64,
    pub calidad_imagen: Option<f32>,
    pub calidad_minima: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Veredicto {
    pub status: Status,
    pub motivos: Vec<String>,
    /// Para comparar candidatos entre niveles: más alto es mejor.
    pub puntaje: f64,
}

impl Veredicto {
    pub fn pasa(&self) -> bool {
        self.status == Status::Ok
    }
}

/// Texto mínimo para considerar que se leyó algo.
const MIN_CARACTERES: usize = 3;

pub fn decidir(s: &Senales) -> Veredicto {
    let mut motivos = Vec::new();
    let vacio = BTreeMap::new();
    let campos = s.campos.unwrap_or(&vacio);

    if let (Some(q), Some(min)) = (s.calidad_imagen, s.calidad_minima) {
        if (q as f64) < min {
            return Veredicto {
                status: Status::Unreadable,
                motivos: vec![format!(
                    "calidad de imagen {:.0}% por debajo del mínimo {:.0}%: pide otra foto",
                    q * 100.0,
                    min * 100.0
                )],
                puntaje: 0.0,
            };
        }
    }

    let caracteres = s.texto.chars().filter(|c| c.is_alphanumeric()).count();
    if caracteres < MIN_CARACTERES && campos.is_empty() {
        return Veredicto {
            status: Status::Unreadable,
            motivos: vec!["no se leyó texto".into()],
            puntaje: 0.0,
        };
    }

    let mut puntaje = 1.0;
    let min = s.confianza_minima;

    if s.confianza_fiable {
        if let Some(c) = s.confianza {
            puntaje += c as f64;
            if (c as f64) < min {
                motivos.push(format!(
                    "confianza del OCR {:.0}% por debajo del mínimo {:.0}%",
                    c * 100.0,
                    min * 100.0
                ));
            }
        }
    }

    for nombre in s.obligatorios {
        match campos.get(nombre) {
            None => motivos.push(format!("{nombre}: no encontrado")),
            Some(v) if v.value.trim().is_empty() => motivos.push(format!("{nombre}: vacío")),
            _ => {}
        }
    }

    for (nombre, v) in campos {
        match v.valid {
            Some(true) => puntaje += 1.0,
            Some(false) => {
                puntaje -= 1.0;
                motivos.push(format!("{nombre}: no pasa su validador ({:?})", v.value));
            }
            None => puntaje += 0.25,
        }
        if s.confianza_fiable {
            if let Some(c) = v.confidence {
                if (c as f64) < min {
                    motivos.push(format!("{nombre}: confianza baja ({:.0}%)", c * 100.0));
                }
            }
        }
    }
    puntaje -= 0.5 * motivos.len() as f64;
    // Un poco de peso al volumen de texto: entre dos candidatos con las
    // mismas dudas, el que leyó más suele ser el mejor.
    puntaje += (caracteres as f64).ln_1p() / 100.0;

    Veredicto {
        status: if motivos.is_empty() { Status::Ok } else { Status::Review },
        motivos,
        puntaje,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn campo(v: &str, valid: Option<bool>, conf: Option<f32>) -> FieldValue {
        FieldValue { value: v.into(), confidence: conf, valid, bbox: None, page: None }
    }

    #[test]
    fn ok_con_todo_valido() {
        let mut c = BTreeMap::new();
        c.insert("ruc".to_string(), campo("8-123-456", Some(true), Some(0.95)));
        let ob = vec!["ruc".to_string()];
        let v = decidir(&Senales {
            texto: "RUC 8-123-456",
            confianza: Some(0.9),
            confianza_fiable: true,
            campos: Some(&c),
            obligatorios: &ob,
            confianza_minima: 0.8,
            ..Default::default()
        });
        assert_eq!(v.status, Status::Ok, "{:?}", v.motivos);
    }

    #[test]
    fn vlm_confiado_pero_invalido_va_a_revision() {
        let mut c = BTreeMap::new();
        c.insert("nit".to_string(), campo("800197268-5", Some(false), Some(1.0)));
        let v = decidir(&Senales {
            texto: "NIT 800197268-5",
            confianza: Some(1.0),
            confianza_fiable: false,
            campos: Some(&c),
            confianza_minima: 0.8,
            ..Default::default()
        });
        assert_eq!(v.status, Status::Review);
    }

    #[test]
    fn sin_texto_es_ilegible() {
        let v = decidir(&Senales { texto: " .. ", confianza_minima: 0.8, ..Default::default() });
        assert_eq!(v.status, Status::Unreadable);
    }

    #[test]
    fn foto_mala_es_ilegible() {
        let v = decidir(&Senales {
            texto: "algo de texto",
            calidad_imagen: Some(0.2),
            calidad_minima: Some(0.4),
            confianza_minima: 0.8,
            ..Default::default()
        });
        assert_eq!(v.status, Status::Unreadable);
    }

    #[test]
    fn falta_obligatorio() {
        let ob = vec!["total".to_string()];
        let v = decidir(&Senales {
            texto: "factura sin total",
            obligatorios: &ob,
            confianza_minima: 0.8,
            ..Default::default()
        });
        assert_eq!(v.status, Status::Review);
        assert!(v.motivos[0].contains("total"));
    }
}
