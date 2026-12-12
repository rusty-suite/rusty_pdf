//! Ressources de la machine (espace disque, mémoire, processeur) pour conseiller un
//! modèle au moment du téléchargement.

use super::catalog::{ModelInfo, MODELS};
use std::path::Path;

/// Marge laissée libre sur le disque après le téléchargement.
pub const DISK_MARGIN: u64 = 1 << 30;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Resources {
    /// Espace libre là où les modèles sont rangés (octets ; `None` : inconnu).
    pub free_disk: Option<u64>,
    /// Mémoire vive totale (octets ; `None` : inconnue).
    pub ram: Option<u64>,
    /// Cœurs logiques du processeur.
    pub cores: usize,
}

/// Convenance d'un modèle pour cette machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// Place, mémoire et processeur suffisants.
    Good,
    /// Il tient sur le disque, mais la mémoire ou le processeur sont justes : lent.
    Slow,
    /// Pas assez de place sur le disque : téléchargement impossible.
    NoSpace,
}

pub fn fit(m: &ModelInfo, r: &Resources) -> Fit {
    if r.free_disk.is_some_and(|f| f < m.size + DISK_MARGIN) {
        return Fit::NoSpace;
    }
    let ram_ok = r.ram.is_none_or(|ram| ram >= m.ram);
    if ram_ok && r.cores >= m.cores {
        Fit::Good
    } else {
        Fit::Slow
    }
}

/// Modèle conseillé : le plus complet qui convient bien ; sinon le plus léger qui tient
/// sur le disque ; `None` s'il n'y a de place pour aucun.
pub fn recommended(r: &Resources) -> Option<&'static ModelInfo> {
    MODELS.iter().rev().find(|m| fit(m, r) == Fit::Good).or_else(|| MODELS.iter().find(|m| fit(m, r) != Fit::NoSpace))
}

/// Lit les ressources (dossier des modèles : `dir`, ou son parent s'il n'existe pas encore).
pub fn probe(dir: &Path) -> Resources {
    let mut at = dir;
    while !at.exists() {
        match at.parent() {
            Some(p) => at = p,
            None => break,
        }
    }
    Resources { free_disk: free_disk(at), ram: total_ram(), cores: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) }
}

#[cfg(windows)]
fn free_disk(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut free = 0u64;
    // SAFETY : chemin terminé par un zéro ; seuls les pointeurs non nuls sont écrits.
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    (ok != 0).then_some(free)
}

#[cfg(windows)]
fn total_ram() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY : structure initialisée à zéro, taille renseignée comme l'exige l'API.
    let mut s: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    s.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    let ok = unsafe { GlobalMemoryStatusEx(&mut s) };
    (ok != 0).then_some(s.ullTotalPhys)
}

#[cfg(unix)]
fn free_disk(dir: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    // SAFETY : chaîne C valide, structure de sortie initialisée à zéro.
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    let ok = unsafe { libc::statvfs(c.as_ptr(), &mut s) };
    (ok == 0).then(|| s.f_bavail as u64 * s.f_frsize as u64)
}

#[cfg(unix)]
fn total_ram() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kb: u64 = text.lines().find_map(|l| l.strip_prefix("MemTotal:"))?.trim().trim_end_matches("kB").trim().parse().ok()?;
    Some(kb * 1024)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;

    fn res(disk_gib: u64, ram_gib: u64, cores: usize) -> Resources {
        Resources { free_disk: Some(disk_gib * GIB), ram: Some(ram_gib * GIB), cores }
    }

    #[test]
    fn a_strong_machine_gets_the_complete_model() {
        assert_eq!(recommended(&res(50, 16, 8)).map(|m| m.id), Some(MODELS[1].id));
    }

    #[test]
    fn little_memory_or_few_cores_gets_the_light_model() {
        assert_eq!(recommended(&res(50, 3, 8)).map(|m| m.id), Some(MODELS[0].id));
        assert_eq!(recommended(&res(50, 16, 2)).map(|m| m.id), Some(MODELS[0].id));
        assert_eq!(fit(&MODELS[1], &res(50, 3, 8)), Fit::Slow);
    }

    #[test]
    fn little_disk_space_limits_the_choice() {
        // 2 Gio libres : le complet (1,1 Go + 1 Gio de marge) ne tient pas.
        assert_eq!(fit(&MODELS[1], &res(2, 16, 8)), Fit::NoSpace);
        assert_eq!(recommended(&res(2, 16, 8)).map(|m| m.id), Some(MODELS[0].id));
        assert_eq!(recommended(&res(1, 16, 8)), None);
    }

    #[test]
    fn this_machine_can_be_probed() {
        let r = probe(&std::env::temp_dir().join("rusty_pdf_no_such_dir").join("models"));
        assert!(r.cores >= 1);
        assert!(r.free_disk.is_some());
        assert!(r.ram.is_some());
    }
}
