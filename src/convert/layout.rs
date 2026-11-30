//! Mise en page : blocs (Markdown ou texte) → pages d'éléments positionnés.
//!
//! Module pur (aucun appel à PDFium) : il découpe, mesure et place. Le moteur écrit
//! ensuite chaque `Item` tel quel dans le PDF. Le texte s'adapte au format choisi : la
//! largeur utile (format − marges) commande les retours à la ligne, la hauteur les sauts
//! de page.

use super::markdown::{Block, ListItem, Span};
use crate::fonts::{self, Family, FontKey};
use crate::geometry::Rect;
use crate::model::{Color, ImageData};
use pulldown_cmark::Alignment;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutOptions {
    /// Taille de page en points.
    pub page: (f32, f32),
    /// Marge sur les quatre côtés, en points.
    pub margin: f32,
    /// Taille du texte courant, en points.
    pub base_size: f32,
    pub family: Family,
    pub page_numbers: bool,
}

/// Élément placé, dans l'espace affiché (points, origine en haut à gauche).
#[derive(Clone, Debug)]
pub enum Item {
    Text { x: f32, baseline: f32, text: String, font: FontKey, size: f32, color: Color },
    Line { from: (f32, f32), to: (f32, f32), width: f32, color: Color },
    Fill { rect: Rect, color: Color },
    Image { rect: Rect, image: Arc<ImageData> },
}

pub type PageItems = Vec<Item>;

const TEXT: Color = Color([17, 24, 39, 255]);
const MUTED: Color = Color([75, 85, 99, 255]);
const LINK: Color = Color([37, 99, 235, 255]);
const CODE_TEXT: Color = Color([31, 41, 55, 255]);
const CODE_BG: Color = Color([243, 244, 246, 255]);
const BORDER: Color = Color([209, 213, 219, 255]);
const HEAD_BG: Color = Color([249, 250, 251, 255]);

/// Position dans le document : page et nombre d'éléments déjà posés sur elle.
#[derive(Clone, Copy)]
struct Mark {
    page: usize,
    item: usize,
    y: f32,
}

struct Writer {
    o: LayoutOptions,
    pages: Vec<PageItems>,
    y: f32,
}

/// Colonne et style d'un texte à placer.
#[derive(Clone, Copy)]
struct Column {
    x: f32,
    width: f32,
    size: f32,
    family: Family,
    color: Color,
    bold: bool,
    align: Alignment,
}

impl Column {
    fn new(x: f32, width: f32, size: f32, family: Family, color: Color) -> Column {
        Column { x, width, size, family, color, bold: false, align: Alignment::Left }
    }
}

/// Mot à placer : texte, police, taille, couleur, barré.
struct Word {
    text: String,
    font: FontKey,
    size: f32,
    color: Color,
    strike: bool,
    /// Espace avant le mot.
    space: bool,
    /// Retour à la ligne forcé avant le mot.
    newline: bool,
}

impl Writer {
    fn new(o: LayoutOptions) -> Writer {
        Writer { o, pages: vec![vec![]], y: o.margin }
    }

    fn top(&self) -> f32 {
        self.o.margin
    }

    fn bottom(&self) -> f32 {
        // Pied de page réservé aux numéros de page.
        self.o.page.1 - self.o.margin - if self.o.page_numbers { self.o.base_size * 1.5 } else { 0.0 }
    }

    fn content_width(&self) -> f32 {
        (self.o.page.0 - 2.0 * self.o.margin).max(36.0)
    }

    fn push(&mut self, item: Item) {
        self.pages.last_mut().unwrap().push(item);
    }

    fn new_page(&mut self) {
        self.pages.push(vec![]);
        self.y = self.top();
    }

    /// Garantit `h` points libres, sinon passe à la page suivante.
    fn ensure(&mut self, h: f32) {
        if self.y + h > self.bottom() && self.y > self.top() + 0.5 {
            self.new_page();
        }
    }

    fn mark(&self) -> Mark {
        Mark { page: self.pages.len() - 1, item: self.pages.last().map(|p| p.len()).unwrap_or(0), y: self.y }
    }

    /// Décoration verticale entre deux positions (fond de code, barre de citation), posée
    /// *sous* le contenu de chaque page traversée.
    fn decorate(&mut self, start: Mark, end_y: f32, make: impl Fn(f32, f32) -> Item) {
        let last = self.pages.len() - 1;
        for page in start.page..=last {
            let y0 = if page == start.page { start.y } else { self.top() };
            let y1 = if page == last { end_y } else { self.bottom() };
            if y1 - y0 > 0.5 {
                let at = if page == start.page { start.item } else { 0 };
                let item = make(y0, y1);
                let at = at.min(self.pages[page].len());
                self.pages[page].insert(at, item);
            }
        }
    }

    fn words(&self, spans: &[Span], size: f32, family: Family, color: Color, force_bold: bool) -> Vec<Word> {
        let mut words = vec![];
        let mut pending_space = false;
        for s in spans {
            let (fam, sz, col) = if s.code { (Family::Mono, size * 0.9, CODE_TEXT) } else { (family, size, if s.link { LINK } else { color }) };
            let font = FontKey::new(fam, s.bold || force_bold, s.italic);
            for (li, line) in s.text.split('\n').enumerate() {
                let mut first = true;
                for (pi, part) in line.split(' ').enumerate() {
                    // Un espace sépare deux morceaux ; les espaces multiples comptent pour un.
                    if pi > 0 {
                        pending_space = true;
                    }
                    if part.is_empty() {
                        continue;
                    }
                    let newline = li > 0 && first;
                    words.push(Word { text: part.to_string(), font, size: sz, color: col, strike: s.strike, space: pending_space && !newline, newline });
                    pending_space = false;
                    first = false;
                }
                if li > 0 && first {
                    // Ligne vide après un retour forcé : mot vide pour garder la ligne.
                    words.push(Word { text: String::new(), font, size: sz, color: col, strike: false, space: false, newline: true });
                }
            }
        }
        words
    }

    /// Place un texte enrichi dans une colonne [x, x + width].
    fn flow(&mut self, spans: &[Span], col: Column) {
        let Column { x, width, size, family, color, bold, align } = col;
        let words = self.words(spans, size, family, color, bold);
        let lh = fonts::line_height(size);
        let mut lines: Vec<Vec<(f32, Word)>> = vec![vec![]];
        let mut cx = 0.0;
        for w in words {
            let ww = fonts::text_width(w.font, w.size, &w.text);
            let sp = if w.space { fonts::text_width(w.font, w.size, " ") } else { 0.0 };
            let line_empty = lines.last().unwrap().is_empty();
            if w.newline || (!line_empty && cx + sp + ww > width) {
                lines.push(vec![]);
                cx = 0.0;
            }
            // Mot plus large que la colonne : coupé en morceaux.
            if ww > width && !w.text.is_empty() {
                for chunk in fonts::wrap(w.font, w.size, &w.text, width) {
                    if !lines.last().unwrap().is_empty() {
                        lines.push(vec![]);
                    }
                    let cw = fonts::text_width(w.font, w.size, &chunk);
                    lines.last_mut().unwrap().push((0.0, Word { text: chunk, space: false, newline: false, ..w }));
                    cx = cw;
                }
                continue;
            }
            let start = if lines.last().unwrap().is_empty() { 0.0 } else { cx + sp };
            cx = start + ww;
            lines.last_mut().unwrap().push((start, w));
        }
        let ascent = fonts::ascent(FontKey::new(family, bold, false), size);
        for line in lines {
            self.ensure(lh);
            let line_w = line.last().map(|(x, w)| x + fonts::text_width(w.font, w.size, &w.text)).unwrap_or(0.0);
            let shift = match align {
                Alignment::Center => (width - line_w) / 2.0,
                Alignment::Right => width - line_w,
                _ => 0.0,
            }
            .max(0.0);
            let baseline = self.y + ascent;
            // Mots consécutifs de même style regroupés en un seul texte : l'espace entre
            // eux a la largeur mesurée avec ces métriques, la position reste exacte, et le
            // PDF contient dix fois moins d'objets.
            let mut runs: Vec<(f32, Word)> = vec![];
            for (wx, w) in line {
                if w.text.is_empty() {
                    continue;
                }
                if let Some((rx, r)) = runs.last_mut() {
                    let same = r.font == w.font && r.size == w.size && r.color == w.color && r.strike == w.strike;
                    let end = *rx + fonts::text_width(r.font, r.size, &r.text) + fonts::text_width(r.font, r.size, " ");
                    if same && (end - wx).abs() < 0.01 {
                        r.text.push(' ');
                        r.text.push_str(&w.text);
                        continue;
                    }
                }
                runs.push((wx, w));
            }
            for (wx, w) in runs {
                let px = x + shift + wx;
                if w.strike {
                    let tw = fonts::text_width(w.font, w.size, &w.text);
                    let sy = baseline - w.size * 0.3;
                    self.push(Item::Line { from: (px, sy), to: (px + tw, sy), width: (w.size / 14.0).max(0.5), color: w.color });
                }
                self.push(Item::Text { x: px, baseline, text: w.text, font: w.font, size: w.size, color: w.color });
            }
            self.y += lh;
        }
    }

    fn gap(&mut self, h: f32) {
        if self.y > self.top() + 0.5 {
            self.y += h;
        }
    }

    fn blocks(&mut self, blocks: &[Block], x: f32, width: f32, color: Color) {
        let base = self.o.base_size;
        for block in blocks {
            match block {
                Block::Heading { level, spans } => {
                    let scale = match level {
                        1 => 2.0,
                        2 => 1.6,
                        3 => 1.3,
                        4 => 1.15,
                        _ => 1.0,
                    };
                    let size = base * scale;
                    self.gap(size * 0.6);
                    // Un titre ne reste jamais seul en bas de page.
                    self.ensure(fonts::line_height(size) + fonts::line_height(base) * 2.0);
                    self.flow(spans, Column { bold: true, ..Column::new(x, width, size, self.o.family, color) });
                    if *level <= 2 {
                        let y = self.y + 2.0;
                        self.push(Item::Line { from: (x, y), to: (x + width, y), width: 0.6, color: BORDER });
                        self.y += 4.0;
                    }
                    self.y += base * 0.3;
                }
                Block::Paragraph(spans) => {
                    self.flow(spans, Column::new(x, width, base, self.o.family, color));
                    self.y += base * 0.5;
                }
                Block::List { start, items } => {
                    self.list(*start, items, x, width, color);
                    self.y += base * 0.3;
                }
                Block::Code(text) => {
                    let size = base * 0.85;
                    let pad = 6.0;
                    let font = FontKey::new(Family::Mono, false, false);
                    let lh = fonts::line_height(size);
                    self.ensure(lh + pad);
                    let start = self.mark();
                    self.y += pad * 0.5;
                    for line in fonts::wrap(font, size, text, width - 2.0 * pad) {
                        if self.y + lh > self.bottom() {
                            self.new_page();
                        }
                        let baseline = self.y + fonts::ascent(font, size);
                        if !line.is_empty() {
                            self.push(Item::Text { x: x + pad, baseline, text: line, font, size, color: CODE_TEXT });
                        }
                        self.y += lh;
                    }
                    self.y += pad * 0.5;
                    let end = self.y;
                    self.decorate(start, end, |y0, y1| Item::Fill { rect: Rect::new(x, y0, width, y1 - y0), color: CODE_BG });
                    self.y += base * 0.5;
                }
                Block::Quote(inner) => {
                    let start = self.mark();
                    self.blocks(inner, x + 14.0, width - 14.0, MUTED);
                    let end = self.y - base * 0.5;
                    self.decorate(start, end, |y0, y1| Item::Fill { rect: Rect::new(x + 2.0, y0, 3.0, y1 - y0), color: BORDER });
                }
                Block::Rule => {
                    self.ensure(base);
                    let y = self.y + base * 0.5;
                    self.push(Item::Line { from: (x, y), to: (x + width, y), width: 0.8, color: BORDER });
                    self.y += base;
                }
                Block::Table { align, head, rows } => self.table(align, head, rows, x, width, color),
                Block::Image { path, alt } => self.image(path, alt, x, width),
            }
        }
    }

    fn list(&mut self, start: Option<u64>, items: &[ListItem], x: f32, width: f32, color: Color) {
        let base = self.o.base_size;
        let indent = base * 1.8;
        for (i, item) in items.iter().enumerate() {
            // Puces en WinAnsi : aucune police intégrée nécessaire.
            let marker = match (item.task, start) {
                (Some(true), _) => "[x]".to_string(),
                (Some(false), _) => "[ ]".to_string(),
                (None, Some(n)) => format!("{}.", n + i as u64),
                (None, None) => "•".to_string(),
            };
            let font = FontKey::new(self.o.family, false, false);
            self.ensure(fonts::line_height(base));
            let mw = fonts::text_width(font, base, &marker);
            let baseline = self.y + fonts::ascent(font, base);
            self.push(Item::Text { x: x + indent - mw - base * 0.4, baseline, text: marker, font, size: base, color });
            let y_before = self.y;
            self.blocks(&item.blocks, x + indent, width - indent, color);
            // Élément de liste serré : l'espace d'après-paragraphe est réduit.
            if self.y > y_before {
                self.y -= base * 0.35;
            }
        }
    }

    fn table(&mut self, align: &[Alignment], head: &[Vec<Span>], rows: &[Vec<Vec<Span>>], x: f32, width: f32, color: Color) {
        let base = self.o.base_size * 0.95;
        let pad = 4.0;
        let cols = head.len().max(rows.iter().map(|r| r.len()).max().unwrap_or(0));
        if cols == 0 {
            return;
        }
        let text_of = |c: &[Span]| c.iter().map(|s| s.text.as_str()).collect::<String>();
        // Largeur naturelle de chaque colonne, ramenée à la largeur disponible.
        let mut natural = vec![24.0f32; cols];
        for (ri, row) in std::iter::once(head).chain(rows.iter().map(|r| r.as_slice())).enumerate() {
            for (c, cell) in row.iter().enumerate().take(cols) {
                let font = FontKey::new(self.o.family, ri == 0, false);
                natural[c] = natural[c].max(fonts::text_width(font, base, &text_of(cell)) + 2.0 * pad);
            }
        }
        let total: f32 = natural.iter().sum();
        let widths: Vec<f32> = if total > width { natural.iter().map(|w| w / total * width).collect() } else { natural.clone() };
        let table_w: f32 = widths.iter().sum();
        let lh = fonts::line_height(base);
        let empty: Vec<Span> = vec![];
        for (ri, row) in std::iter::once(head).chain(rows.iter().map(|r| r.as_slice())).enumerate() {
            let is_head = ri == 0;
            let font = FontKey::new(self.o.family, is_head, false);
            let cell_lines = |c: usize| {
                let cell = row.get(c).unwrap_or(&empty);
                fonts::wrap(font, base, &text_of(cell), widths[c] - 2.0 * pad).len().max(1)
            };
            let n = (0..cols).map(cell_lines).max().unwrap_or(1);
            let row_h = n as f32 * lh + 2.0 * pad;
            self.ensure(row_h.min(self.bottom() - self.top()));
            let y0 = self.y;
            if is_head {
                self.push(Item::Fill { rect: Rect::new(x, y0, table_w, row_h), color: HEAD_BG });
            }
            let mut cx = x;
            for (c, &w) in widths.iter().enumerate() {
                let cell = row.get(c).unwrap_or(&empty);
                let a = align.get(c).copied().unwrap_or(Alignment::None);
                self.y = y0 + pad;
                // `flow` sait aligner ; il ne doit pas sauter de page au milieu d'une ligne.
                let saved_pages = self.pages.len();
                self.flow(cell, Column { bold: is_head, align: a, ..Column::new(cx + pad, w - 2.0 * pad, base, self.o.family, color) });
                debug_assert_eq!(saved_pages, self.pages.len());
                cx += w;
            }
            self.y = y0 + row_h;
            let border = |from, to| Item::Line { from, to, width: 0.5, color: BORDER };
            self.push(border((x, y0), (x + table_w, y0)));
            self.push(border((x, y0 + row_h), (x + table_w, y0 + row_h)));
            let mut vx = x;
            self.push(border((vx, y0), (vx, y0 + row_h)));
            for w in &widths {
                vx += w;
                self.push(border((vx, y0), (vx, y0 + row_h)));
            }
        }
        self.y += self.o.base_size * 0.6;
    }

    fn image(&mut self, path: &std::path::Path, alt: &str, x: f32, width: f32) {
        let data = std::fs::read(path).ok().and_then(|b| ImageData::from_bytes(b).ok());
        let Some(img) = data else {
            // Image introuvable : son texte de remplacement, en italique.
            let span = Span { text: format!("[{alt}]"), italic: true, ..Span::default() };
            self.flow(&[span], Column::new(x, width, self.o.base_size, self.o.family, MUTED));
            return;
        };
        // Taille naturelle à 96 ppp, réduite à la largeur utile et à une page au plus.
        let mut w = (img.rgba.width() as f32 * 0.75).min(width);
        let mut h = w * img.aspect();
        let max_h = self.bottom() - self.top();
        if h > max_h {
            h = max_h;
            w = h / img.aspect();
        }
        self.ensure(h);
        self.push(Item::Image { rect: Rect::new(x, self.y, w, h), image: Arc::new(img) });
        self.y += h + self.o.base_size * 0.5;
    }

    fn finish(mut self) -> Vec<PageItems> {
        // Dernière page vide (saut de page en toute fin) : retirée.
        if self.pages.len() > 1 && self.pages.last().map(|p| p.is_empty()).unwrap_or(false) {
            self.pages.pop();
        }
        if self.o.page_numbers {
            let n = self.pages.len();
            let size = self.o.base_size * 0.8;
            let font = FontKey::new(self.o.family, false, false);
            let baseline = self.o.page.1 - self.o.margin * 0.6;
            for (i, page) in self.pages.iter_mut().enumerate() {
                let text = format!("{} / {n}", i + 1);
                let x = (self.o.page.0 - fonts::text_width(font, size, &text)) / 2.0;
                page.push(Item::Text { x, baseline, text, font, size, color: MUTED });
            }
        }
        self.pages
    }
}

/// Met des blocs en pages.
pub fn layout(blocks: &[Block], options: LayoutOptions) -> Vec<PageItems> {
    let mut w = Writer::new(options);
    let width = w.content_width();
    let x = options.margin;
    w.blocks(blocks, x, width, TEXT);
    w.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::markdown;
    use crate::paper::{Orientation, Paper};
    use std::path::Path;

    fn opts(paper: Paper) -> LayoutOptions {
        LayoutOptions { page: paper.size_pt(Orientation::Portrait), margin: 56.0, base_size: 11.0, family: Family::Sans, page_numbers: true }
    }

    fn texts(page: &PageItems) -> Vec<(f32, f32, String)> {
        page.iter().filter_map(|i| if let Item::Text { x, baseline, text, .. } = i { Some((*x, *baseline, text.clone())) } else { None }).collect()
    }

    #[test]
    fn long_text_flows_onto_pages_within_margins() {
        let para = "Lorem ipsum dolor sit amet, consectetur adipiscing elit. ".repeat(400);
        let blocks = markdown::parse(&para, Path::new("."));
        let o = opts(Paper::A5);
        let pages = layout(&blocks, o);
        assert!(pages.len() > 3);
        for page in &pages {
            for (x, baseline, text) in texts(page) {
                assert!(x >= o.margin - 0.01);
                let w = fonts::text_width(FontKey::REGULAR, 11.0, &text);
                // Numéro de page excepté, tout tient dans la zone utile.
                if !text.contains(" / ") {
                    assert!(x + w <= o.page.0 - o.margin + 0.5, "« {text} » déborde");
                    assert!(baseline <= o.page.1 - o.margin);
                }
            }
        }
    }

    #[test]
    fn smaller_format_needs_more_pages() {
        let para = "mot ".repeat(3000);
        let blocks = markdown::parse(&para, Path::new("."));
        let a4 = layout(&blocks, opts(Paper::A4)).len();
        let a6 = layout(&blocks, opts(Paper::A6)).len();
        assert!(a6 > a4);
    }

    /// Deux mots consécutifs ne se touchent pas (espace mesuré entre eux), y compris
    /// d'un morceau stylé à l'autre (« du **gras** »).
    #[test]
    fn words_are_separated_by_spaces() {
        let pages = layout(&markdown::parse("Un paragraphe avec du **gras** ici", Path::new(".")), opts(Paper::A4));
        let t = texts(&pages[0]);
        let words: Vec<&(f32, f32, String)> = t.iter().filter(|(_, _, s)| !s.contains(" / ")).collect();
        // Même style : un seul texte ; changement de graisse : texte séparé.
        let names: Vec<&str> = words.iter().map(|w| w.2.as_str()).collect();
        assert_eq!(names, ["Un paragraphe avec du", "gras", "ici"]);
        for pair in words.windows(2) {
            let font = if pair[0].2 == "gras" { FontKey::new(Family::Sans, true, false) } else { FontKey::REGULAR };
            let end = pair[0].0 + fonts::text_width(font, 11.0, &pair[0].2);
            let gap = pair[1].0 - end;
            assert!(gap > 2.0 && gap < 4.0, "« {} » colle à « {} » ({gap})", pair[0].2, pair[1].2);
        }
    }

    #[test]
    fn page_numbers_are_added() {
        let pages = layout(&markdown::parse("# Titre\n\ntexte", Path::new(".")), opts(Paper::A4));
        assert_eq!(pages.len(), 1);
        assert!(texts(&pages[0]).iter().any(|(_, _, t)| t == "1 / 1"));
    }

    #[test]
    fn code_background_is_under_text() {
        let pages = layout(&markdown::parse("```\nligne 1\nligne 2\n```", Path::new(".")), opts(Paper::A4));
        assert!(matches!(pages[0][0], Item::Fill { .. }));
    }

    #[test]
    fn tables_fit_width() {
        let md = "| a | b | c |\n|---|---|---|\n| un texte assez long pour être coupé | 2 | 3 |\n";
        let o = opts(Paper::A6);
        let pages = layout(&markdown::parse(md, Path::new(".")), o);
        for item in &pages[0] {
            if let Item::Line { to, .. } = item {
                assert!(to.0 <= o.page.0 - o.margin + 0.5);
            }
        }
    }

    #[test]
    fn missing_image_shows_alt_text() {
        let pages = layout(&markdown::parse("![schéma](absent.png)", Path::new(".")), opts(Paper::A4));
        assert!(texts(&pages[0]).iter().any(|(_, _, t)| t.contains("schéma")));
    }
}
