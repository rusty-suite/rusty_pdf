//! Bibliothèque PDFium intégrée : extraite au premier lancement dans le dossier de
//! données (`pdfium/<version>/`), vérifiée par SHA-256 à chaque démarrage, puis chargée.
//!
//! Un fichier abîmé ou remplacé est détecté et réextrait ; aucune bibliothèque du
//! système n'est utilisée (version maîtrisée, même rendu partout).

use pdfium_render::prelude::*;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};

/// Archive officielle de PDFium, intégrée par build.rs.
static ARCHIVE: &[u8] = include_bytes!(env!("RUSTY_PDF_PDFIUM_ARCHIVE"));
const MEMBER: &str = env!("RUSTY_PDF_PDFIUM_MEMBER");
const SHA256: &str = env!("RUSTY_PDF_PDFIUM_SHA");
pub const BUILD: &str = env!("RUSTY_PDF_PDFIUM_BUILD");

fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// Chemin de la bibliothèque extraite pour cette version.
fn library_path(data_dir: &Path) -> PathBuf {
    let name = Path::new(MEMBER).file_name().map(|n| n.to_os_string()).unwrap_or_default();
    data_dir.join("pdfium").join(BUILD).join(name)
}

/// Extrait la bibliothèque si elle manque ou ne correspond pas à la somme attendue.
fn ensure_extracted(data_dir: &Path) -> Result<PathBuf, String> {
    let path = library_path(data_dir);
    if std::fs::read(&path).map(|d| sha256_hex(&d) == SHA256).unwrap_or(false) {
        return Ok(path);
    }
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(ARCHIVE));
    let mut bytes = None;
    for entry in tar.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        if entry.path().map(|p| p.to_string_lossy() == MEMBER).unwrap_or(false) {
            let mut b = Vec::new();
            entry.read_to_end(&mut b).map_err(|e| e.to_string())?;
            bytes = Some(b);
            break;
        }
    }
    let bytes = bytes.ok_or_else(|| format!("{MEMBER} absent de l'archive intégrée"))?;
    if sha256_hex(&bytes) != SHA256 {
        return Err("somme SHA-256 de PDFium incorrecte".into());
    }
    let dir = path.parent().ok_or("dossier PDFium")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    // Écriture atomique : un lancement interrompu ne laisse pas de bibliothèque tronquée.
    // Fichier temporaire propre au processus : deux fenêtres lancées ensemble ne se gênent pas.
    let tmp = path.with_extension(format!("part{}", std::process::id()));
    std::fs::write(&tmp, &bytes).map_err(|e| e.to_string())?;
    if let Err(e) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        // Une autre fenêtre l'a écrite (et peut-être déjà chargée) entre-temps : on la garde.
        if !std::fs::read(&path).map(|d| sha256_hex(&d) == SHA256).unwrap_or(false) {
            return Err(e.to_string());
        }
    }
    // Anciennes versions : supprimées (une seule bibliothèque gardée).
    if let Ok(entries) = std::fs::read_dir(data_dir.join("pdfium")) {
        for e in entries.flatten() {
            if e.file_name() != BUILD {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    Ok(path)
}

/// Charge PDFium. L'instance vit jusqu'à la fin du programme (les documents ouverts
/// en dépendent), d'où la référence `'static`.
pub fn load(data_dir: &Path) -> Result<&'static Pdfium, String> {
    let path = ensure_extracted(data_dir)?;
    let bindings = Pdfium::bind_to_library(&path).map_err(|e| format!("PDFium : {e}"))?;
    Ok(Box::leak(Box::new(Pdfium::new(bindings))))
}
