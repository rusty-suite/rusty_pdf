//! Intégration à l'explorateur de fichiers : lecteur PDF par défaut, clic droit « Ouvrir
//! avec Rusty PDF » et « Convertir en PDF » (types pris en charge par `convert`).
//!
//! Le mécanisme (registre de l'utilisateur sous Windows, fichiers `.desktop` sous Linux)
//! est dans le kit (`rusty_core::shell`) ; ce module décrit seulement ce que Rusty PDF
//! inscrit, avec des libellés dans la langue de l'utilisateur.

use crate::app::{APP_ID, APP_NAME};
use crate::convert;
use rusty_core::shell::{FileType, Verb};
use rusty_core::Lang;
use std::path::PathBuf;

/// Argument de ligne de commande : convertir les fichiers en PDF, à côté de chacun.
pub const CONVERT_ARG: &str = "--convert";

/// Argument de ligne de commande : fenêtre indépendante (un document de plus ouvert à côté
/// des autres) ; elle ne passe pas par l'instance unique.
pub const NEW_WINDOW_ARG: &str = "--new-window";

/// Ouvre une nouvelle fenêtre de Rusty PDF, vide ou avec `file`.
pub fn spawn_window(file: Option<&std::path::Path>) -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg(NEW_WINDOW_ARG);
    if let Some(f) = file {
        cmd.arg(f);
    }
    cmd.spawn().map(|_| ())
}

/// Ce que demande la ligne de commande (ou un second lancement transmis).
#[derive(Debug, Default, PartialEq)]
pub struct Request {
    /// Fichiers à ouvrir (PDF) ou à préparer dans la conversion.
    pub open: Vec<PathBuf>,
    /// Fichiers à convertir tout de suite en PDF à côté de l'original.
    pub convert: Vec<PathBuf>,
}

/// Lit les arguments : `--convert` s'applique aux fichiers qui le suivent.
pub fn parse_args(args: &[String]) -> Request {
    let mut req = Request::default();
    let mut converting = false;
    for a in args {
        if a == CONVERT_ARG {
            converting = true;
            continue;
        }
        let p = PathBuf::from(a);
        if !p.is_file() {
            continue;
        }
        if converting {
            req.convert.push(p);
        } else {
            req.open.push(p);
        }
    }
    req
}

/// Arguments transmis à l'instance déjà ouverte : chemins absolus (son dossier courant
/// n'est pas le nôtre), `--convert` conservé.
pub fn forward_args(req: &Request) -> Vec<String> {
    let abs = |p: &PathBuf| std::fs::canonicalize(p).map(strip_verbatim).unwrap_or_else(|_| p.clone()).display().to_string();
    let mut out: Vec<String> = req.open.iter().map(abs).collect();
    if !req.convert.is_empty() {
        out.push(CONVERT_ARG.into());
        out.extend(req.convert.iter().map(abs));
    }
    out
}

/// `canonicalize` donne `\\?\C:\…` sous Windows : forme courante, lisible par tous les outils.
fn strip_verbatim(p: PathBuf) -> PathBuf {
    let s = p.display().to_string();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => p,
    }
}

/// Types MIME Linux des extensions convertibles (menus de clic droit Dolphin).
fn mime_of(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "md" | "markdown" | "mdown" | "mkd" => "text/markdown",
        "txt" | "text" | "log" | "ini" | "cfg" | "conf" => "text/plain",
        "csv" => "text/csv",
        "tsv" => "text/tab-separated-values",
        "json" => "application/json",
        "xml" => "application/xml",
        "toml" => "application/toml",
        "yaml" | "yml" => "application/x-yaml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "bmp" => "image/bmp",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "tif" | "tiff" => "image/tiff",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "odt" => "application/vnd.oasis.opendocument.text",
        "rtf" => "application/rtf",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ods" => "application/vnd.oasis.opendocument.spreadsheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "odp" => "application/vnd.oasis.opendocument.presentation",
        "html" | "htm" => "text/html",
        _ => return None,
    })
}

/// Rusty PDF comme programme pour les fichiers PDF.
pub fn pdf_type(lang: &Lang) -> FileType {
    FileType {
        app_id: APP_ID.into(),
        app_name: APP_NAME.into(),
        description: lang.t("explorer.pdf_type"),
        extensions: vec![".pdf".into()],
        mime_types: vec!["application/pdf".into()],
    }
}

/// Clic droit « Ouvrir avec Rusty PDF » sur les PDF.
pub fn open_verb(lang: &Lang) -> Verb {
    Verb {
        key: "RustyPdfOpen".into(),
        label: lang.t("explorer.verb_open"),
        args: vec![],
        extensions: vec![".pdf".into()],
        mime_types: vec!["application/pdf".into()],
    }
}

/// Clic droit « Convertir en PDF » sur tous les types que Rusty PDF sait convertir.
pub fn convert_verb(lang: &Lang) -> Verb {
    let exts: Vec<&str> = convert::all_extensions().into_iter().filter(|e| *e != "pdf").collect();
    let mut mimes: Vec<String> = exts.iter().filter_map(|e| mime_of(e)).map(String::from).collect();
    mimes.sort();
    mimes.dedup();
    Verb {
        key: "RustyPdfConvert".into(),
        label: lang.t("explorer.verb_convert"),
        args: vec![CONVERT_ARG.into()],
        extensions: exts.iter().map(|e| format!(".{e}")).collect(),
        mime_types: mimes,
    }
}

fn exe() -> Option<PathBuf> {
    std::env::current_exe().ok()
}

/// Active ou retire une entrée ; renvoie l'erreur à afficher.
pub fn set_verb(verb: &Verb, on: bool) -> Result<(), String> {
    let r = if on { exe().ok_or_else(|| std::io::Error::other("exe")).and_then(|e| verb.register(&e)) } else { verb.unregister() };
    r.map_err(|e| e.to_string())
}

/// Demande à devenir le lecteur PDF par défaut.
pub fn request_default(lang: &Lang) -> Result<rusty_core::shell::DefaultRequest, String> {
    let exe = exe().ok_or("exe")?;
    pdf_type(lang).request_default(&exe).map_err(|e| e.to_string())
}

/// Au démarrage : réécrit les entrées actives avec l'emplacement actuel du programme
/// (application portable : le dossier a pu changer) et dans la langue en cours.
pub fn refresh(lang: &Lang, open: bool, convert: bool) {
    let Some(exe) = exe() else { return };
    let ft = pdf_type(lang);
    let mut results = vec![];
    if ft.is_registered() {
        results.push(ft.register(&exe));
    }
    if open {
        results.push(open_verb(lang).register(&exe));
    }
    if convert {
        results.push(convert_verb(lang).register(&exe));
    }
    for e in results.into_iter().filter_map(Result::err) {
        log::warn!("Intégration à l'explorateur : {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn convert_flag_applies_to_following_files() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b, c) = (dir.path().join("a.pdf"), dir.path().join("b.md"), dir.path().join("c.png"));
        for f in [&a, &b, &c] {
            std::fs::write(f, b"x").unwrap();
        }
        let s = |p: &PathBuf| p.display().to_string();
        let req = parse_args(&[s(&a), CONVERT_ARG.into(), s(&b), s(&c), "absent.txt".into()]);
        assert_eq!(req.open, vec![a.clone()]);
        assert_eq!(req.convert, vec![b.clone(), c.clone()]);
        // L'aller-retour par l'instance unique garde la répartition.
        let again = parse_args(&forward_args(&req));
        assert_eq!(again.open.len(), 1);
        assert_eq!(again.convert.len(), 2);
        assert!(!forward_args(&req).iter().any(|a| a.starts_with(r"\\?\")));
    }

    #[test]
    fn every_convertible_extension_has_a_mime_type() {
        for e in convert::all_extensions().into_iter().filter(|e| *e != "pdf") {
            assert!(mime_of(e).is_some(), "{e}");
        }
    }
}
