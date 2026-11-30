//! Séparer un PDF en plusieurs fichiers : toutes les N pages, une page par fichier,
//! selon des plages (« 1-3, 4-10, 11- »), ou avant chaque page sélectionnée.
//!
//! Module pur : il découpe des numéros de pages ; l'écran de séparation en fait des
//! projets enregistrés un par un.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub enum Mode {
    /// Un fichier toutes les `n` pages.
    EveryN(usize),
    /// Une page par fichier.
    Each,
    /// Une plage par fichier, séparées par des virgules (numéros à partir de 1).
    Ranges(String),
    /// Coupure avant chaque page sélectionnée (index à partir de 0).
    AtSelection(Vec<usize>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// Plage illisible (texte de la plage fautive).
    BadRange(String),
    /// Rien à séparer (aucune page, ou une seule partie).
    Nothing,
}

/// Parties : pour chacune, les index des pages (à partir de 0).
pub fn parts(count: usize, mode: &Mode) -> Result<Vec<Vec<usize>>, Error> {
    let all: Vec<usize> = (0..count).collect();
    let out: Vec<Vec<usize>> = match mode {
        Mode::EveryN(n) => all.chunks((*n).max(1)).map(|c| c.to_vec()).collect(),
        Mode::Each => all.iter().map(|i| vec![*i]).collect(),
        Mode::Ranges(text) => {
            let mut v = vec![];
            for item in text.split([',', ';']).map(str::trim).filter(|s| !s.is_empty()) {
                match crate::print::parse_range(item, count) {
                    Some(p) if !p.is_empty() => v.push(p),
                    _ => return Err(Error::BadRange(item.to_string())),
                }
            }
            v
        }
        Mode::AtSelection(cuts) => {
            let mut cuts: Vec<usize> = cuts.iter().copied().filter(|c| *c > 0 && *c < count).collect();
            cuts.sort_unstable();
            cuts.dedup();
            let mut v = vec![];
            let mut start = 0;
            for c in cuts.into_iter().chain(std::iter::once(count)) {
                v.push((start..c).collect());
                start = c;
            }
            v
        }
    };
    // Une seule partie n'est pas une séparation, sauf avec des plages (extraire une partie).
    let single = out.len() < 2 && !matches!(mode, Mode::Ranges(_));
    if count == 0 || single || out.is_empty() {
        return Err(Error::Nothing);
    }
    Ok(out)
}

/// Pages d'une partie, lisibles (« 1-3 », « 5 », « 1-2, 7 »).
pub fn describe(pages: &[usize]) -> String {
    let mut groups: Vec<(usize, usize)> = vec![];
    for &p in pages {
        match groups.last_mut() {
            Some((_, end)) if *end + 1 == p => *end = p,
            _ => groups.push((p, p)),
        }
    }
    groups.iter().map(|(a, b)| if a == b { format!("{}", a + 1) } else { format!("{}-{}", a + 1, b + 1) }).collect::<Vec<_>>().join(", ")
}

/// Fichiers produits : `<base>_01.pdf`, `<base>_02.pdf`… dans `dir`, sans jamais écraser
/// un fichier existant (suffixe « (2) » si besoin).
pub fn file_names(dir: &Path, base: &str, n: usize) -> Vec<PathBuf> {
    let width = n.to_string().len().max(2);
    (1..=n)
        .map(|i| {
            let stem = format!("{base}_{i:0width$}");
            let mut p = dir.join(format!("{stem}.pdf"));
            let mut k = 2;
            while p.exists() {
                p = dir.join(format!("{stem} ({k}).pdf"));
                k += 1;
            }
            p
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_n_and_each() {
        assert_eq!(parts(5, &Mode::EveryN(2)).unwrap(), vec![vec![0, 1], vec![2, 3], vec![4]]);
        assert_eq!(parts(3, &Mode::Each).unwrap().len(), 3);
        // Une seule partie : rien à séparer.
        assert_eq!(parts(2, &Mode::EveryN(5)), Err(Error::Nothing));
    }

    #[test]
    fn ranges() {
        let p = parts(10, &Mode::Ranges("1-3, 4-6; 9-".into())).unwrap();
        assert_eq!(p, vec![vec![0, 1, 2], vec![3, 4, 5], vec![8, 9]]);
        assert_eq!(parts(10, &Mode::Ranges("1-3, x".into())), Err(Error::BadRange("x".into())));
        // Une plage seule est permise (extraire une partie).
        assert_eq!(parts(10, &Mode::Ranges("2-4".into())).unwrap().len(), 1);
    }

    #[test]
    fn at_selection() {
        let p = parts(6, &Mode::AtSelection(vec![4, 2, 0, 9])).unwrap();
        assert_eq!(p, vec![vec![0, 1], vec![2, 3], vec![4, 5]]);
        assert_eq!(parts(6, &Mode::AtSelection(vec![0])), Err(Error::Nothing));
    }

    #[test]
    fn descriptions_and_names() {
        assert_eq!(describe(&[0, 1, 2, 4, 6, 7]), "1-3, 5, 7-8");
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("doc_01.pdf"), b"x").unwrap();
        let names = file_names(d.path(), "doc", 3);
        assert_eq!(names[0].file_name().unwrap(), "doc_01 (2).pdf");
        assert_eq!(names[2].file_name().unwrap(), "doc_03.pdf");
        assert_eq!(file_names(d.path(), "d", 120)[0].file_name().unwrap(), "d_001.pdf");
    }
}
