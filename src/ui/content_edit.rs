//! Outil « Modifier le contenu » : changer les textes et images d'origine d'un PDF ouvert.
//!
//! Mode : l'outil reste actif jusqu'à un nouveau clic sur son bouton.
//!
//! Survol : le texte (par ligne) ou l'image d'origine sous la souris est encadré. Clic :
//! - texte : remplacé par une zone de texte équivalente (même place, police proche, même
//!   taille et couleur), aussitôt en saisie ;
//! - image : remplacée par une image ajoutée (mêmes pixels), à déplacer, redimensionner
//!   ou supprimer.
//!
//! L'objet d'origine est masqué (`PageRef::hidden`, voir `engine::content`) dans la même
//! étape d'annulation : Ctrl+Z rend la page telle qu'elle était.
//!
//! Limite : page gardée dans son orientation d'origine (une page tournée par l'utilisateur
//! afficherait le texte remplacé dans le mauvais sens). Le changement de format est géré.

use super::page_view::PageGeom;
use super::text_edit;
use crate::app::App;
use crate::engine::{ContentItem, ContentKind, Reply};
use crate::fonts::{self, Family, FontKey};
use crate::geometry::{self, Rect, Rotation};
use crate::model::{Align, Color, ImageData, Overlay, PageRef, PageSource, SourceId, SourceInfo};
use crate::richtext::{RichText, RunStyle};
use rusty_ui::{tokens as tk, Tone};
use std::collections::HashMap;
use std::sync::Arc;

/// Contenus d'origine déjà lus (par page source) et lectures en cours.
#[derive(Default)]
pub struct ContentState {
    lists: HashMap<(SourceId, u16), Vec<ContentItem>>,
    pending: HashMap<(SourceId, u16), Reply<Vec<ContentItem>>>,
    image: Option<PendingImage>,
}

/// Image d'origine demandée au moteur, posée à son arrivée.
struct PendingImage {
    page_uid: u64,
    objects: Vec<u32>,
    rect: Rect,
    rx: Reply<Vec<u8>>,
}

/// Page source modifiable (page d'un PDF, orientation d'origine).
fn source_of(page: &PageRef) -> Option<(SourceId, u16)> {
    match page.source {
        PageSource::Pdf { src, index } if page.rotation == Rotation::R0 => Some((src, index)),
        _ => None,
    }
}

/// Rectangle d'un élément d'origine dans la page affichée (points), et échelle appliquée
/// au contenu (page dans un autre format : contenu réduit et centré).
fn item_rect(page: &PageRef, sources: &[SourceInfo], r: [f32; 4]) -> (Rect, f32) {
    let (nw, nh) = page.natural_size(sources);
    let (cx, cy, s) = match page.size {
        Some((w, h)) => {
            let (s, dx, dy) = geometry::fit_into(nw, nh, w, h, page.fit);
            (dx, dy, s)
        }
        None => (0.0, 0.0, 1.0),
    };
    (Rect::new(cx + r[0] * nw * s, cy + r[1] * nh * s, r[2] * nw * s, r[3] * nh * s), s)
}

/// Élément d'origine sous le point `p` (le plus petit qui le contient), pas encore modifié.
fn item_at<'a>(page: &PageRef, items: &'a [ContentItem], sources: &[SourceInfo], p: (f32, f32)) -> Option<&'a ContentItem> {
    items
        .iter()
        .filter(|it| !it.objects.iter().all(|o| page.hidden.contains(o)))
        .filter(|it| {
            let (r, _) = item_rect(page, sources, it.rect);
            // Un peu de marge : les lignes de texte sont fines.
            Rect::new(r.x - 1.5, r.y - 1.5, r.w + 3.0, r.h + 3.0).contains(p.0, p.1)
        })
        .min_by(|a, b| (a.rect[2] * a.rect[3]).total_cmp(&(b.rect[2] * b.rect[3])))
}

/// Contenu de la page (demandé au moteur la première fois).
fn items_of(app: &mut App, key: (SourceId, u16)) -> Option<Vec<ContentItem>> {
    if let Some(list) = app.viewer.content.lists.get(&key) {
        return Some(list.clone());
    }
    if !app.viewer.content.pending.contains_key(&key) {
        let rx = app.engine.content(key.0, key.1);
        app.viewer.content.pending.insert(key, rx);
    }
    None
}

/// Survol avec l'outil : encadre l'élément modifiable sous la souris.
pub fn hover(app: &mut App, ui: &egui::Ui, i: usize, geom: PageGeom, p: (f32, f32)) {
    hover_with(app, ui, i, geom, p, ("content.edit_text", "content.edit_image"), tk::ACCENT_RUST);
}

/// Survol avec la gomme « contenu » : encadre en rouge ce qui serait effacé.
pub fn hover_erase(app: &mut App, ui: &egui::Ui, i: usize, geom: PageGeom, p: (f32, f32)) {
    hover_with(app, ui, i, geom, p, ("content.erase_text", "content.erase_image"), tk::DANGER);
}

fn hover_with(app: &mut App, ui: &egui::Ui, i: usize, geom: PageGeom, p: (f32, f32), tips: (&str, &str), color: egui::Color32) {
    let page = app.doc.as_ref().unwrap().project.pages[i].clone();
    let Some(key) = source_of(&page) else { return };
    let Some(items) = items_of(app, key) else {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
        return;
    };
    if let Some(it) = item_at(&page, &items, &app.sources, p) {
        let (r, _) = item_rect(&page, &app.sources, it.rect);
        let rect = geom.rect(Rect::new(r.x - 1.5, r.y - 1.5, r.w + 3.0, r.h + 3.0));
        ui.painter().rect_stroke(rect, 2.0, egui::Stroke::new(1.5, color), egui::StrokeKind::Outside);
        let tip = match it.kind {
            ContentKind::Text { .. } => app.lang.t(tips.0),
            ContentKind::Image => app.lang.t(tips.1),
        };
        egui::show_tooltip_at_pointer(ui.ctx(), ui.layer_id(), egui::Id::new("content_tip"), |ui| {
            ui.label(tip);
        });
    }
}

/// Clic avec l'outil : l'élément d'origine devient un élément modifiable.
pub fn click(app: &mut App, i: usize, p: (f32, f32)) {
    let page = app.doc.as_ref().unwrap().project.pages[i].clone();
    let Some(key) = source_of(&page) else {
        let msg = if matches!(page.source, PageSource::Pdf { .. }) { "content.rotated" } else { "content.blank" };
        app.toasts.push(Tone::Info, app.lang.t(msg), String::new());
        return;
    };
    let Some(items) = items_of(app, key) else { return };
    let Some(it) = item_at(&page, &items, &app.sources, p).cloned() else {
        // Clic dans le vide : fin de la saisie en cours, l'outil reste actif.
        app.viewer.select(None);
        return;
    };
    let (r, _) = item_rect(&page, &app.sources, it.rect);
    match it.kind {
        ContentKind::Text { .. } => {
            let Some(overlay) = text_overlay(&page, &app.sources, &it) else { return };
            let idx = replace(app, i, &it.objects, overlay);
            // L'outil reste actif (mode) : on modifie le texte suivant d'un simple clic.
            app.viewer.select(Some((i, idx)));
            text_edit::start(app, i, idx, None);
        }
        ContentKind::Image => {
            let rx = app.engine.content_image(key.0, key.1, it.objects[0]);
            app.viewer.content.image = Some(PendingImage { page_uid: page.uid, objects: it.objects.clone(), rect: r, rx });
        }
    }
}

/// Zone de texte qui remplace une ligne de texte d'origine : même place, police proche,
/// même taille et couleur. None : l'élément n'est pas un texte.
fn text_overlay(page: &PageRef, sources: &[SourceInfo], it: &ContentItem) -> Option<Overlay> {
    let ContentKind::Text { text, size, serif, mono, bold, italic, color } = &it.kind else { return None };
    let (r, scale) = item_rect(page, sources, it.rect);
    let family = if *mono { Family::Mono } else if *serif { Family::Serif } else { Family::Sans };
    let font = FontKey::new(family, *bold, *italic);
    let size = (size * scale).max(1.0);
    let style = RunStyle { font, size, color: Color(*color), underline: false };
    let rich = RichText::plain(text, style, Align::Left);
    // Largeur : celle d'origine, ou celle du texte dans la police de remplacement si
    // elle est plus large (le texte ne doit pas passer à la ligne).
    let w = (r.w * 1.05).max(fonts::text_width(font, size, text) + 4.0);
    let h = text_edit::fit_height(&rich, w);
    Some(Overlay::Text { rect: Rect::new(r.x, r.y + r.h / 2.0 - h / 2.0, w, h), text: rich })
}

/// Gomme en mode « partie » ou « sous le cercle » sur le texte du PDF : lignes d'origine
/// touchées (pas encore masquées), chacune avec la zone de texte qui la remplace, où la
/// gomme retire ensuite les mots ou les lettres touchés.
pub fn text_lines_at(app: &mut App, i: usize, points: &[(f32, f32)]) -> Vec<(Vec<u32>, Overlay)> {
    let page = app.doc.as_ref().unwrap().project.pages[i].clone();
    let Some(key) = source_of(&page) else { return vec![] };
    let Some(items) = items_of(app, key) else { return vec![] };
    let mut out: Vec<(Vec<u32>, Overlay)> = Vec::new();
    for &p in points {
        let Some(it) = item_at(&page, &items, &app.sources, p).filter(|it| matches!(it.kind, ContentKind::Text { .. })) else { continue };
        if it.objects.iter().all(|o| page.hidden.contains(o)) || out.iter().any(|(objs, _)| *objs == it.objects) {
            continue;
        }
        if let Some(o) = text_overlay(&page, &app.sources, it) {
            out.push((it.objects.clone(), o));
        }
    }
    out
}

/// Gomme « contenu » : le texte (ligne) ou l'image d'origine cliqué est retiré du PDF
/// (masqué à l'écran, supprimé à l'enregistrement), sans remplaçant. Ctrl+Z le rend.
pub fn erase(app: &mut App, i: usize, p: (f32, f32)) {
    let page = app.doc.as_ref().unwrap().project.pages[i].clone();
    let Some(key) = source_of(&page) else {
        let msg = if matches!(page.source, PageSource::Pdf { .. }) { "content.rotated" } else { "content.blank" };
        app.toasts.push(Tone::Info, app.lang.t(msg), String::new());
        return;
    };
    let Some(items) = items_of(app, key) else { return };
    let Some(it) = item_at(&page, &items, &app.sources, p) else { return };
    let objects = it.objects.clone();
    let page = &mut app.doc.as_mut().unwrap().edit().pages[i];
    page.hidden.extend(objects.into_iter().filter(|o| !page.hidden.contains(o)).collect::<Vec<_>>());
}

/// Gomme avec « texte du PDF » coché : objets des lignes de texte d'origine sous les points
/// donnés (pas encore masqués). Vide si la page n'est pas modifiable ou si son contenu est
/// encore en lecture (demandé au moteur : il sera prêt aux passages suivants).
pub fn text_objects_at(app: &mut App, i: usize, points: &[(f32, f32)]) -> Vec<u32> {
    let page = app.doc.as_ref().unwrap().project.pages[i].clone();
    let Some(key) = source_of(&page) else { return vec![] };
    let Some(items) = items_of(app, key) else { return vec![] };
    let mut out: Vec<u32> = Vec::new();
    for &p in points {
        if let Some(it) = item_at(&page, &items, &app.sources, p).filter(|it| matches!(it.kind, ContentKind::Text { .. })) {
            for &o in &it.objects {
                if !out.contains(&o) && !page.hidden.contains(&o) {
                    out.push(o);
                }
            }
        }
    }
    out
}

/// Masque les objets d'origine et ajoute leur remplaçant, en une seule étape d'annulation.
fn replace(app: &mut App, i: usize, objects: &[u32], overlay: Overlay) -> usize {
    let page = &mut app.doc.as_mut().unwrap().edit().pages[i];
    page.hidden.extend(objects.iter().copied().filter(|o| !page.hidden.contains(o)).collect::<Vec<_>>());
    page.overlays.push(overlay);
    page.overlays.len() - 1
}

/// Réponses du moteur : listes de contenu, image d'origine à poser.
pub fn poll(app: &mut App) {
    let done: Vec<((SourceId, u16), Vec<ContentItem>)> = app
        .viewer
        .content
        .pending
        .iter()
        .filter_map(|(k, rx)| match rx.try_recv() {
            Ok(Ok(list)) => Some((*k, list)),
            // Page illisible : liste vide, rien à modifier (pas de nouvelle demande).
            Ok(Err(e)) => {
                log::warn!("Contenu de page illisible : {e:?}");
                Some((*k, vec![]))
            }
            Err(_) => None,
        })
        .collect();
    for (k, list) in done {
        app.viewer.content.pending.remove(&k);
        app.viewer.content.lists.insert(k, list);
    }

    let arrived = app.viewer.content.image.as_ref().and_then(|p| p.rx.try_recv().ok());
    let Some(result) = arrived else { return };
    let pending = app.viewer.content.image.take().unwrap();
    let image = result.map_err(|e| format!("{e:?}")).and_then(ImageData::from_bytes);
    let Some(i) = app.doc.as_ref().and_then(|d| d.project.pages.iter().position(|p| p.uid == pending.page_uid)) else { return };
    match image {
        Ok(img) => {
            let overlay = Overlay::Image { rect: pending.rect, image: Arc::new(img), keep_ratio: true, compression: None };
            let idx = replace(app, i, &pending.objects, overlay);
            app.viewer.select(Some((i, idx)));
        }
        Err(e) => {
            app.toasts.push(Tone::Error, app.lang.t("content.image_failed"), e);
        }
    }
}

/// Contenus lus d'un document fermé : oubliés.
pub fn forget(app: &mut App, src: SourceId) {
    app.viewer.content.lists.retain(|k, _| k.0 != src);
    app.viewer.content.pending.retain(|k, _| k.0 != src);
}
