//! Corrección de errores típicos de OCR en números, montos e identificaciones
//! de Latinoamérica.
//!
//! Portado de `vekocr/utils/validators.py` (`NumericSanitizer`, `KYCSanitizer`)
//! con el mismo comportamiento; los casos de prueba de abajo son los del motor
//! Python, para que la reescritura no cambie lo que ya funcionaba.

use std::sync::LazyLock;

use regex::{Captures, Regex};

const CONFUNDIBLES: &str = "OoLlIiSsBbZz";

/// O→0, o→0, L/l→1, I/i→1, S/s→5, B/b→8, Z/z→2.
fn traducir_digitos(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'O' | 'o' => '0',
            'L' | 'l' | 'I' | 'i' => '1',
            'S' | 's' => '5',
            'B' | 'b' => '8',
            'Z' | 'z' => '2',
            otro => otro,
        })
        .collect()
}

fn re(p: &str) -> Regex {
    Regex::new(p).expect("patrón válido")
}

static MONEDA: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)^(?:USD|EUR|GBP|MXN|ARS|BRL|PEN|COP|CLP|CRC|GTQ|NIO|DOP|UYU|VES|B/\.|S/\.|\$|€|£|¢|₡|COL\$)")
});
static FECHA: LazyLock<Regex> = LazyLock::new(|| re(r"\d{1,4}[/.-]\d{1,2}[/.-]\d{1,4}"));
static MONTO_EUROPEO: LazyLock<Regex> = LazyLock::new(|| re(r"\d{1,3}(?:\.\d{3})+,\d{2}"));
static DECIMAL_EUROPEO: LazyLock<Regex> = LazyLock::new(|| re(r"\b\d+,\d{2}\b"));
static TOKEN: LazyLock<Regex> = LazyLock::new(|| re(r"\S+"));
static TIENE_CONFUNDIBLE: LazyLock<Regex> = LazyLock::new(|| re(r"[OoLlIiSsBbZz]"));
static NUM_ESTANDAR: LazyLock<Regex> = LazyLock::new(|| re(r"^\d{1,3}(?:[.,]\d{3})*[.,]\d{1,2}$"));
static NUM_GUIONES: LazyLock<Regex> = LazyLock::new(|| re(r"^\d+(?:[/-]\d+)+$"));
static PALABRA: LazyLock<Regex> = LazyLock::new(|| re(r"[A-Za-z]{3,}"));
static ID_CORTO: LazyLock<Regex> = LazyLock::new(|| re(r"^[A-Za-z]{1,2}-[OoLlIiSsBbZz0-9]+$"));
static NUM_OCR: LazyLock<Regex> =
    LazyLock::new(|| re(r"^[OoLlIiSsBbZz0-9]+(?:[.,][OoLlIiSsBbZz0-9]+)*$"));
static FECHA_OCR: LazyLock<Regex> = LazyLock::new(|| {
    re(r"^[OoLlIiSsBbZz0-9]{1,2}[/.-][OoLlIiSsBbZz0-9]{1,2}[/.-][OoLlIiSsBbZz0-9]{2,4}$")
});
static NO_NUMERICO: LazyLock<Regex> = LazyLock::new(|| re(r"[^0-9,.\s]"));
static DECIMALES_FINALES: LazyLock<Regex> = LazyLock::new(|| re(r"[.,](\d{1,2})\)?-?$"));
// Lookbehind/lookahead: el crate `regex` no los tiene; `fancy_regex` sí.
static CONTABLE: LazyLock<fancy_regex::Regex> = LazyLock::new(|| {
    fancy_regex::Regex::new(
        r"\(\s*[0-9OoLlIiSsBbZz][0-9OoLlIiSsBbZz\s,.\-]*\s*\)|(?<!\w)[0-9OoLlIiSsBbZz][0-9OoLlIiSsBbZz\s,.\-]*-(?!\w)",
    )
    .expect("patrón válido")
});

// KYC
static PA_CEDULA: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\b(PE|N|E|PA)-[0-9OoLlIiSsBbZz]{8}\b"));
static PA_RUC: LazyLock<Regex> = LazyLock::new(|| {
    re(r"\b[0-9OoLlIiSsBbZz]{6,8}-[0-9OoLlIiSsBbZz]{1,4}-[0-9OoLlIiSsBbZz]{4}\b")
});
static PA_BUSCAR: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\b(PE|N|E|PA)-[0-9OoLlIiSsBbZz]{8}\b|RUC|digito\s+unico"));
static MX_CURP: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)\b[A-Z]{4}[0-9OoLlIiSsBbZz]{6}[HM][A-Z]{2}[A-Z]{3}[A-Z0-9]{2}\b")
});
static MX_BUSCAR: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)\b[A-Z]{4}[0-9OoLlIiSsBbZz]{6}[HM][A-Z]{2}[A-Z]{3}[A-Z0-9]{2}\b|CURP")
});
static CO_NIT: LazyLock<Regex> =
    LazyLock::new(|| re(r"\b[0-9OoLlIiSsBbZz]{9}-[0-9OoLlIiSsBbZz]{1}\b"));
static CO_BUSCAR: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\bNIT\b|[0-9OoLlIiSsBbZz]{9}-[0-9OoLlIiSsBbZz]{1}"));

// ─────────────────────────────────────────────────────────────────────────────
// Números
// ─────────────────────────────────────────────────────────────────────────────

/// ¿El token es lo bastante numérico como para corregirle letras confundibles?
pub fn parece_numero(token: &str) -> bool {
    if token.trim().is_empty() {
        return false;
    }
    if MONEDA.is_match(token) || FECHA.is_match(token) {
        return true;
    }
    if NUM_ESTANDAR.is_match(token) || NUM_GUIONES.is_match(token) {
        return true;
    }
    let digito_real = token.chars().any(|c| c.is_ascii_digit());
    let digito_ocr = TIENE_CONFUNDIBLE.is_match(token);
    if digito_real {
        // Una palabra real (3+ letras con alguna no confundible) no es número.
        for m in PALABRA.find_iter(token) {
            if m.as_str().chars().any(|c| !CONFUNDIBLES.contains(c)) {
                return false;
            }
        }
        return true;
    }
    if digito_ocr {
        // Sin ningún dígito real, solo cuenta como número si tiene forma de ID
        // o de cifra con separador. El motor Python aceptaba cualquier palabra
        // hecha de letras confundibles ("is" → "15", "so" → "50"), y eso
        // corrompía el texto corrido.
        let con_separador = token.contains(['.', ',']);
        return ID_CORTO.is_match(token) || (con_separador && NUM_OCR.is_match(token)) || FECHA_OCR.is_match(token);
    }
    false
}

/// Corrige letras confundibles SOLO en tokens numéricos. Con `agresivo`
/// corrige cualquier token que parezca número; sin él, solo los que traen
/// algún carácter confundible.
pub fn sanear_numeros(texto: &str, agresivo: bool) -> String {
    if texto.is_empty() {
        return String::new();
    }
    TOKEN
        .replace_all(texto, |c: &Captures| {
            let token = &c[0];
            if !parece_numero(token) {
                return token.to_string();
            }
            if !agresivo && !TIENE_CONFUNDIBLE.is_match(token) {
                return token.to_string();
            }
            // El prefijo de moneda (B/., S/., USD) no se toca.
            if let Some(m) = MONEDA.find(token) {
                return format!("{}{}", m.as_str(), traducir_digitos(&token[m.end()..]));
            }
            traducir_digitos(token)
        })
        .into_owned()
}

/// `1.234,56` → `1,234.56` y `1234,56` → `1234.56`. Lo ambiguo queda igual.
pub fn normalizar_moneda(texto: &str) -> String {
    let t = MONTO_EUROPEO.replace_all(texto, |c: &Captures| {
        let m = &c[0];
        let (entero, dec) = m.rsplit_once(',').expect("el patrón trae coma");
        format!("{}.{}", entero.replace('.', ","), dec)
    });
    DECIMAL_EUROPEO
        .replace_all(&t, |c: &Captures| c[0].replace(',', "."))
        .into_owned()
}

/// Valor contable → número: `(1,234.00)`, `1234-`, `1.234,56`, `B/. 100`.
pub fn numero_contable(valor: &str, multiplicador: f64) -> Option<f64> {
    let mut token = valor.trim().to_string();
    if token.is_empty() {
        return None;
    }
    token = sanear_numeros(&token, true).replace('−', "-");

    let mut negativo = false;
    if token.starts_with('(') && token.ends_with(')') && token.len() >= 2 {
        negativo = true;
        token = token[1..token.len() - 1].trim().to_string();
    }
    if let Some(sin) = token.strip_suffix('-') {
        negativo = true;
        token = sin.trim().to_string();
    }
    if let Some(sin) = token.strip_prefix('-') {
        negativo = true;
        token = sin.trim().to_string();
    }
    token = MONEDA.replace(&token, "").trim().to_string();
    token = NO_NUMERICO.replace_all(&token, "").replace(' ', "");
    token.retain(|c| !c.is_whitespace());
    if token.is_empty() {
        return None;
    }

    let tiene_coma = token.contains(',');
    let tiene_punto = token.contains('.');
    if tiene_coma && tiene_punto {
        if token.rfind(',') > token.rfind('.') {
            token = token.replace('.', "").replace(',', ".");
        } else {
            token = token.replace(',', "");
        }
    } else if tiene_coma {
        if token.matches(',').count() > 1 {
            token = token.replace(',', "");
        } else {
            let (izq, der) = token.split_once(',').expect("hay coma");
            token = match der.len() {
                1 | 2 => format!("{izq}.{der}"),
                3 if !izq.is_empty() => format!("{izq}{der}"),
                _ => token.replace(',', ""),
            };
        }
    } else if tiene_punto {
        if token.matches('.').count() > 1 {
            token = token.replace('.', "");
        } else {
            let (izq, der) = token.split_once('.').expect("hay punto");
            if der.len() == 3 && !izq.is_empty() {
                token = format!("{izq}{der}");
            }
        }
    }

    let mut numero: f64 = token.parse().ok()?;
    if negativo {
        numero = -numero;
    }
    let m = if multiplicador == 0.0 { 1.0 } else { multiplicador };
    Some(numero * m)
}

fn formatear_contable(valor: f64, crudo: &str) -> String {
    if let Some(c) = DECIMALES_FINALES.captures(crudo.trim()) {
        let decimales = c[1].len();
        return format!("{valor:.decimales$}");
    }
    if (valor - valor.trunc()).abs() < 1e-9 {
        return format!("{}", valor as i64);
    }
    format!("{valor:.2}")
}

/// `(1,000.00)` → `-1000.00`, `1,234-` → `-1234`.
pub fn normalizar_contables(texto: &str) -> String {
    if texto.is_empty() {
        return String::new();
    }
    CONTABLE
        .replace_all(texto, |c: &fancy_regex::Captures| {
            let crudo = &c[0];
            let candidato = crudo.trim();
            let es_contable = (candidato.starts_with('(') && candidato.ends_with(')'))
                || candidato.ends_with('-');
            if !es_contable {
                return crudo.to_string();
            }
            match numero_contable(candidato, 1.0) {
                Some(n) => formatear_contable(n, candidato),
                None => crudo.to_string(),
            }
        })
        .into_owned()
}

// ─────────────────────────────────────────────────────────────────────────────
// Identificaciones (KYC)
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pais {
    Panama,
    Mexico,
    Colombia,
}

impl Pais {
    pub fn desde(texto: &str) -> Option<Pais> {
        match texto.trim().to_ascii_lowercase().as_str() {
            "panama" | "panamá" | "pa" => Some(Pais::Panama),
            "mexico" | "méxico" | "mx" => Some(Pais::Mexico),
            "colombia" | "co" => Some(Pais::Colombia),
            _ => None,
        }
    }

    pub fn nombre(self) -> &'static str {
        match self {
            Pais::Panama => "panama",
            Pais::Mexico => "mexico",
            Pais::Colombia => "colombia",
        }
    }
}

/// Corrige letras confundibles SOLO en la parte numérica de los IDs conocidos.
/// Sin país, se prueban todos.
pub fn sanear_ids(texto: &str, pais: Option<Pais>) -> String {
    let todos = pais.is_none();
    let mut r = texto.to_string();
    if todos || pais == Some(Pais::Panama) {
        r = PA_CEDULA
            .replace_all(&r, |c: &Captures| {
                let (_, numero) = c[0].split_once('-').expect("cédula con guion");
                format!("{}-{}", &c[1], traducir_digitos(numero))
            })
            .into_owned();
        r = PA_RUC
            .replace_all(&r, |c: &Captures| {
                c[0].split('-').map(traducir_digitos).collect::<Vec<_>>().join("-")
            })
            .into_owned();
    }
    if todos || pais == Some(Pais::Mexico) {
        r = MX_CURP
            .replace_all(&r, |c: &Captures| {
                let m = &c[0];
                format!("{}{}{}", &m[..4], traducir_digitos(&m[4..10]), &m[10..])
            })
            .into_owned();
    }
    if todos || pais == Some(Pais::Colombia) {
        r = CO_NIT
            .replace_all(&r, |c: &Captures| {
                c[0].split('-').map(traducir_digitos).collect::<Vec<_>>().join("-")
            })
            .into_owned();
    }
    r
}

/// Adivina el país por los IDs que aparecen en el texto.
pub fn detectar_pais(texto: &str) -> Option<Pais> {
    if PA_BUSCAR.is_match(texto) {
        Some(Pais::Panama)
    } else if MX_BUSCAR.is_match(texto) {
        Some(Pais::Mexico)
    } else if CO_BUSCAR.is_match(texto) {
        Some(Pais::Colombia)
    } else {
        None
    }
}

/// La limpieza estándar que se aplica al texto de cualquier backend antes de
/// extraer campos: números, IDs y negativos contables.
pub fn limpiar(texto: &str, pais: Option<Pais>, contable: bool) -> String {
    let mut t = sanear_numeros(texto, false);
    t = sanear_ids(&t, pais.or_else(|| detectar_pais(&t)));
    if contable {
        t = normalizar_contables(&t);
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    // Los casos son los de tests/test_validators_remote_and_preprocess.py.

    #[test]
    fn corrige_digitos_ocr_en_moneda() {
        assert!(sanear_numeros("Total B/. 1O0,5O", false).contains("100,50"));
    }

    #[test]
    fn negativo_entre_parentesis_us() {
        assert!(normalizar_contables("Utilidad neta (1,000.00)").contains("-1000.00"));
    }

    #[test]
    fn negativo_entre_parentesis_eu() {
        assert!(normalizar_contables("Resultado del periodo (1.000,00)").contains("-1000.00"));
    }

    #[test]
    fn negativo_con_guion_final() {
        assert!(normalizar_contables("Pérdida neta 1,234-").contains("-1234"));
    }

    #[test]
    fn contable_con_multiplicador() {
        assert_eq!(numero_contable("(1,234.00)", 1000.0), Some(-1_234_000.0));
    }

    #[test]
    fn cedula_de_panama() {
        assert!(sanear_ids("Cliente: PE-1234S678", Some(Pais::Panama)).contains("PE-12345678"));
    }

    #[test]
    fn detecta_mexico_por_curp() {
        assert_eq!(detectar_pais("Documento CURP: GODE561231HDFRRN09"), Some(Pais::Mexico));
    }

    #[test]
    fn no_toca_palabras() {
        assert_eq!(sanear_numeros("Hola Isla Bonita", false), "Hola Isla Bonita");
        assert_eq!(sanear_numeros("what is known so far", false), "what is known so far");
        assert_eq!(sanear_numeros("SOS Bob ISO", false), "SOS Bob ISO");
        // Con forma de cifra o ID sí se corrige.
        assert_eq!(sanear_numeros("lO.5O", false), "10.50");
        assert_eq!(sanear_numeros("PE-l234", false), "PE-1234");
    }

    #[test]
    fn normaliza_moneda_latina() {
        assert_eq!(normalizar_moneda("1.234,56"), "1,234.56");
        assert_eq!(normalizar_moneda("total 1234,56"), "total 1234.56");
    }
}
