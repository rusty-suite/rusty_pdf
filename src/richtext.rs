//! Texte riche des zones de saisie directe : paragraphes, morceaux stylés (police, taille,
//! couleur, gras, italique, souligné), alignement et listes.
//!
//! Module pur : édition (insertion, suppression, styles sur une sélection) et mise en page
//! (retours à la ligne, positions du curseur). L'éditeur à l'écran et l'écriture dans le PDF
//! utilisent la même mise en page : ce qui est tapé est exactement ce qui sera imprimé.
//!
//! Une position est (paragraphe, nombre de caractères depuis le début du paragraphe).

use crate::fonts::{self, FontKey};
use crate::model::{Align, Color, TextStyle};

/// Style d'un morceau de texte.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RunStyle {
    pub font: FontKey,
    pub size: f32,
    pub color: Color,
    pub underline: bool,
}

impl From<TextStyle> for RunStyle {
    fn from(s: TextStyle) -> Self {
        RunStyle { font: s.font, size: s.size, color: s.color, underline: false }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub text: String,
    pub style: RunStyle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum ListKind {
    #[default]
    None,
    Bullet,
    Numbered,
}

/// Paragraphe : toujours au moins un morceau (éventuellement vide, il porte alors le style
/// du texte qui sera tapé).
#[derive(Clone, Debug, PartialEq)]
pub struct Paragraph {
    pub runs: Vec<Run>,
    pub align: Align,
    pub list: ListKind,
}

/// Position du curseur.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default, Hash)]
pub struct Pos {
    pub para: usize,
    pub offset: usize,
}

impl Pos {
    pub fn new(para: usize, offset: usize) -> Pos {
        Pos { para, offset }
    }
}

/// Texte riche : toujours au moins un paragraphe.
#[derive(Clone, Debug, PartialEq)]
pub struct RichText {
    pub paragraphs: Vec<Paragraph>,
}

// ── Paragraphes ──────────────────────────────────────────────────────────────

/// Index d'octet du `n`-ième caractère (ou fin de chaîne).
fn byte_at(s: &str, n: usize) -> usize {
    s.char_indices().nth(n).map(|(i, _)| i).unwrap_or(s.len())
}

impl Paragraph {
    fn empty(style: RunStyle, align: Align, list: ListKind) -> Paragraph {
        Paragraph { runs: vec![Run { text: String::new(), style }], align, list }
    }

    pub fn len(&self) -> usize {
        self.runs.iter().map(|r| r.text.chars().count()).sum()
    }

    pub fn text(&self) -> String {
        self.runs.iter().map(|r| r.text.as_str()).collect()
    }

    /// Style du caractère avant `offset` (celui que l'on prolonge en tapant).
    pub fn style_at(&self, offset: usize) -> RunStyle {
        let mut n = 0;
        for r in &self.runs {
            let len = r.text.chars().count();
            if offset > n && offset <= n + len {
                return r.style;
            }
            n += len;
        }
        self.runs.first().map(|r| r.style).unwrap_or_else(|| TextStyle::default().into())
    }

    /// Coupe les morceaux à `offset` : (avant, après). Chaque moitié garde au moins un morceau.
    fn split(&self, offset: usize) -> (Vec<Run>, Vec<Run>) {
        let (mut left, mut right) = (vec![], vec![]);
        let mut n = 0;
        for r in &self.runs {
            let len = r.text.chars().count();
            if n + len <= offset {
                left.push(r.clone());
            } else if n >= offset {
                right.push(r.clone());
            } else {
                let b = byte_at(&r.text, offset - n);
                left.push(Run { text: r.text[..b].to_string(), style: r.style });
                right.push(Run { text: r.text[b..].to_string(), style: r.style });
            }
            n += len;
        }
        let style = self.style_at(offset);
        if left.is_empty() {
            left.push(Run { text: String::new(), style });
        }
        if right.is_empty() {
            right.push(Run { text: String::new(), style });
        }
        (left, right)
    }

    /// Fusionne les morceaux voisins de même style et retire les morceaux vides superflus.
    fn normalize(&mut self) {
        let fallback = self.runs.first().map(|r| r.style);
        let mut out: Vec<Run> = vec![];
        for r in self.runs.drain(..) {
            if r.text.is_empty() {
                continue;
            }
            match out.last_mut() {
                Some(last) if last.style == r.style => last.text.push_str(&r.text),
                _ => out.push(r),
            }
        }
        if out.is_empty() {
            out.push(Run { text: String::new(), style: fallback.unwrap_or_else(|| TextStyle::default().into()) });
        }
        self.runs = out;
    }

    /// Caractères avec leur style.
    fn chars(&self) -> Vec<(char, RunStyle)> {
        self.runs.iter().flat_map(|r| r.text.chars().map(move |c| (c, r.style))).collect()
    }
}

// ── Édition ──────────────────────────────────────────────────────────────────

impl RichText {
    pub fn new(style: RunStyle, align: Align) -> RichText {
        RichText { paragraphs: vec![Paragraph::empty(style, align, ListKind::None)] }
    }

    /// Texte simple (lignes = paragraphes), un seul style.
    pub fn plain(text: &str, style: RunStyle, align: Align) -> RichText {
        let mut rt = RichText::new(style, align);
        rt.insert(Pos::default(), text, style);
        rt
    }

    pub fn is_empty(&self) -> bool {
        self.paragraphs.iter().all(|p| p.text().trim().is_empty())
    }

    pub fn end(&self) -> Pos {
        let last = self.paragraphs.len() - 1;
        Pos::new(last, self.paragraphs[last].len())
    }

    pub fn clamp(&self, p: Pos) -> Pos {
        let para = p.para.min(self.paragraphs.len() - 1);
        Pos::new(para, p.offset.min(self.paragraphs[para].len()))
    }

    pub fn style_at(&self, p: Pos) -> RunStyle {
        let p = self.clamp(p);
        self.paragraphs[p.para].style_at(p.offset)
    }

    /// Texte complet, paragraphes séparés par des retours à la ligne.
    #[cfg(test)]
    pub fn text(&self) -> String {
        self.paragraphs.iter().map(|p| p.text()).collect::<Vec<_>>().join("\n")
    }

    /// Texte entre deux positions.
    pub fn slice(&self, a: Pos, b: Pos) -> String {
        let (a, b) = order(self.clamp(a), self.clamp(b));
        let mut out = String::new();
        for i in a.para..=b.para {
            let t = self.paragraphs[i].text();
            let from = if i == a.para { a.offset } else { 0 };
            let to = if i == b.para { b.offset } else { t.chars().count() };
            out.push_str(&t[byte_at(&t, from)..byte_at(&t, to)]);
            if i != b.para {
                out.push('\n');
            }
        }
        out
    }

    /// Insère `text` (retours à la ligne = nouveaux paragraphes). Renvoie la position après.
    pub fn insert(&mut self, at: Pos, text: &str, style: RunStyle) -> Pos {
        let mut pos = self.clamp(at);
        for (i, part) in text.replace("\r\n", "\n").split('\n').enumerate() {
            if i > 0 {
                pos = self.split(pos);
            }
            if part.is_empty() {
                continue;
            }
            let p = &mut self.paragraphs[pos.para];
            let (mut left, right) = p.split(pos.offset);
            left.push(Run { text: part.to_string(), style });
            left.extend(right);
            p.runs = left;
            p.normalize();
            pos.offset += part.chars().count();
        }
        pos
    }

    /// Nouveau paragraphe à `at` (même alignement et même liste). Renvoie le début du nouveau.
    pub fn split(&mut self, at: Pos) -> Pos {
        let at = self.clamp(at);
        let p = &mut self.paragraphs[at.para];
        let (left, right) = p.split(at.offset);
        let (align, list) = (p.align, p.list);
        p.runs = left;
        p.normalize();
        let mut next = Paragraph { runs: right, align, list };
        next.normalize();
        self.paragraphs.insert(at.para + 1, next);
        Pos::new(at.para + 1, 0)
    }

    /// Supprime le texte entre deux positions. Renvoie la position du début.
    pub fn delete(&mut self, a: Pos, b: Pos) -> Pos {
        let (a, b) = order(self.clamp(a), self.clamp(b));
        if a == b {
            return a;
        }
        let (left, _) = self.paragraphs[a.para].split(a.offset);
        let (_, right) = self.paragraphs[b.para].split(b.offset);
        let first = &mut self.paragraphs[a.para];
        first.runs = left;
        first.runs.extend(right);
        first.normalize();
        self.paragraphs.drain(a.para + 1..=b.para);
        a
    }

    /// Retour arrière. En début de paragraphe : sort d'abord de la liste, puis rejoint le
    /// paragraphe précédent (comme un traitement de texte).
    pub fn backspace(&mut self, at: Pos) -> Pos {
        let at = self.clamp(at);
        if at.offset > 0 {
            return self.delete(Pos::new(at.para, at.offset - 1), at);
        }
        if self.paragraphs[at.para].list != ListKind::None {
            self.paragraphs[at.para].list = ListKind::None;
            return at;
        }
        if at.para == 0 {
            return at;
        }
        let prev = Pos::new(at.para - 1, self.paragraphs[at.para - 1].len());
        self.delete(prev, at)
    }

    /// Suppression vers l'avant.
    pub fn delete_forward(&mut self, at: Pos) -> Pos {
        let at = self.clamp(at);
        let next = if at.offset < self.paragraphs[at.para].len() {
            Pos::new(at.para, at.offset + 1)
        } else if at.para + 1 < self.paragraphs.len() {
            Pos::new(at.para + 1, 0)
        } else {
            return at;
        };
        self.delete(at, next)
    }

    /// Applique un changement de style au texte entre deux positions.
    pub fn apply(&mut self, a: Pos, b: Pos, f: impl Fn(&mut RunStyle)) {
        let (a, b) = order(self.clamp(a), self.clamp(b));
        for i in a.para..=b.para {
            let p = &mut self.paragraphs[i];
            let len = p.len();
            let from = if i == a.para { a.offset } else { 0 };
            let to = if i == b.para { b.offset } else { len };
            if from >= to {
                continue;
            }
            let (left, rest) = p.split(from);
            let tmp = Paragraph { runs: rest, align: p.align, list: p.list };
            let (mut mid, right) = tmp.split(to - from);
            for r in &mut mid {
                f(&mut r.style);
            }
            p.runs = left;
            p.runs.extend(mid);
            p.runs.extend(right);
            p.normalize();
        }
    }

    /// Le texte de la sélection est-il entièrement dans ce style (gras, italique…) ?
    #[cfg(test)]
    pub fn all(&self, a: Pos, b: Pos, test: impl Fn(&RunStyle) -> bool) -> bool {
        let (a, b) = order(self.clamp(a), self.clamp(b));
        let mut any = false;
        for i in a.para..=b.para {
            let p = &self.paragraphs[i];
            let from = if i == a.para { a.offset } else { 0 };
            let to = if i == b.para { b.offset } else { p.len() };
            for (n, (_, s)) in p.chars().iter().enumerate() {
                if n >= from && n < to {
                    any = true;
                    if !test(s) {
                        return false;
                    }
                }
            }
        }
        any
    }

    /// Paragraphes concernés par une sélection.
    pub fn paragraphs_in(&self, a: Pos, b: Pos) -> std::ops::RangeInclusive<usize> {
        let (a, b) = order(self.clamp(a), self.clamp(b));
        a.para..=b.para
    }

    pub fn set_align(&mut self, a: Pos, b: Pos, align: Align) {
        for i in self.paragraphs_in(a, b) {
            self.paragraphs[i].align = align;
        }
    }

    /// Met les paragraphes en liste, ou les en retire s'ils y sont déjà tous.
    pub fn toggle_list(&mut self, a: Pos, b: Pos, kind: ListKind) {
        let range = self.paragraphs_in(a, b);
        let all = range.clone().all(|i| self.paragraphs[i].list == kind);
        for i in range {
            self.paragraphs[i].list = if all { ListKind::None } else { kind };
        }
    }

    /// Mot autour d'une position (double-clic).
    pub fn word_at(&self, at: Pos) -> (Pos, Pos) {
        let at = self.clamp(at);
        let chars: Vec<char> = self.paragraphs[at.para].text().chars().collect();
        let is_word = |c: char| c.is_alphanumeric() || c == '\'' || c == '-' || c == '_';
        let mut s = at.offset;
        while s > 0 && is_word(chars[s - 1]) {
            s -= 1;
        }
        let mut e = at.offset;
        while e < chars.len() && is_word(chars[e]) {
            e += 1;
        }
        (Pos::new(at.para, s), Pos::new(at.para, e))
    }

    /// Position précédente / suivante (traverse les paragraphes).
    pub fn left(&self, at: Pos) -> Pos {
        if at.offset > 0 {
            Pos::new(at.para, at.offset - 1)
        } else if at.para > 0 {
            Pos::new(at.para - 1, self.paragraphs[at.para - 1].len())
        } else {
            at
        }
    }

    pub fn right(&self, at: Pos) -> Pos {
        if at.offset < self.paragraphs[at.para].len() {
            Pos::new(at.para, at.offset + 1)
        } else if at.para + 1 < self.paragraphs.len() {
            Pos::new(at.para + 1, 0)
        } else {
            at
        }
    }

    /// Valeur de hachage du contenu (empreinte du document).
    pub fn hash_into(&self, h: &mut impl std::hash::Hasher) {
        use std::hash::Hash;
        for p in &self.paragraphs {
            (p.align as u8, p.list).hash(h);
            for r in &p.runs {
                r.text.hash(h);
                (r.style.font, r.style.size.to_bits(), r.style.color, r.style.underline).hash(h);
            }
        }
    }
}

fn order(a: Pos, b: Pos) -> (Pos, Pos) {
    if a <= b {
        (a, b)
    } else {
        (b, a)
    }
}

// ── Mise en page ─────────────────────────────────────────────────────────────

/// Morceau d'une ligne dessiné d'un seul tenant.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub x: f32,
    pub text: String,
    pub style: RunStyle,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub para: usize,
    /// Positions de début et de fin dans le paragraphe.
    pub start: usize,
    pub end: usize,
    pub top: f32,
    pub height: f32,
    /// Ligne de base, depuis le haut de la zone.
    pub baseline: f32,
    /// Abscisse du curseur pour chaque position de `start` à `end` inclus.
    pub carets: Vec<f32>,
    pub pieces: Vec<Piece>,
    /// Puce ou numéro de liste (première ligne du paragraphe).
    pub marker: Option<Piece>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub lines: Vec<Line>,
    pub height: f32,
}

fn char_w(c: char, s: &RunStyle) -> f32 {
    let mut b = [0u8; 4];
    fonts::text_width(s.font, s.size, c.encode_utf8(&mut b))
}

/// Retrait des paragraphes en liste, en fonction de la taille du texte.
fn list_indent(size: f32) -> f32 {
    size * 1.6
}

pub fn layout(rt: &RichText, width: f32) -> Layout {
    let mut lines = vec![];
    let mut top = 0.0;
    let mut number = 0;
    for (pi, p) in rt.paragraphs.iter().enumerate() {
        let chars = p.chars();
        let base = p.style_at(0);
        number = if p.list == ListKind::Numbered { number + 1 } else { 0 };
        let indent = if p.list == ListKind::None { 0.0 } else { list_indent(base.size) };
        let avail = (width - indent).max(base.size);
        let widths: Vec<f32> = chars.iter().map(|(c, s)| char_w(*c, s)).collect();
        // Coupures : à l'espace la plus proche avant le dépassement, sinon au caractère.
        let mut breaks = vec![];
        let (mut start, mut w, mut last_space) = (0usize, 0.0f32, None::<usize>);
        for (i, (c, _)) in chars.iter().enumerate() {
            if w + widths[i] > avail && i > start && *c != ' ' {
                let at = match last_space {
                    Some(s) if s > start => s,
                    _ => i,
                };
                breaks.push((start, at));
                start = at;
                w = widths[start..i].iter().sum();
                last_space = None;
            }
            w += widths[i];
            if *c == ' ' {
                last_space = Some(i + 1);
            }
        }
        breaks.push((start, chars.len()));
        for (li, (s, e)) in breaks.into_iter().enumerate() {
            let styles: Vec<RunStyle> = if s < e { chars[s..e].iter().map(|(_, st)| *st).collect() } else { vec![p.style_at(s)] };
            let height = styles.iter().map(|st| fonts::line_height(st.size)).fold(0.0, f32::max);
            let ascent = styles.iter().map(|st| fonts::ascent(st.font, st.size)).fold(0.0, f32::max);
            // Largeur visible : sans les espaces de fin de ligne (alignement juste).
            let mut vis_end = e;
            while vis_end > s && chars[vis_end - 1].0 == ' ' {
                vis_end -= 1;
            }
            let visible: f32 = widths[s..vis_end].iter().sum();
            let shift = match p.align {
                Align::Left => 0.0,
                Align::Center => (avail - visible) / 2.0,
                Align::Right => avail - visible,
            }
            .max(0.0);
            let x0 = indent + shift;
            let mut carets = Vec::with_capacity(e - s + 1);
            let mut x = x0;
            carets.push(x);
            for wi in &widths[s..e] {
                x += wi;
                carets.push(x);
            }
            let mut pieces: Vec<Piece> = vec![];
            for (k, (c, st)) in chars[s..e].iter().enumerate() {
                match pieces.last_mut() {
                    Some(last) if last.style == *st => last.text.push(*c),
                    _ => pieces.push(Piece { x: carets[k], text: c.to_string(), style: *st }),
                }
            }
            let marker = (li == 0 && p.list != ListKind::None).then(|| {
                let text = if p.list == ListKind::Bullet { "•".to_string() } else { format!("{number}.") };
                let style = RunStyle { underline: false, ..base };
                let mw = fonts::text_width(style.font, style.size, &text);
                Piece { x: (indent - mw - base.size * 0.4).max(0.0), text, style }
            });
            lines.push(Line { para: pi, start: s, end: e, top, height, baseline: top + ascent, carets, pieces, marker });
            top += height;
        }
    }
    Layout { lines, height: top }
}

impl Layout {
    /// Ligne qui porte le curseur (une coupure appartient à la ligne suivante).
    pub fn line_of(&self, p: Pos) -> usize {
        let mut found = 0;
        for (i, l) in self.lines.iter().enumerate() {
            if l.para == p.para && p.offset >= l.start && p.offset <= l.end {
                found = i;
                if p.offset < l.end {
                    break;
                }
            }
        }
        found
    }

    /// Curseur : (x, haut, hauteur) dans la zone.
    pub fn caret(&self, p: Pos) -> (f32, f32, f32) {
        let l = &self.lines[self.line_of(p)];
        let x = l.carets.get(p.offset.saturating_sub(l.start)).copied().unwrap_or(0.0);
        (x, l.top, l.height)
    }

    /// Position la plus proche d'un point de la zone.
    pub fn hit(&self, x: f32, y: f32) -> Pos {
        let i = self.lines.iter().position(|l| y < l.top + l.height).unwrap_or(self.lines.len().saturating_sub(1));
        self.hit_line(i, x)
    }

    /// Position la plus proche de `x` sur une ligne donnée.
    pub fn hit_line(&self, i: usize, x: f32) -> Pos {
        let Some(l) = self.lines.get(i) else {
            return Pos::default();
        };
        let k = l.carets.iter().enumerate().min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs())).map(|(k, _)| k).unwrap_or(0);
        Pos::new(l.para, l.start + k)
    }

    /// Rectangles de sélection (x, haut, largeur, hauteur) entre deux positions.
    pub fn selection(&self, a: Pos, b: Pos) -> Vec<(f32, f32, f32, f32)> {
        let (a, b) = order(a, b);
        let mut out = vec![];
        for l in &self.lines {
            let ls = Pos::new(l.para, l.start);
            let le = Pos::new(l.para, l.end);
            if le < a || ls > b || a == b {
                continue;
            }
            let from = if a > ls { a.offset - l.start } else { 0 };
            let to = if b < le { b.offset - l.start } else { l.end - l.start };
            let (x0, x1) = (l.carets[from], l.carets[to]);
            // Fin de paragraphe sélectionnée : petite marque visible.
            let x1 = if b > le && x1 - x0 < 1.0 { x0 + 4.0 } else { x1 };
            out.push((x0, l.top, x1 - x0, l.height));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fonts::Family;

    fn style() -> RunStyle {
        TextStyle::default().into()
    }

    fn bold(s: &mut RunStyle) {
        s.font.bold = true;
    }

    #[test]
    fn insert_split_and_join() {
        let mut t = RichText::new(style(), Align::Left);
        let p = t.insert(Pos::default(), "Bonjour monde", style());
        assert_eq!(p, Pos::new(0, 13));
        let p = t.split(Pos::new(0, 7));
        assert_eq!(t.text(), "Bonjour\n monde");
        assert_eq!(p, Pos::new(1, 0));
        let p = t.backspace(p);
        assert_eq!(t.text(), "Bonjour monde");
        assert_eq!(p, Pos::new(0, 7));
        let p = t.insert(p, "\nà\ntous", style());
        assert_eq!(t.paragraphs.len(), 3);
        assert_eq!(p, Pos::new(2, 4));
        t.delete(Pos::new(0, 3), Pos::new(2, 1));
        assert_eq!(t.text(), "Bonous monde");
    }

    #[test]
    fn style_on_a_selection_splits_runs() {
        let mut t = RichText::plain("un deux trois", style(), Align::Left);
        t.apply(Pos::new(0, 3), Pos::new(0, 7), bold);
        let runs = &t.paragraphs[0].runs;
        assert_eq!(runs.len(), 3);
        assert_eq!(runs[1].text, "deux");
        assert!(runs[1].style.font.bold && !runs[0].style.font.bold);
        assert!(t.all(Pos::new(0, 3), Pos::new(0, 7), |s| s.font.bold));
        assert!(!t.all(Pos::new(0, 0), Pos::new(0, 7), |s| s.font.bold));
        // Annuler le gras refusionne les morceaux.
        t.apply(Pos::new(0, 0), Pos::new(0, 13), |s| s.font.bold = false);
        assert_eq!(t.paragraphs[0].runs.len(), 1);
        // Taper après un mot gras prolonge le gras.
        t.apply(Pos::new(0, 3), Pos::new(0, 7), bold);
        assert!(t.style_at(Pos::new(0, 7)).font.bold);
    }

    #[test]
    fn utf8_offsets_are_characters() {
        let mut t = RichText::plain("été", style(), Align::Left);
        t.insert(Pos::new(0, 1), "x", style());
        assert_eq!(t.text(), "éxté");
        assert_eq!(t.slice(Pos::new(0, 0), Pos::new(0, 2)), "éx");
        t.delete_forward(Pos::new(0, 0));
        assert_eq!(t.text(), "xté");
    }

    #[test]
    fn lists_toggle_and_backspace_leaves_list_first() {
        let mut t = RichText::plain("a\nb", style(), Align::Left);
        t.toggle_list(Pos::new(0, 0), Pos::new(1, 0), ListKind::Bullet);
        assert!(t.paragraphs.iter().all(|p| p.list == ListKind::Bullet));
        let p = t.backspace(Pos::new(1, 0));
        assert_eq!((p, t.paragraphs[1].list, t.paragraphs.len()), (Pos::new(1, 0), ListKind::None, 2));
        t.toggle_list(Pos::new(0, 0), Pos::new(0, 0), ListKind::Bullet);
        assert_eq!(t.paragraphs[0].list, ListKind::None);
    }

    #[test]
    fn layout_wraps_within_width() {
        let t = RichText::plain(&"mot ".repeat(40), style(), Align::Left);
        let l = layout(&t, 150.0);
        assert!(l.lines.len() > 3);
        for line in &l.lines {
            let visible = line.pieces.iter().map(|p| p.x + fonts::text_width(p.style.font, p.style.size, p.text.trim_end())).fold(0.0, f32::max);
            assert!(visible <= 150.5, "ligne trop large : {visible}");
        }
        assert!((l.height - l.lines.len() as f32 * fonts::line_height(12.0)).abs() < 0.01);
    }

    #[test]
    fn carets_and_hit_testing_agree() {
        let t = RichText::plain("abc def\nghi", style(), Align::Left);
        let l = layout(&t, 400.0);
        let (x, top, _) = l.caret(Pos::new(0, 4));
        assert_eq!(l.hit(x + 0.1, top + 1.0), Pos::new(0, 4));
        let (x2, top2, _) = l.caret(Pos::new(1, 2));
        assert!(top2 > top);
        assert_eq!(l.hit(x2, top2 + 1.0), Pos::new(1, 2));
        assert_eq!(l.selection(Pos::new(0, 1), Pos::new(1, 1)).len(), 2);
    }

    #[test]
    fn alignment_and_markers() {
        let mut t = RichText::plain("x", style(), Align::Right);
        let l = layout(&t, 200.0);
        assert!(l.lines[0].carets[0] > 180.0);
        t.paragraphs[0].align = Align::Left;
        t.toggle_list(Pos::default(), Pos::default(), ListKind::Numbered);
        t.split(t.end());
        let l = layout(&t, 200.0);
        assert_eq!(l.lines[0].marker.as_ref().unwrap().text, "1.");
        assert_eq!(l.lines[1].marker.as_ref().unwrap().text, "2.");
        assert!(l.lines[0].carets[0] > 10.0);
    }

    #[test]
    fn mixed_sizes_take_the_tallest_line() {
        let mut t = RichText::plain("petit GRAND", style(), Align::Left);
        t.apply(Pos::new(0, 6), Pos::new(0, 11), |s| {
            s.size = 30.0;
            s.font = FontKey::new(Family::Serif, false, false);
        });
        let l = layout(&t, 500.0);
        assert!((l.lines[0].height - fonts::line_height(30.0)).abs() < 0.01);
    }
}
