// Construction de Rusty PDF :
//  1. icône Windows depuis les PNG du logo de la charte (chaque taille dessinée nativement) ;
//  2. bibliothèque PDFium : l'archive officielle (bblanchon/pdfium-binaries, version
//     épinglée) est téléchargée une fois dans `vendor/pdfium/`, vérifiée par SHA-256, puis
//     intégrée au binaire. Le programme l'extrait au premier lancement (voir
//     src/engine/library.rs) : un seul fichier à distribuer, aucune installation.
//
// Hors ligne : déposer l'archive dans `vendor/pdfium/` (ou indiquer son dossier avec la
// variable RUSTY_PDF_PDFIUM_DIR) ; la somme de contrôle est toujours vérifiée.

use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};

/// Version de PDFium : doit correspondre à la fonctionnalité `pdfium_8125` de pdfium-render.
const PDFIUM_BUILD: &str = "8125";

/// (archive, SHA-256 de l'archive, fichier de la bibliothèque dans l'archive)
fn pdfium_archive(os: &str) -> Option<(&'static str, &'static str, &'static str)> {
    match os {
        "windows" => Some(("pdfium-win-x64.tgz", "9a964261760cff52570aabf038ab346d3a5034dd8b30d0d5fe8861235d356b8b", "bin/pdfium.dll")),
        "linux" => Some(("pdfium-linux-x64.tgz", "e1c3ce6e270cb5e0c20816b379ad9f2c1309972697c505f508de92bf5e7d6659", "lib/libpdfium.so")),
        _ => None,
    }
}

fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

fn fetch_pdfium(manifest: &Path, os: &str) {
    let Some((name, sha, member)) = pdfium_archive(os) else {
        panic!("Rusty PDF : pas de bibliothèque PDFium prévue pour le système « {os} »");
    };
    let dir = std::env::var_os("RUSTY_PDF_PDFIUM_DIR").map(PathBuf::from).unwrap_or_else(|| manifest.join("vendor").join("pdfium"));
    std::fs::create_dir_all(&dir).expect("dossier vendor/pdfium");
    let archive = dir.join(format!("{PDFIUM_BUILD}-{name}"));
    let valid = |p: &Path| std::fs::read(p).map(|d| sha256_hex(&d) == sha).unwrap_or(false);
    if !valid(&archive) {
        let url = format!("https://github.com/bblanchon/pdfium-binaries/releases/download/chromium/{PDFIUM_BUILD}/{name}");
        let tmp = archive.with_extension("part");
        let status = std::process::Command::new("curl").args(["-fsSL", "-o"]).arg(&tmp).arg(&url).status();
        if !matches!(status, Ok(s) if s.success()) {
            panic!("Rusty PDF : téléchargement de PDFium impossible ({url}). Déposez l'archive dans {}", dir.display());
        }
        if !valid(&tmp) {
            let _ = std::fs::remove_file(&tmp);
            panic!("Rusty PDF : somme SHA-256 de {name} incorrecte, archive refusée");
        }
        std::fs::rename(&tmp, &archive).expect("archive PDFium");
    }
    // Somme de la bibliothèque elle-même : le programme vérifie le fichier extrait avec elle.
    let data = std::fs::read(&archive).expect("lecture de l'archive PDFium");
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(&data[..]));
    let mut lib_sha = None;
    for entry in tar.entries().expect("archive PDFium") {
        let mut entry = entry.expect("entrée de l'archive PDFium");
        if entry.path().map(|p| p.to_string_lossy() == member).unwrap_or(false) {
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).expect("bibliothèque PDFium");
            lib_sha = Some(sha256_hex(&bytes));
            break;
        }
    }
    let lib_sha = lib_sha.unwrap_or_else(|| panic!("Rusty PDF : {member} absent de l'archive PDFium"));
    println!("cargo:rerun-if-changed={}", archive.display());
    println!("cargo:rerun-if-env-changed=RUSTY_PDF_PDFIUM_DIR");
    println!("cargo:rustc-env=RUSTY_PDF_PDFIUM_ARCHIVE={}", archive.display());
    println!("cargo:rustc-env=RUSTY_PDF_PDFIUM_MEMBER={member}");
    println!("cargo:rustc-env=RUSTY_PDF_PDFIUM_SHA={lib_sha}");
    println!("cargo:rustc-env=RUSTY_PDF_PDFIUM_BUILD={PDFIUM_BUILD}");
}

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    fetch_pdfium(&manifest, &os);

    #[cfg(target_os = "windows")]
    {
        let ico_path = "assets/img/icon.ico";
        let mut icon_dir = ico::IconDir::new(ico::ResourceType::Icon);
        for size in [256u32, 64, 48, 32, 24, 16] {
            let path = format!("assets/img/logo-app-{size}.png");
            println!("cargo:rerun-if-changed={path}");
            let img = image::open(&path).unwrap_or_else(|e| panic!("{path} : {e}")).to_rgba8();
            let icon = ico::IconImage::from_rgba_data(size, size, img.into_raw());
            icon_dir.add_entry(ico::IconDirEntry::encode(&icon).expect("encodage ICO"));
        }
        let mut file = std::fs::File::create(ico_path).expect("création de icon.ico");
        icon_dir.write(&mut file).expect("écriture de icon.ico");
        winresource::WindowsResource::new().set_icon(ico_path).compile().expect("ressources Windows");
    }
}
