//! Documents bureautiques → PDF avec LibreOffice (s'il est installé).
//!
//! LibreOffice est lancé sans fenêtre (`--headless --convert-to pdf`) avec un profil
//! utilisateur temporaire : une instance déjà ouverte par l'utilisateur ne bloque pas la
//! conversion et ses réglages ne sont jamais modifiés.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Emplacement de `soffice`, ou `None` si LibreOffice est introuvable.
pub fn find_soffice() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = vec![];
    if cfg!(windows) {
        for var in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(dir) = std::env::var_os(var) {
                candidates.push(PathBuf::from(dir).join("LibreOffice").join("program").join("soffice.exe"));
            }
        }
    } else {
        candidates.extend(["/usr/bin/soffice", "/usr/bin/libreoffice", "/usr/local/bin/soffice", "/opt/libreoffice/program/soffice", "/snap/bin/libreoffice"].map(PathBuf::from));
    }
    if let Some(found) = candidates.into_iter().find(|p| p.is_file()) {
        return Some(found);
    }
    // Sinon, dans le PATH.
    let name = if cfg!(windows) { "soffice.exe" } else { "soffice" };
    std::env::var_os("PATH").and_then(|paths| std::env::split_paths(&paths).map(|d| d.join(name)).find(|p| p.is_file()))
}

/// Convertit `input` et renvoie les octets du PDF produit.
pub fn convert(soffice: &Path, input: &Path) -> Result<Vec<u8>, String> {
    let work = std::env::temp_dir().join(format!("rusty_pdf_office_{}", std::process::id()));
    let out = work.join("out");
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let profile = work.join("profile");
    // URL file:/// du profil : barres obliques, même sous Windows.
    let profile_url = format!("file:///{}", profile.display().to_string().replace('\\', "/").trim_start_matches('/'));
    let mut cmd = Command::new(soffice);
    cmd.arg(format!("-env:UserInstallation={profile_url}")).args(["--headless", "--norestore", "--convert-to", "pdf", "--outdir"]).arg(&out).arg(input);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW : pas de console qui clignote.
        cmd.creation_flags(0x0800_0000);
    }
    let result = cmd.output().map_err(|e| e.to_string());
    let produced = input.file_stem().map(|s| out.join(s).with_extension("pdf"));
    let bytes = produced.as_ref().and_then(|p| std::fs::read(p).ok());
    let _ = std::fs::remove_dir_all(&work);
    match (result, bytes) {
        (_, Some(b)) => Ok(b),
        (Ok(o), None) => Err(String::from_utf8_lossy(&o.stderr).trim().to_string()),
        (Err(e), None) => Err(e),
    }
}
