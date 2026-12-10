//! Changement de format d'une page **avec texte réadapté** (paysage → portrait, A4 → A5…) :
//! au lieu de réduire la page entière dans le nouveau format, son texte est relu et remis
//! en page à la nouvelle largeur, à la même taille de caractères.
//!
//! Module pur (aucun appel à PDFium) : les lignes de texte et les images lues sur la page
//! (`engine::content::page_content`) deviennent des blocs (titres, paragraphes, listes,
//! images) ; la mise en page de la conversion (`convert::layout`) les place ensuite au
//! nouveau format, sur une ou plusieurs pages.
//!
//! Lecture de la page, de haut en bas :
//! - une ligne dont le corps est nettement plus grand que le texte courant est un titre ;
//! - une ligne qui commence par une puce (•, -, –, ▪…) ou un numéro (« 1. », « 2) ») ouvre
//!   un élément de liste ; les lignes suivantes décalées sous son texte le continuent ;
//! - deux lignes se suivent dans un paragraphe si l'écart vertical est normal, le corps
//!   identique et la ligne précédente allait presque jusqu'à la marge de droite ;
//! - un mot coupé en fin de ligne (« impor- » + « tant ») est recollé.
//!
//! Limites (dites dans l'aide) : une mise en page en colonnes est lue ligne par ligne, les
//! dessins (traits, formes) ne sont pas repris.

use crate::convert::layout::LayoutOptions;
use crate::convert::markdown::{Block, ListItem, Span};
use crate::fonts::Family;
use std::path::PathBuf;

/// Une ligne de texte ou une image de la page, en points (origine en haut à gauche).
#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Text { x: f32, top: f32, right: f32, bottom: f32, text: String, size: f32, bold: bool, italic: bool, serif: bool, mono: bool },
    /// Image déjà écrite dans un fichier temporaire (PNG).
    Image { top: f32, path: PathBuf },
}

impl Piece {
    fn top(&self) -> f32 {
        match self {
            Piece::Text { top, .. } | Piece::Image { top, .. } => *top,
        }
    }
}

/// Paragraphe ou élément de liste en cours de lecture.
struct Open {
    spans: Vec<Span>,
    size: f32,
    /// Position de la ligne précédente : gauche du texte, bas, droite.
    left: f32,
    bottom: f32,
    right: f32,
    /// Élément de liste : `Some(numéro)` pour une liste numérotée, `Some(None)` à puces.
    list: Option<Option<u64>>,
}

/// Corps du texte courant : la taille la plus répandue (pondérée par le nombre de
/// caractères), arrondie au demi-point.
pub fn body_size(pieces: &[Piece]) -> f32 {
    let mut counts: Vec<(f32, usize)> = Vec::new();
    for p in pieces {
        if let Piece::Text { size, text, .. } = p {
            let s = (size * 2.0).round() / 2.0;
            match counts.iter_mut().find(|(k, _)| *k == s) {
                Some(c) => c.1 += text.chars().count(),
                None => counts.push((s, text.chars().count())),
            }
        }
    }
    counts.into_iter().max_by_key(|c| c.1).map(|c| c.0).unwrap_or(11.0)
}

/// Niveau de titre d'une ligne de corps `size` (texte courant `body`), `None` : texte.
fn heading_level(size: f32, body: f32) -> Option<u8> {
    let r = size / body;
    if r >= 1.8 {
        Some(1)
    } else if r >= 1.4 {
        Some(2)
    } else if r >= 1.18 {
        Some(3)
    } else {
        None
    }
}

/// Début de liste : (numéro éventuel, texte sans la puce), `None` si la ligne n'en est pas.
fn list_marker(text: &str) -> Option<(Option<u64>, &str)> {
    let t = text.trim_start();
    for bullet in ['•', '◦', '▪', '■', '●', '○', '-', '–', '—', '*', '·', '‣', '➢', '►'] {
        if let Some(rest) = t.strip_prefix(bullet) {
            if rest.starts_with(' ') || rest.starts_with('\t') {
                return Some((None, rest.trim_start()));
            }
        }
    }
    let digits: String = t.chars().take_while(char::is_ascii_digit).collect();
    if !digits.is_empty() && digits.len() <= 3 {
        let rest = &t[digits.len()..];
        if let Some(r) = rest.strip_prefix('.').or_else(|| rest.strip_prefix(')')) {
            if r.starts_with(' ') {
                return Some((digits.parse().ok(), r.trim_start()));
            }
        }
    }
    None
}

/// Ajoute `text` à la suite des morceaux : mot coupé recollé, sinon une espace.
fn append(spans: &mut Vec<Span>, text: &str, bold: bool, italic: bool, mono: bool) {
    let joined_hyphen = spans.last_mut().is_some_and(|last| {
        let ends = last.text.ends_with('-') && last.text.chars().rev().nth(1).is_some_and(char::is_alphabetic);
        let starts_lower = text.chars().next().is_some_and(char::is_lowercase);
        if ends && starts_lower {
            last.text.pop();
            true
        } else {
            false
        }
    });
    let sep = if joined_hyphen || spans.is_empty() { "" } else { " " };
    match spans.last_mut() {
        Some(last) if last.bold == bold && last.italic == italic && last.code == mono => {
            last.text.push_str(sep);
            last.text.push_str(text);
        }
        Some(last) => {
            last.text.push_str(sep);
            spans.push(Span { text: text.to_string(), bold, italic, code: mono, ..Span::default() });
        }
        None => spans.push(Span { text: text.to_string(), bold, italic, code: mono, ..Span::default() }),
    }
}

/// Ferme le paragraphe (ou l'élément de liste) en cours.
fn close(open: &mut Option<Open>, blocks: &mut Vec<Block>) {
    let Some(o) = open.take() else { return };
    if o.spans.iter().all(|s| s.text.trim().is_empty()) {
        return;
    }
    let paragraph = Block::Paragraph(o.spans);
    match o.list {
        Some(start) => {
            let item = ListItem { task: None, blocks: vec![paragraph] };
            // Suite de la liste précédente, du même genre (numérotée ou à puces).
            if let Some(Block::List { start: prev, items }) = blocks.last_mut() {
                if prev.is_some() == start.is_some() {
                    items.push(item);
                    return;
                }
            }
            blocks.push(Block::List { start, items: vec![item] });
        }
        None => blocks.push(paragraph),
    }
}

/// Puce ou numéro écrits à part (objet séparé du texte, comme le font beaucoup d'outils) :
/// rattachés au texte qui les suit sur la même ligne de base, pour former « • texte ».
fn join_markers(pieces: Vec<Piece>) -> Vec<Piece> {
    let is_marker = |t: &str| list_marker(&format!("{} x", t.trim())).is_some();
    let (markers, mut rest): (Vec<Piece>, Vec<Piece>) = pieces.into_iter().partition(|p| matches!(p, Piece::Text { text, .. } if is_marker(text)));
    for m in markers {
        let Piece::Text { x, top, bottom, size, text: mark, .. } = &m else { continue };
        // Texte le plus proche à droite, sur la même ligne : le centre de la puce (un petit
        // point, à mi-hauteur des lettres) tombe dans la hauteur de la ligne de texte.
        let center = (top + bottom) / 2.0;
        let target = rest
            .iter_mut()
            .filter_map(|p| match p {
                Piece::Text { x: tx, top: tt, bottom: tb, .. } if *tx > *x && center >= *tt && center <= *tb && *tx - *x < size * 4.0 => Some((*tx, p)),
                _ => None,
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, p)| p);
        match target {
            Some(Piece::Text { x: tx, top: tt, text, .. }) => {
                *text = format!("{} {}", mark.trim(), text.trim_start());
                *tx = *x;
                *tt = tt.min(*top);
            }
            _ => rest.push(m),
        }
    }
    rest
}

/// Blocs de la page, dans l'ordre de lecture (de haut en bas, puis de gauche à droite).
/// `page_w` : largeur de la page d'origine (fin de ligne « pleine »).
pub fn blocks(pieces: Vec<Piece>, page_w: f32) -> Vec<Block> {
    let mut pieces = join_markers(pieces);
    pieces.sort_by(|a, b| a.top().total_cmp(&b.top()).then_with(|| match (a, b) {
        (Piece::Text { x: xa, .. }, Piece::Text { x: xb, .. }) => xa.total_cmp(xb),
        _ => std::cmp::Ordering::Equal,
    }));
    let body = body_size(&pieces);
    // Marge de droite du texte : la ligne la plus longue au corps courant.
    let right_edge = pieces
        .iter()
        .filter_map(|p| match p {
            Piece::Text { right, size, .. } if (size - body).abs() < body * 0.2 => Some(*right),
            _ => None,
        })
        .fold(0.0f32, f32::max)
        .min(page_w);
    let mut out: Vec<Block> = Vec::new();
    let mut open: Option<Open> = None;
    // Dernier titre lu, juste avant : (corps, bas), pour recoller un titre sur deux lignes.
    let mut last_heading: Option<(f32, f32)> = None;
    for p in pieces {
        match p {
            Piece::Image { path, .. } => {
                last_heading = None;
                close(&mut open, &mut out);
                out.push(Block::Image { path, alt: String::new() });
            }
            Piece::Text { x, top, right, bottom, text, size, bold, italic, mono, .. } => {
                let text = text.trim().to_string();
                if text.is_empty() {
                    continue;
                }
                if let Some(level) = heading_level(size, body) {
                    // Titre sur plusieurs lignes : la ligne suivante du même corps s'y ajoute.
                    if let (Some((s, b)), Some(Block::Heading { spans, .. })) = (last_heading, out.last_mut()) {
                        if (s - size).abs() < 0.5 && top - b < size * 0.6 {
                            append(spans, &text, false, italic, false);
                            last_heading = Some((size, bottom));
                            continue;
                        }
                    }
                    close(&mut open, &mut out);
                    out.push(Block::Heading { level, spans: vec![Span { text, italic, ..Span::default() }] });
                    last_heading = Some((size, bottom));
                    continue;
                }
                last_heading = None;
                let line_h = size * 1.2;
                let continues = open.as_ref().is_some_and(|o| {
                    let gap = top - o.bottom;
                    let same_size = (o.size - size).abs() <= o.size.max(size) * 0.15;
                    // La ligne d'avant allait jusqu'au bout : la phrase continue ici.
                    let full = o.right >= right_edge - size * 4.0;
                    let aligned = match o.list {
                        // Élément de liste : la suite est décalée sous son texte.
                        Some(_) => x >= o.left - size * 0.6,
                        None => (x - o.left).abs() <= size * 1.5,
                    };
                    same_size && gap < line_h * 0.9 && full && aligned
                });
                let marker = list_marker(&text);
                if continues && marker.is_none() {
                    let o = open.as_mut().unwrap();
                    append(&mut o.spans, &text, bold, italic, mono);
                    (o.bottom, o.right) = (bottom, right);
                    continue;
                }
                close(&mut open, &mut out);
                let (list, body_text) = match marker {
                    Some((n, rest)) => (Some(n), rest.to_string()),
                    None => (None, text),
                };
                let mut spans = Vec::new();
                append(&mut spans, &body_text, bold, italic, mono);
                // Gauche du texte de l'élément (après la puce), pour reconnaître sa suite.
                let left = if list.is_some() { x + size * 0.8 } else { x };
                open = Some(Open { spans, size, left, bottom, right, list });
            }
        }
    }
    close(&mut open, &mut out);
    out
}

/// Réglages de mise en page au nouveau format : même corps de texte, marge reprise de la
/// page d'origine (bornée), famille de caractères majoritaire.
pub fn options(pieces: &[Piece], page: (f32, f32), original_margin: f32) -> LayoutOptions {
    let serif = pieces.iter().filter(|p| matches!(p, Piece::Text { serif: true, .. })).count();
    let texts = pieces.iter().filter(|p| matches!(p, Piece::Text { .. })).count();
    LayoutOptions {
        page,
        margin: original_margin.clamp(28.0, 72.0),
        base_size: body_size(pieces).clamp(6.0, 36.0),
        family: if serif * 2 > texts { Family::Serif } else { Family::Sans },
        page_numbers: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(top: f32, x: f32, right: f32, size: f32, text: &str) -> Piece {
        Piece::Text { x, top, right, bottom: top + size, text: text.into(), size, bold: false, italic: false, serif: false, mono: false }
    }

    fn texts(b: &Block) -> String {
        match b {
            Block::Paragraph(s) | Block::Heading { spans: s, .. } => s.iter().map(|x| x.text.as_str()).collect::<Vec<_>>().join("|"),
            Block::List { items, .. } => items.iter().map(|i| texts(&i.blocks[0])).collect::<Vec<_>>().join(" / "),
            _ => String::new(),
        }
    }

    #[test]
    fn lines_become_paragraphs_headings_and_lists() {
        // Page paysage (842 pt) : marge de droite du texte à 800.
        let pieces = vec![
            line(40.0, 40.0, 400.0, 24.0, "Rapport annuel"),
            line(80.0, 40.0, 800.0, 11.0, "Ce texte est un long paragraphe qui va jusqu'au bout de la ligne et dont la suite est impor-"),
            line(94.0, 40.0, 300.0, 11.0, "tante pour comprendre."),
            line(116.0, 40.0, 500.0, 11.0, "Un second paragraphe court."),
            line(140.0, 40.0, 800.0, 11.0, "• Premier point de la liste qui est assez long pour passer à la ligne suivante sans"),
            line(154.0, 52.0, 200.0, 11.0, "s'arrêter."),
            line(168.0, 40.0, 200.0, 11.0, "• Second point"),
            line(190.0, 40.0, 200.0, 11.0, "1. Étape"),
        ];
        let b = blocks(pieces, 842.0);
        assert!(matches!(b[0], Block::Heading { level: 1, .. }));
        assert_eq!(texts(&b[1]), "Ce texte est un long paragraphe qui va jusqu'au bout de la ligne et dont la suite est importante pour comprendre.");
        assert_eq!(texts(&b[2]), "Un second paragraphe court.");
        assert!(matches!(&b[3], Block::List { start: None, items } if items.len() == 2));
        assert_eq!(texts(&b[3]), "Premier point de la liste qui est assez long pour passer à la ligne suivante sans s'arrêter. / Second point");
        assert!(matches!(&b[4], Block::List { start: Some(1), .. }));
        assert_eq!(b.len(), 5);
    }

    #[test]
    fn images_keep_their_place_and_options_follow_the_page() {
        let pieces = vec![line(40.0, 60.0, 700.0, 10.0, "Avant"), Piece::Image { top: 60.0, path: PathBuf::from("x.png") }, line(200.0, 60.0, 700.0, 10.0, "Après")];
        let o = options(&pieces, (595.0, 842.0), 60.0);
        let b = blocks(pieces, 842.0);
        assert!(matches!(b[1], Block::Image { .. }));
        assert_eq!(b.len(), 3);
        assert_eq!((o.page, o.margin, o.base_size), ((595.0, 842.0), 60.0, 10.0));
    }

    /// Puce dessinée à part, un peu plus bas que le texte (glyphe plus petit) : rattachée.
    #[test]
    fn separate_bullets_join_their_text() {
        // Point de 3 pt de haut au milieu de la ligne (positions relevées sur un vrai PDF).
        let dot = |top: f32| Piece::Text { x: 40.0, top, right: 42.0, bottom: top + 2.7, text: "•".into(), size: 11.0, bold: false, italic: false, serif: false, mono: false };
        let pieces = vec![dot(166.6), line(163.8, 54.0, 300.0, 10.2, "Premier point"), dot(181.4), line(178.6, 54.0, 300.0, 10.2, "Second point")];
        let b = blocks(pieces, 842.0);
        assert_eq!(b.len(), 1);
        assert_eq!(texts(&b[0]), "Premier point / Second point");
    }

    #[test]
    fn markers_are_recognised() {
        assert_eq!(list_marker("- point"), Some((None, "point")));
        assert_eq!(list_marker("12) douze"), Some((Some(12), "douze")));
        assert_eq!(list_marker("-5 degrés"), None);
        assert_eq!(list_marker("2026. Année"), None);
    }
}
