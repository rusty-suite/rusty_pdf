//! Impression.
//!
//! Le document est d'abord assemblé (éléments ajoutés compris), puis :
//!  - Windows : boîte d'impression native (imprimante, copies, pages, préférences du
//!    pilote), chaque page est rendue par PDFium à la résolution de l'imprimante (300 ppp
//!    au plus) et envoyée par GDI, tournée si besoin pour remplir la feuille ;
//!  - Linux : le PDF est confié à CUPS (`lp`), qui sait l'imprimer directement.
//!
//! Tout se passe sur un fil à part : la fenêtre reste réactive pendant l'impression.

#[cfg(windows)]
mod windows;

use crate::engine::Engine;
use crate::geometry::Fit;
use serde::{Deserialize, Serialize};
use std::sync::mpsc::{self, Receiver};

/// Réglages choisis dans l'aperçu avant impression.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PrintOptions {
    /// Ajuster à la zone imprimable (sinon taille réelle, centrée).
    pub fit: Fit,
    /// Tourner une page en largeur pour remplir une feuille en hauteur (et l'inverse).
    pub auto_rotate: bool,
    /// Linux : imprimante choisie (`None` = imprimante par défaut).
    #[serde(skip)]
    pub printer: Option<String>,
    /// Linux : nombre de copies et pages (« 1-3,5 ») ; sous Windows, la boîte native les demande.
    #[serde(skip)]
    pub copies: u32,
    #[serde(skip)]
    pub range: String,
}

impl Default for PrintOptions {
    fn default() -> Self {
        PrintOptions { fit: Fit::Contain, auto_rotate: true, printer: None, copies: 1, range: String::new() }
    }
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Done {
        pages: usize,
    },
    /// Boîte d'impression fermée sans imprimer (Windows ; CUPS n'a pas de boîte à fermer).
    #[cfg_attr(not(windows), allow(dead_code))]
    Cancelled,
    Failed(String),
}

/// Imprime le PDF `bytes` (déjà assemblé). Le résultat arrive sur le canal renvoyé.
pub fn print(engine: Engine, bytes: Vec<u8>, title: String, options: PrintOptions) -> Receiver<Outcome> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(run(&engine, bytes, &title, &options));
    });
    rx
}

#[cfg(windows)]
fn run(engine: &Engine, bytes: Vec<u8>, title: &str, options: &PrintOptions) -> Outcome {
    let info = match engine.open_bytes(title.to_string(), None, bytes).recv() {
        Ok(Ok(info)) => info,
        Ok(Err(crate::engine::EngineError::Failed(e))) => return Outcome::Failed(e),
        _ => return Outcome::Failed("PDF illisible".into()),
    };
    let outcome = windows::print(engine, &info, title, options);
    engine.close(info.id);
    outcome
}

#[cfg(not(windows))]
fn run(_engine: &Engine, bytes: Vec<u8>, title: &str, options: &PrintOptions) -> Outcome {
    let file = std::env::temp_dir().join(format!("rusty_pdf_print_{}.pdf", std::process::id()));
    if let Err(e) = std::fs::write(&file, &bytes) {
        return Outcome::Failed(e.to_string());
    }
    let mut cmd = std::process::Command::new("lp");
    if let Some(p) = options.printer.as_deref().filter(|p| !p.is_empty()) {
        cmd.args(["-d", p]);
    }
    cmd.args(["-n", &options.copies.max(1).to_string(), "-t", title]);
    if !options.range.trim().is_empty() {
        cmd.args(["-P", options.range.trim()]);
    }
    cmd.args(["-o", if options.fit == Fit::Contain { "fit-to-page" } else { "scaling=100" }]);
    let out = cmd.arg(&file).output();
    let _ = std::fs::remove_file(&file);
    match out {
        Ok(o) if o.status.success() => Outcome::Done { pages: 0 },
        Ok(o) => Outcome::Failed(String::from_utf8_lossy(&o.stderr).trim().to_string()),
        Err(e) => Outcome::Failed(format!("lp : {e}")),
    }
}

/// Imprimantes connues de CUPS (Linux). Sous Windows, la boîte native les propose.
pub fn printers() -> Vec<String> {
    if cfg!(windows) {
        return vec![];
    }
    let Ok(out) = std::process::Command::new("lpstat").arg("-e").output() else {
        return vec![];
    };
    String::from_utf8_lossy(&out.stdout).lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
}

/// Pages d'une plage « 1-3,5 » (numéros à partir de 1), bornées à `count`. Vide = toutes.
pub fn parse_range(range: &str, count: usize) -> Option<Vec<usize>> {
    if range.trim().is_empty() {
        return Some((0..count).collect());
    }
    let mut pages = vec![];
    for part in range.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => (a.trim().parse::<usize>().ok()?, if b.trim().is_empty() { count } else { b.trim().parse::<usize>().ok()? }),
            None => {
                let n = part.parse::<usize>().ok()?;
                (n, n)
            }
        };
        if a == 0 || a > b {
            return None;
        }
        pages.extend((a..=b.min(count)).map(|n| n - 1));
    }
    Some(pages)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_ranges() {
        assert_eq!(parse_range("", 3), Some(vec![0, 1, 2]));
        assert_eq!(parse_range("1-2, 5", 10), Some(vec![0, 1, 4]));
        assert_eq!(parse_range("3-", 4), Some(vec![2, 3]));
        assert_eq!(parse_range("2-9", 3), Some(vec![1, 2]));
        assert_eq!(parse_range("0", 3), None);
        assert_eq!(parse_range("a", 3), None);
    }
}
