//! Adaptado de Tlaku (MIT, ver LICENSE); recortado a los catálogos core y lhymicro.
//! Catálogos incluidos al compilar y su lectura.
//!
//! Formato de `locales/<idioma>/<crate>.txt`:
//!
//! ```text
//! # comentario
//! pipeline.import.no_paths = El archivo no contiene trayectorias
//! pipeline.import.long = Un texto largo puede seguir
//!     en las líneas siguientes, con sangría; se unen con un espacio.
//! ```
//!
//! `\n` es un salto de línea y `\\` una barra. `{{` y `}}` son llaves literales. Un archivo nuevo
//! se registra en [`CATALOGS`].

use crate::locale::Locale;
use std::collections::HashMap;
use std::sync::OnceLock;

/// `(crate de origen, español, inglés)`. Un archivo por crate: `pipeline` es `tlaku-pipeline`,
/// `desktop` es `apps/desktop/src-tauri`. Las claves del archivo empiezan con ese nombre.
pub const CATALOGS: &[(&str, &str, &str)] = &[
    (
        "core",
        include_str!("../locales/es/core.txt"),
        include_str!("../locales/en/core.txt"),
    ),
    (
        "lhymicro",
        include_str!("../locales/es/lhymicro.txt"),
        include_str!("../locales/en/lhymicro.txt"),
    ),
];

/// Una línea `clave = plantilla` ya leída.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub key: String,
    pub text: String,
    /// Línea (desde 1) donde empieza.
    pub line: usize,
}

/// Lee un archivo de catálogo. Devuelve las entradas y los problemas de formato encontrados
/// (líneas sin `=`, claves vacías); las pruebas exigen que no haya ninguno.
pub fn parse(src: &str) -> (Vec<Entry>, Vec<String>) {
    let mut entries: Vec<Entry> = Vec::new();
    let mut problems = Vec::new();
    for (i, raw) in src.lines().enumerate() {
        let n = i + 1;
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if raw.starts_with([' ', '\t']) {
            match entries.last_mut() {
                Some(last) => {
                    if !last.text.is_empty() {
                        last.text.push(' ');
                    }
                    last.text.push_str(&unescape(trimmed));
                }
                None => problems.push(format!("línea {n}: continuación sin entrada")),
            }
            continue;
        }
        match trimmed.split_once('=') {
            Some((key, text)) if !key.trim().is_empty() => entries.push(Entry {
                key: key.trim().to_string(),
                text: unescape(text.trim()),
                line: n,
            }),
            _ => problems.push(format!("línea {n}: se esperaba `clave = texto`")),
        }
    }
    (entries, problems)
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('n') => out.push('\n'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Fuente de un archivo de catálogo de un crate en un idioma.
pub fn source(l: Locale, krate: &str) -> Option<&'static str> {
    CATALOGS
        .iter()
        .find(|(c, ..)| *c == krate)
        .map(|(_, es, en)| match l {
            Locale::Es => *es,
            Locale::En => *en,
        })
}

fn map(l: Locale) -> &'static HashMap<String, String> {
    static ES: OnceLock<HashMap<String, String>> = OnceLock::new();
    static EN: OnceLock<HashMap<String, String>> = OnceLock::new();
    let cell = match l {
        Locale::Es => &ES,
        Locale::En => &EN,
    };
    cell.get_or_init(|| {
        let mut m = HashMap::new();
        for (krate, ..) in CATALOGS {
            let (entries, _) = parse(source(l, krate).unwrap_or(""));
            for e in entries {
                // Con una clave repetida gana la primera; la prueba de duplicados la delata.
                m.entry(e.key).or_insert(e.text);
            }
        }
        m
    })
}

/// Plantilla de `key` en el idioma `l`, si existe.
pub fn lookup(l: Locale, key: &str) -> Option<&'static str> {
    map(l).get(key).map(String::as_str)
}
