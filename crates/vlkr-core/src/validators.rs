//! Validadores de campos. Son la razón por la que vlkr puede decir "no estoy
//! seguro" aunque un modelo de visión jure confianza 1.0: un RUC con el dígito
//! verificador mal o una fecha imposible no pasan, lea quien lo lea.
//!
//! Cada validador recibe el valor ya limpio y devuelve `true` si es válido.
//! Los que conocen un dígito verificador público lo comprueban (CURP, NIT);
//! los demás validan formato y rango.

use std::sync::LazyLock;

use regex::Regex;

use crate::sanitize::numero_contable;

/// Nombres aceptados en las recetas (`validators: [ruc_pa, fecha]`).
pub const NOMBRES: &[&str] = &[
    "no_vacio",
    "cedula_pa",
    "ruc_pa",
    "curp_mx",
    "rfc_mx",
    "nit_co",
    "fecha",
    "monto",
    "email",
];

pub fn existe(nombre: &str) -> bool {
    NOMBRES.contains(&nombre)
}

/// Aplica el validador `nombre` a `valor`. `None` si el validador no existe.
pub fn validar(nombre: &str, valor: &str) -> Option<bool> {
    let v = valor.trim();
    Some(match nombre {
        "no_vacio" => !v.is_empty(),
        "cedula_pa" => cedula_panama(v),
        "ruc_pa" => ruc_panama(v),
        "curp_mx" => curp_mexico(v),
        "rfc_mx" => rfc_mexico(v),
        "nit_co" => nit_colombia(v),
        "fecha" => fecha(v).is_some(),
        "monto" => numero_contable(v, 1.0).is_some(),
        "email" => EMAIL.is_match(v),
        _ => return None,
    })
}

fn re(p: &str) -> Regex {
    Regex::new(p).expect("patrón válido")
}

static CEDULA_PA: LazyLock<Regex> = LazyLock::new(|| {
    // 8-123-456 · PE-12-345 · E-8-12345 · N-19-1234 · 3AV-12-345 · 4PI-1-23
    re(r"^(?i)(?:(\d{1,2})(?:AV|PI)?|PE|E|N)-(\d{1,4})-(\d{1,6})$")
});
static CEDULA_PA_LEGADO: LazyLock<Regex> = LazyLock::new(|| re(r"^(?i)(?:PE|N|E|PA)-\d{8}$"));
static RUC_PA: LazyLock<Regex> = LazyLock::new(|| {
    // Persona natural (forma de cédula) o jurídica: 155612345-2-2015, 1234567-1-123456
    re(r"^(?i)(?:\d{1,2}(?:AV|PI)?|PE|E|N|\d{1,9})-\d{1,4}-\d{1,6}(?:\s*(?:DV)?\s*\d{1,2})?$")
});
static CURP: LazyLock<Regex> =
    LazyLock::new(|| re(r"^[A-Z][AEIOUX][A-Z]{2}\d{6}[HMX][A-Z]{2}[B-DF-HJ-NP-TV-Z]{3}[A-Z0-9]\d$"));
static RFC: LazyLock<Regex> = LazyLock::new(|| re(r"^[A-ZÑ&]{3,4}\d{6}[A-Z0-9]{3}$"));
static NIT: LazyLock<Regex> = LazyLock::new(|| re(r"^(\d{6,10})-?(\d)$"));
static EMAIL: LazyLock<Regex> = LazyLock::new(|| re(r"^[^@\s]+@[^@\s]+\.[^@\s]+$"));

/// Cédula de Panamá. Provincias 1–13; `PE`, `E`, `N` y las variantes
/// `AV`/`PI`. Se acepta la forma de 8 dígitos seguidos que usaba el motor Python.
pub fn cedula_panama(v: &str) -> bool {
    let v = v.replace(' ', "");
    if CEDULA_PA_LEGADO.is_match(&v) {
        return true;
    }
    match CEDULA_PA.captures(&v) {
        Some(c) => match c.get(1) {
            Some(prov) => matches!(prov.as_str().parse::<u32>(), Ok(1..=13)),
            None => true,
        },
        None => false,
    }
}

/// RUC de Panamá: formato. Su dígito verificador usa una tabla de la DGI que
/// no se reimplementa aquí sin un set de pruebas oficial; por eso el `DV`
/// opcional se acepta pero no se comprueba.
pub fn ruc_panama(v: &str) -> bool {
    RUC_PA.is_match(v.trim())
}

const CURP_DICCIONARIO: &str = "0123456789ABCDEFGHIJKLMNÑOPQRSTUVWXYZ";

/// CURP de México, con su dígito verificador (posición 18).
pub fn curp_mexico(v: &str) -> bool {
    let v = v.trim().to_uppercase();
    if !CURP.is_match(&v) {
        return false;
    }
    let chars: Vec<char> = v.chars().collect();
    let mut suma: u32 = 0;
    for (i, c) in chars.iter().take(17).enumerate() {
        let Some(valor) = CURP_DICCIONARIO.chars().position(|d| d == *c) else {
            return false;
        };
        suma += valor as u32 * (18 - i as u32);
    }
    let dv = (10 - suma % 10) % 10;
    chars[17].to_digit(10) == Some(dv)
}

/// RFC de México: formato (persona moral de 12 o física de 13) y fecha válida.
pub fn rfc_mexico(v: &str) -> bool {
    let v = v.trim().to_uppercase();
    if !RFC.is_match(&v) {
        return false;
    }
    let letras = if v.chars().count() == 13 { 4 } else { 3 };
    let fecha: String = v.chars().skip(letras).take(6).collect();
    let (aa, mm, dd) = (&fecha[0..2], &fecha[2..4], &fecha[4..6]);
    let anio = 1900 + aa.parse::<i32>().unwrap_or(0);
    fecha_valida(anio, mm.parse().unwrap_or(0), dd.parse().unwrap_or(0))
}

/// NIT de Colombia con dígito verificador (algoritmo módulo 11 de la DIAN).
pub fn nit_colombia(v: &str) -> bool {
    let limpio: String = v.chars().filter(|c| !matches!(c, '.' | ' ')).collect();
    let Some(c) = NIT.captures(&limpio) else {
        return false;
    };
    let numero = &c[1];
    let dv: u32 = c[2].parse().unwrap_or(99);
    nit_digito(numero) == Some(dv)
}

/// Dígito verificador de un NIT colombiano.
pub fn nit_digito(numero: &str) -> Option<u32> {
    const PESOS: [u32; 15] = [3, 7, 13, 17, 19, 23, 29, 37, 41, 43, 47, 53, 59, 67, 71];
    let digitos: Vec<u32> = numero.chars().map(|c| c.to_digit(10)).collect::<Option<_>>()?;
    if digitos.len() > PESOS.len() {
        return None;
    }
    let suma: u32 = digitos.iter().rev().zip(PESOS.iter()).map(|(d, p)| d * p).sum();
    let r = suma % 11;
    Some(if r > 1 { 11 - r } else { r })
}

const MESES: [&str; 12] = ["ENE", "FEB", "MAR", "ABR", "MAY", "JUN", "JUL", "AGO", "SEP", "OCT", "NOV", "DIC"];
const MESES_EN: [&str; 12] = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"];

static FECHA_DMY: LazyLock<Regex> =
    LazyLock::new(|| re(r"^(\d{1,2})[/.\-\s](\d{1,2}|[A-Za-z]{3,10})[/.\-\s](\d{2}|\d{4})$"));
static FECHA_YMD: LazyLock<Regex> = LazyLock::new(|| re(r"^(\d{4})[/.\-](\d{1,2})[/.\-](\d{1,2})$"));
static FECHA_TEXTO: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)^(\d{1,2})\s+de\s+([a-záéíóú]+)\s+de(?:l)?\s+(\d{4})$"));

fn mes_por_nombre(nombre: &str) -> Option<u32> {
    let n = nombre.trim().to_uppercase();
    let corto: String = n.chars().take(3).collect();
    let corto = corto.replace('Á', "A").replace('É', "E");
    MESES
        .iter()
        .position(|m| *m == corto)
        .or_else(|| MESES_EN.iter().position(|m| *m == corto))
        .map(|i| i as u32 + 1)
}

fn bisiesto(a: i32) -> bool {
    (a % 4 == 0 && a % 100 != 0) || a % 400 == 0
}

pub fn fecha_valida(anio: i32, mes: u32, dia: u32) -> bool {
    if !(1..=12).contains(&mes) || dia == 0 || !(1800..=2200).contains(&anio) {
        return false;
    }
    let max = match mes {
        2 if bisiesto(anio) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    dia <= max
}

/// Interpreta una fecha (día primero, como en Latinoamérica) y la devuelve
/// como `AAAA-MM-DD`. Acepta `12/01/2024`, `12-ENE-1990`, `2024-01-12`,
/// `12 de enero de 2024`.
pub fn fecha(v: &str) -> Option<String> {
    let v = v.trim();
    let (a, m, d) = if let Some(c) = FECHA_YMD.captures(v) {
        (c[1].parse().ok()?, c[2].parse().ok()?, c[3].parse().ok()?)
    } else if let Some(c) = FECHA_TEXTO.captures(v) {
        (c[3].parse().ok()?, mes_por_nombre(&c[2])?, c[1].parse().ok()?)
    } else if let Some(c) = FECHA_DMY.captures(v) {
        let mes = match c[2].parse::<u32>() {
            Ok(n) => n,
            Err(_) => mes_por_nombre(&c[2])?,
        };
        let mut anio: i32 = c[3].parse().ok()?;
        if c[3].len() == 2 {
            anio += if anio > 50 { 1900 } else { 2000 };
        }
        (anio, mes, c[1].parse().ok()?)
    } else {
        return None;
    };
    fecha_valida(a, m, d).then(|| format!("{a:04}-{m:02}-{d:02}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cedulas_de_panama() {
        assert!(cedula_panama("8-123-456"));
        assert!(cedula_panama("PE-12-345"));
        assert!(cedula_panama("E-8-12345"));
        assert!(cedula_panama("3AV-12-345"));
        assert!(cedula_panama("PE-12345678"));
        assert!(!cedula_panama("14-123-456"));
        assert!(!cedula_panama("8123456"));
    }

    #[test]
    fn curp_con_digito_verificador() {
        // Dígito calculado a mano con el algoritmo de RENAPO.
        assert!(curp_mexico("GODE561231HDFRRN00"));
        assert!(!curp_mexico("GODE561231HDFRRN09"));
        assert!(!curp_mexico("GODE561231"));
    }

    #[test]
    fn nit_con_digito_verificador() {
        // El NIT de la propia DIAN.
        assert_eq!(nit_digito("800197268"), Some(4));
        assert!(nit_colombia("800.197.268-4"));
        assert!(!nit_colombia("800197268-5"));
    }

    #[test]
    fn fechas() {
        assert_eq!(fecha("12/01/2024").as_deref(), Some("2024-01-12"));
        assert_eq!(fecha("12-ENE-1990").as_deref(), Some("1990-01-12"));
        assert_eq!(fecha("2024-02-29").as_deref(), Some("2024-02-29"));
        assert_eq!(fecha("12 de enero de 2024").as_deref(), Some("2024-01-12"));
        assert_eq!(fecha("30/02/2024"), None);
        assert_eq!(fecha("hola"), None);
    }

    #[test]
    fn rfc_y_montos() {
        assert!(rfc_mexico("GODE561231AB1"));
        assert!(!rfc_mexico("GODE561331AB1"));
        assert_eq!(validar("monto", "B/. 1,070.00"), Some(true));
        assert_eq!(validar("inventado", "x"), None);
    }
}
