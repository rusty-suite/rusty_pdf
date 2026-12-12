//! Téléchargement sécurisé d'un modèle.
//!
//! - source unique et figée (`catalog::TRUSTED_PREFIX`, révision précise), HTTPS ;
//! - taille annoncée contrôlée, lecture arrêtée au-delà de la taille attendue ;
//! - somme SHA-256 calculée au fil de l'eau, fichier refusé et effacé s'il diffère ;
//! - écriture dans un fichier `.part`, renommé seulement une fois vérifié : un modèle
//!   présent sous son nom final est toujours complet ;
//! - annulable à tout moment (le `.part` est effacé).

use super::catalog::{ModelInfo, TRUSTED_PREFIX};
use super::Error;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

/// Avancement partagé avec l'interface.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub cancel: AtomicBool,
}

/// Chemin du modèle dans `dir`.
pub fn path(m: &ModelInfo, dir: &Path) -> PathBuf {
    dir.join(m.file)
}

/// Le modèle est-il présent (taille exacte) ? La somme est vérifiée au chargement.
pub fn installed(m: &ModelInfo, dir: &Path) -> bool {
    std::fs::metadata(path(m, dir)).is_ok_and(|md| md.len() == m.size)
}

/// Retire un modèle téléchargé.
pub fn remove(m: &ModelInfo, dir: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path(m, dir)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Somme SHA-256 d'un fichier (hexadécimal minuscule).
pub fn sha256_file(p: &Path, cancel: Option<&AtomicBool>) -> Result<String, Error> {
    let mut f = std::fs::File::open(p).map_err(|e| Error::Other(e.to_string()))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(Error::Cancelled);
        }
        let n = f.read(&mut buf).map_err(|e| Error::Other(e.to_string()))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Copie `reader` dans `out` en vérifiant taille et somme ; `progress` suit les octets.
fn copy_checked(mut reader: impl Read, out: &mut impl Write, m: &ModelInfo, progress: &Progress) -> Result<(), Error> {
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut total = 0u64;
    loop {
        if progress.cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let n = reader.read(&mut buf).map_err(|e| Error::Download(e.to_string()))?;
        if n == 0 {
            break;
        }
        total += n as u64;
        // Jamais plus que prévu : un serveur ne peut pas remplir le disque.
        if total > m.size {
            return Err(Error::Corrupt);
        }
        h.update(&buf[..n]);
        out.write_all(&buf[..n]).map_err(|e| Error::Other(e.to_string()))?;
        progress.done.store(total, Ordering::Relaxed);
    }
    if total != m.size || hex(&h.finalize()) != m.sha256 {
        return Err(Error::Corrupt);
    }
    Ok(())
}

/// Télécharge `m` dans `dir` ; renvoie le chemin du modèle vérifié.
pub fn download(m: &ModelInfo, dir: &Path, progress: &Progress) -> Result<PathBuf, Error> {
    if !m.url.starts_with(TRUSTED_PREFIX) {
        return Err(Error::Download("untrusted source".into()));
    }
    std::fs::create_dir_all(dir).map_err(|e| Error::Other(e.to_string()))?;
    let final_path = path(m, dir);
    let part = final_path.with_extension("part");
    let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(20)).timeout_read(Duration::from_secs(60)).build();
    let response = agent.get(m.url).call().map_err(|e| Error::Download(e.to_string()))?;
    if let Some(len) = response.header("Content-Length").and_then(|l| l.parse::<u64>().ok()) {
        if len != m.size {
            return Err(Error::Corrupt);
        }
    }
    let result = (|| {
        let mut out = std::io::BufWriter::new(std::fs::File::create(&part).map_err(|e| Error::Other(e.to_string()))?);
        copy_checked(response.into_reader(), &mut out, m, progress)?;
        out.flush().map_err(|e| Error::Other(e.to_string()))?;
        drop(out);
        std::fs::rename(&part, &final_path).map_err(|e| Error::Other(e.to_string()))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result.map(|_| final_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake(data: &[u8]) -> ModelInfo {
        let sha: String = hex(&Sha256::digest(data));
        ModelInfo {
            id: "t",
            name: "t",
            file: "t.gguf",
            url: "https://huggingface.co/x/resolve/0000000000000000000000000000000000000000/t.gguf",
            size: data.len() as u64,
            sha256: Box::leak(sha.into_boxed_str()),
            ram: 0,
            cores: 1,
            about_key: "",
            license: "",
        }
    }

    #[test]
    fn exact_bytes_pass_and_progress_is_reported() {
        let data = b"GGUF model bytes".repeat(1000);
        let m = fake(&data);
        let p = Progress::default();
        let mut out = Vec::new();
        assert_eq!(copy_checked(&data[..], &mut out, &m, &p), Ok(()));
        assert_eq!(out, data);
        assert_eq!(p.done.load(Ordering::Relaxed), data.len() as u64);
    }

    #[test]
    fn altered_truncated_or_oversized_files_are_refused() {
        let data = b"GGUF model bytes".repeat(1000);
        let m = fake(&data);
        let mut bad = data.clone();
        bad[10] ^= 1;
        let mut longer = data.clone();
        longer.push(0);
        for input in [&bad[..], &data[..data.len() - 1], &longer[..]] {
            let mut out = Vec::new();
            assert_eq!(copy_checked(input, &mut out, &m, &Progress::default()), Err(Error::Corrupt));
        }
    }

    #[test]
    fn cancel_stops_the_copy() {
        let data = vec![0u8; 10];
        let m = fake(&data);
        let p = Progress::default();
        p.cancel.store(true, Ordering::Relaxed);
        assert_eq!(copy_checked(&data[..], &mut Vec::new(), &m, &p), Err(Error::Cancelled));
    }

    #[test]
    fn untrusted_sources_are_never_contacted() {
        let mut m = fake(b"x");
        m.url = "http://example.com/t.gguf";
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(download(&m, dir.path(), &Progress::default()), Err(Error::Download(_))));
        assert!(!installed(&m, dir.path()));
    }

    #[test]
    fn file_hash_matches() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a");
        std::fs::write(&f, b"abc").unwrap();
        assert_eq!(sha256_file(&f, None).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
