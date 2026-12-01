//! Cache des pages rendues (textures egui).
//!
//! Les pages sont demandées au moteur à la taille où elles sont affichées, arrondie par
//! paliers (le zoom ne déclenche pas un rendu à chaque pixel). En attendant le bon palier,
//! la meilleure version déjà disponible est montrée, puis remplacée. Seules les pages
//! visibles sont demandées, et le cache est borné en mémoire (les moins récentes sortent).

use crate::engine::{Engine, Rendered, Reply};
use crate::geometry::Rotation;
use crate::model::{ImageData, SourceId};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Key {
    src: SourceId,
    index: u16,
    rotation: Rotation,
    width: u32,
    /// Empreinte des objets d'origine masqués (contenu modifié) : autre rendu.
    hidden: u64,
}

/// Mémoire maximale des pages rendues (octets RVBA).
const BUDGET: usize = 384 * 1024 * 1024;
/// Rendus demandés en même temps : garde la file du moteur courte (pages visibles d'abord).
const MAX_PENDING: usize = 4;

#[derive(Default)]
pub struct Thumbs {
    pages: HashMap<Key, (egui::TextureHandle, u64)>,
    pending: HashMap<Key, Reply<Rendered>>,
    failed: std::collections::HashSet<Key>,
    images: HashMap<u64, egui::TextureHandle>,
    frame: u64,
    bytes: usize,
}

/// Palier de largeur : multiple de 128 px jusqu'à 1024, puis de 512 px (4096 au plus).
fn bucket(px: f32) -> u32 {
    let px = px.clamp(64.0, 4096.0) as u32;
    let step = if px <= 1024 { 128 } else { 512 };
    px.div_ceil(step) * step
}

impl Thumbs {
    /// Texture de la page, demandée si besoin. Renvoie la meilleure version disponible.
    pub fn page(&mut self, ctx: &egui::Context, engine: &Engine, src: SourceId, index: u16, rotation: Rotation, width_px: f32, hidden: &[u32]) -> Option<egui::TextureHandle> {
        let hidden_key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            hidden.hash(&mut h);
            if hidden.is_empty() { 0 } else { h.finish() }
        };
        let key = Key { src, index, rotation, width: bucket(width_px), hidden: hidden_key };
        let frame = self.frame;
        if let Some((tex, used)) = self.pages.get_mut(&key) {
            *used = frame;
            return Some(tex.clone());
        }
        if !self.pending.contains_key(&key) && !self.failed.contains(&key) && self.pending.len() < MAX_PENDING {
            self.pending.insert(key, engine.render(src, index, key.width, rotation, hidden.to_vec()));
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(30));
        // En attendant : la plus proche des versions déjà rendues de cette page.
        self.pages.iter_mut().filter(|(k, _)| k.src == src && k.index == index && k.rotation == rotation && k.hidden == hidden_key).min_by_key(|(k, _)| k.width.abs_diff(key.width)).map(
            |(_, (tex, used))| {
                *used = frame;
                tex.clone()
            },
        )
    }

    /// Texture d'une image insérée (créée une fois).
    pub fn image(&mut self, ctx: &egui::Context, img: &ImageData) -> egui::TextureHandle {
        self.images
            .entry(img.uid)
            .or_insert_with(|| {
                // Aperçu réduit (voir `ImageData::preview`) : jamais l'image complète.
                let size = [img.preview.width() as usize, img.preview.height() as usize];
                ctx.load_texture(format!("img-{}", img.uid), egui::ColorImage::from_rgba_unmultiplied(size, img.preview.as_raw()), egui::TextureOptions::LINEAR)
            })
            .clone()
    }

    /// À appeler une fois par image : récupère les rendus terminés, libère la mémoire.
    pub fn poll(&mut self, ctx: &egui::Context) {
        self.frame += 1;
        let done: Vec<Key> = self
            .pending
            .iter()
            .filter_map(|(k, rx)| rx.try_recv().ok().map(|r| (k, r)))
            .map(|(k, r)| {
                match r {
                    Ok(rendered) => {
                        let bytes = rendered.image.pixels.len() * 4;
                        let tex = ctx.load_texture(format!("page-{}-{}-{}", k.src, k.index, k.width), rendered.image, egui::TextureOptions::LINEAR);
                        self.bytes += bytes;
                        self.pages.insert(*k, (tex, self.frame));
                    }
                    Err(_) => {
                        self.failed.insert(*k);
                    }
                }
                *k
            })
            .collect();
        for k in done {
            self.pending.remove(&k);
        }
        // Rendus abandonnés (canal fermé) : retirés pour pouvoir être redemandés.
        self.pending.retain(|_, rx| !matches!(rx.try_recv(), Err(std::sync::mpsc::TryRecvError::Disconnected)));
        while self.bytes > BUDGET {
            let Some(oldest) = self.pages.iter().min_by_key(|(_, (_, used))| *used).map(|(k, _)| *k) else {
                break;
            };
            if let Some((tex, _)) = self.pages.remove(&oldest) {
                let [w, h] = tex.size();
                self.bytes = self.bytes.saturating_sub(w * h * 4);
            }
        }
    }

    /// Un document source a été fermé ou remplacé.
    pub fn forget(&mut self, src: SourceId) {
        self.pages.retain(|k, _| k.src != src);
        self.pending.retain(|k, _| k.src != src);
        self.failed.retain(|k| k.src != src);
        self.bytes = self.pages.values().map(|(t, _)| t.size()[0] * t.size()[1] * 4).sum();
    }

    pub fn busy(&self) -> bool {
        !self.pending.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::bucket;

    #[test]
    fn buckets_limit_rerenders() {
        assert_eq!(bucket(10.0), 128);
        assert_eq!(bucket(129.0), 256);
        assert_eq!(bucket(1500.0), 1536);
        assert_eq!(bucket(99999.0), 4096);
    }
}
