//! Modèles de traduction proposés au téléchargement.
//!
//! Chaque entrée est figée : adresse HTTPS sur une **révision précise** du dépôt (pas
//! « main », qui peut changer), taille exacte et somme SHA-256 du fichier. Un fichier qui
//! ne correspond pas exactement est refusé (voir `download` et `engine`).
//!
//! Point d'extension : ajouter un modèle = ajouter une entrée (format GGUF, architecture
//! Qwen2 comprise par `engine`).

/// Modèle de langue téléchargeable.
#[derive(Debug, PartialEq, Eq)]
pub struct ModelInfo {
    /// Identifiant enregistré dans les paramètres.
    pub id: &'static str,
    /// Nom affiché (nom du modèle, identique dans toutes les langues).
    pub name: &'static str,
    /// Nom du fichier dans le dossier des modèles.
    pub file: &'static str,
    /// Adresse figée (révision du dépôt incluse).
    pub url: &'static str,
    /// Taille exacte du fichier, en octets.
    pub size: u64,
    /// Somme SHA-256 attendue (hexadécimal minuscule).
    pub sha256: &'static str,
    /// Mémoire vive conseillée pendant la traduction, en octets.
    pub ram: u64,
    /// Cœurs de processeur conseillés pour une vitesse confortable.
    pub cores: usize,
    /// Clé de langue de la description (qualité, vitesse).
    pub about_key: &'static str,
    pub license: &'static str,
}

const GIB: u64 = 1 << 30;

/// Du plus léger au plus complet.
///
/// Format des poids : uniquement ceux que le moteur calcule avec les instructions
/// vectorielles du processeur (Q8_0, Q4_K, Q6_K). Le fichier Q4_K_M du modèle 0.5B est
/// surtout en Q5_0 (sa largeur de 896 n'est pas un multiple de 256), environ 40 fois plus
/// lent ici : sa version Q8_0 est retenue (un peu plus grande, et plus fidèle).
pub const MODELS: &[ModelInfo] = &[
    ModelInfo {
        id: "qwen2.5-0.5b-q8",
        name: "Qwen2.5 0.5B",
        file: "qwen2.5-0.5b-instruct-q8_0.gguf",
        url: "https://huggingface.co/Qwen/Qwen2.5-0.5B-Instruct-GGUF/resolve/9217f5db79a29953eb74d5343926648285ec7e67/qwen2.5-0.5b-instruct-q8_0.gguf",
        size: 675_710_816,
        sha256: "ca59ca7f13d0e15a8cfa77bd17e65d24f6844b554a7b6c12e07a5f89ff76844e",
        ram: 2 * GIB,
        cores: 2,
        about_key: "translate.about_small",
        license: "Apache-2.0",
    },
    ModelInfo {
        id: "qwen2.5-1.5b-q4",
        name: "Qwen2.5 1.5B",
        file: "qwen2.5-1.5b-instruct-q4_k_m.gguf",
        url: "https://huggingface.co/Qwen/Qwen2.5-1.5B-Instruct-GGUF/resolve/91cad51170dc346986eccefdc2dd33a9da36ead9/qwen2.5-1.5b-instruct-q4_k_m.gguf",
        size: 1_117_320_736,
        sha256: "6a1a2eb6d15622bf3c96857206351ba97e1af16c30d7a74ee38970e434e9407e",
        ram: 4 * GIB,
        cores: 4,
        about_key: "translate.about_large",
        license: "Apache-2.0",
    },
];

/// Seule source acceptée pour un téléchargement.
pub const TRUSTED_PREFIX: &str = "https://huggingface.co/";

pub fn by_id(id: &str) -> Option<&'static ModelInfo> {
    MODELS.iter().find(|m| m.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_model_is_pinned_and_trusted() {
        for m in MODELS {
            assert!(m.url.starts_with(TRUSTED_PREFIX), "{}", m.id);
            assert!(m.url.ends_with(m.file), "{}", m.id);
            // Révision figée : un identifiant de commit de 40 caractères, jamais « main ».
            let rev = m.url.split("/resolve/").nth(1).and_then(|r| r.split('/').next()).unwrap_or("");
            assert_eq!(rev.len(), 40, "{}", m.id);
            assert!(rev.chars().all(|c| c.is_ascii_hexdigit()), "{}", m.id);
            assert_eq!(m.sha256.len(), 64, "{}", m.id);
            assert!(m.sha256.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()), "{}", m.id);
            assert_eq!(by_id(m.id), Some(m));
        }
    }
}
