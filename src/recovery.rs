//! Copies de récupération : pendant qu'un document a des modifications non enregistrées,
//! une copie complète (PDF assemblé) est écrite régulièrement dans le dossier de données.
//!
//! Le fichier d'origine n'est jamais touché : seul « Enregistrer » l'écrit. Après un
//! plantage, une coupure ou une fermeture forcée, la copie est proposée au lancement
//! suivant. Elle est supprimée dès que le document est enregistré ou fermé sans
//! enregistrer (choix explicite de l'utilisateur).

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Intervalle par défaut entre deux copies, en secondes.
pub const DEFAULT_INTERVAL: u32 = 30;
/// Bornes de l'intervalle réglable.
pub const INTERVAL_RANGE: std::ops::RangeInclusive<u32> = 10..=600;

/// Description d'une copie (fichier `<id>.toml` à côté de `<id>.pdf`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    #[serde(skip)]
    pub id: String,
    /// Processus (fenêtre) qui écrit la copie : tant qu'il tourne, la copie n'est pas
    /// proposée par une autre fenêtre. 0 = copie d'une version précédente.
    #[serde(default)]
    pub pid: u32,
    /// Fichier d'origine (`None` pour un nouveau document).
    pub original: Option<PathBuf>,
    /// Nom affiché du document.
    pub title: String,
    /// Date de la copie, lisible (« 30.11.2026 09:41 »).
    pub saved_at: String,
}

pub fn dir(work_dir: &Path) -> PathBuf {
    work_dir.join("recovery")
}

fn paths(work_dir: &Path, id: &str) -> (PathBuf, PathBuf) {
    let d = dir(work_dir);
    (d.join(format!("{id}.pdf")), d.join(format!("{id}.toml")))
}

/// Identifiant d'une session de travail sur un document (unique, triable par date).
pub fn new_id() -> String {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    format!("{}-{}", t.as_secs(), t.subsec_nanos())
}

/// Chemin du PDF d'une copie.
pub fn pdf_path(work_dir: &Path, id: &str) -> PathBuf {
    paths(work_dir, id).0
}

/// Écrit la copie : le PDF d'abord, puis sa description (une copie n'est listée que
/// lorsque son PDF est complet). Écritures atomiques.
pub fn write(work_dir: &Path, id: &str, entry: &Entry, pdf: &[u8]) -> Result<(), String> {
    let (pdf_path, meta_path) = paths(work_dir, id);
    crate::engine::write_atomic(&pdf_path, pdf)?;
    let text = toml::to_string(entry).map_err(|e| e.to_string())?;
    let tmp = meta_path.with_extension("toml.part");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &meta_path).map_err(|e| e.to_string())
}

/// Supprime une copie (sans erreur si elle n'existe pas).
pub fn remove(work_dir: &Path, id: &str) {
    let (pdf, meta) = paths(work_dir, id);
    let _ = std::fs::remove_file(meta);
    let _ = std::fs::remove_file(pdf);
}

/// Copies présentes, la plus récente d'abord. Une description sans PDF est ignorée.
pub fn list(work_dir: &Path) -> Vec<Entry> {
    let Ok(read) = std::fs::read_dir(dir(work_dir)) else {
        return vec![];
    };
    let mut entries: Vec<Entry> = read
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("toml") {
                return None;
            }
            let id = path.file_stem()?.to_string_lossy().to_string();
            if !pdf_path(work_dir, &id).is_file() {
                return None;
            }
            let mut entry: Entry = toml::from_str(&std::fs::read_to_string(&path).ok()?).ok()?;
            entry.id = id;
            Some(entry)
        })
        .collect();
    entries.sort_by(|a, b| b.id.cmp(&a.id));
    entries
}

/// Copies à proposer : celles dont la fenêtre n'est plus ouverte (fermée, plantée).
pub fn list_orphans(work_dir: &Path) -> Vec<Entry> {
    let me = std::process::id();
    list(work_dir).into_iter().filter(|e| e.pid == 0 || e.pid == me || !process_alive(e.pid)).collect()
}

/// true si le processus `pid` tourne encore. Windows : lecture directe par l'API (aucun
/// programme lancé : l'ancien appel à `tasklist` faisait réagir les antivirus).
pub fn process_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
        use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
        // SAFETY : poignée ouverte puis fermée ici ; aucune autre ressource.
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h == 0 {
                return false;
            }
            let mut code = 0u32;
            let ok = GetExitCodeProcess(h, &mut code) != 0;
            CloseHandle(h);
            ok && code == STILL_ACTIVE as u32
        }
    }
    #[cfg(not(windows))]
    {
        Path::new(&format!("/proc/{pid}")).exists()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_of_open_windows_are_not_offered() {
        let d = tempfile::tempdir().unwrap();
        let mine = Entry { id: String::new(), pid: std::process::id(), original: None, title: "a".into(), saved_at: String::new() };
        write(d.path(), &new_id(), &mine, b"%PDF-a").unwrap();
        // Processus inexistant (copie orpheline) : proposée.
        let orphan = Entry { pid: u32::MAX - 7, title: "b".into(), ..mine.clone() };
        write(d.path(), &new_id(), &orphan, b"%PDF-b").unwrap();
        assert!(process_alive(std::process::id()));
        assert!(!process_alive(u32::MAX - 7));
        assert_eq!(list_orphans(d.path()).len(), 2);
    }

    #[test]
    fn write_list_remove() {
        let d = tempfile::tempdir().unwrap();
        let e = Entry { id: String::new(), pid: 0, original: Some(PathBuf::from("contrat.pdf")), title: "contrat.pdf".into(), saved_at: "30.11.2026 09:41".into() };
        let (a, b) = ("100-1".to_string(), "200-1".to_string());
        write(d.path(), &a, &e, b"%PDF-a").unwrap();
        write(d.path(), &b, &Entry { title: "autre".into(), ..e.clone() }, b"%PDF-b").unwrap();
        let l = list(d.path());
        assert_eq!(l.len(), 2);
        // Plus récente d'abord.
        assert_eq!(l[0].id, b);
        assert_eq!(l[1].original, Some(PathBuf::from("contrat.pdf")));
        assert_eq!(std::fs::read(pdf_path(d.path(), &a)).unwrap(), b"%PDF-a");
        remove(d.path(), &a);
        assert_eq!(list(d.path()).len(), 1);
    }

    #[test]
    fn description_without_pdf_is_ignored() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir(d.path())).unwrap();
        std::fs::write(dir(d.path()).join("1-1.toml"), "title = \"x\"\nsaved_at = \"\"\n").unwrap();
        assert!(list(d.path()).is_empty());
        assert!(list(&d.path().join("absent")).is_empty());
    }
}
