//! Markdown → blocs de mise en page (CommonMark + tableaux, listes de tâches, barré).
//!
//! Le texte est lu par pulldown-cmark et réduit à quelques blocs simples que
//! `layout` sait placer sur des pages. Le HTML brut est ignoré (pas de moteur web).

use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::path::{Path, PathBuf};

/// Morceau de texte avec son style.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
    pub link: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Heading {
        level: u8,
        spans: Vec<Span>,
    },
    Paragraph(Vec<Span>),
    /// `start` = numéro du premier élément d'une liste numérotée.
    List {
        start: Option<u64>,
        items: Vec<ListItem>,
    },
    Code(String),
    Quote(Vec<Block>),
    Rule,
    Table {
        align: Vec<Alignment>,
        head: Vec<Vec<Span>>,
        rows: Vec<Vec<Vec<Span>>>,
    },
    Image {
        path: PathBuf,
        alt: String,
    },
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct ListItem {
    /// `Some(coché)` pour une liste de tâches.
    pub task: Option<bool>,
    pub blocks: Vec<Block>,
}

/// Tableau en cours de lecture.
#[derive(Default)]
struct TableState {
    align: Vec<Alignment>,
    head: Vec<Vec<Span>>,
    rows: Vec<Vec<Vec<Span>>>,
    /// Ligne en cours (cellules).
    row: Vec<Vec<Span>>,
}

/// Conteneur en cours de lecture (les blocs s'imbriquent : citations, listes).
enum Frame {
    Root(Vec<Block>),
    Quote(Vec<Block>),
    List { start: Option<u64>, items: Vec<ListItem> },
    Item(ListItem),
}

impl Frame {
    fn push(&mut self, b: Block) {
        match self {
            Frame::Root(v) | Frame::Quote(v) => v.push(b),
            Frame::Item(item) => item.blocks.push(b),
            // Texte directement dans une liste (cas rare) : nouvel élément.
            Frame::List { items, .. } => items.push(ListItem { task: None, blocks: vec![b] }),
        }
    }
}

#[derive(Default)]
struct Inline {
    spans: Vec<Span>,
    bold: u32,
    italic: u32,
    strike: u32,
    link: u32,
}

impl Inline {
    fn text(&mut self, t: &str, code: bool) {
        self.spans.push(Span { text: t.to_string(), bold: self.bold > 0, italic: self.italic > 0, strike: self.strike > 0, link: self.link > 0, code });
    }

    fn take(&mut self) -> Vec<Span> {
        std::mem::take(&mut self.spans)
    }
}

/// Lit un document Markdown. Les chemins d'images relatifs partent de `base`.
pub fn parse(text: &str, base: &Path) -> Vec<Block> {
    let opts = Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS | Options::ENABLE_STRIKETHROUGH;
    let mut stack = vec![Frame::Root(vec![])];
    let mut inline = Inline::default();
    let mut code: Option<String> = None;
    let mut heading: Option<u8> = None;
    let mut table: Option<TableState> = None;
    let mut images: Vec<Block> = vec![];
    let mut image: Option<(PathBuf, String)> = None;

    let flush_paragraph = |stack: &mut Vec<Frame>, inline: &mut Inline, images: &mut Vec<Block>| {
        let spans = inline.take();
        if spans.iter().any(|s| !s.text.trim().is_empty()) {
            stack.last_mut().unwrap().push(Block::Paragraph(spans));
        }
        for img in images.drain(..) {
            stack.last_mut().unwrap().push(img);
        }
    };

    for event in Parser::new_ext(text, opts) {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                heading = Some(match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    HeadingLevel::H4 => 4,
                    HeadingLevel::H5 => 5,
                    HeadingLevel::H6 => 6,
                })
            }
            Event::End(TagEnd::Heading(_)) => {
                let spans = inline.take();
                stack.last_mut().unwrap().push(Block::Heading { level: heading.take().unwrap_or(1), spans });
            }
            Event::Start(Tag::Paragraph) => {}
            Event::End(TagEnd::Paragraph) => flush_paragraph(&mut stack, &mut inline, &mut images),
            Event::Start(Tag::BlockQuote(_)) => stack.push(Frame::Quote(vec![])),
            Event::End(TagEnd::BlockQuote(_)) => {
                flush_paragraph(&mut stack, &mut inline, &mut images);
                if let Some(Frame::Quote(v)) = stack.pop() {
                    stack.last_mut().unwrap().push(Block::Quote(v));
                }
            }
            Event::Start(Tag::List(start)) => {
                flush_paragraph(&mut stack, &mut inline, &mut images);
                stack.push(Frame::List { start, items: vec![] })
            }
            Event::End(TagEnd::List(_)) => {
                if let Some(Frame::List { start, items }) = stack.pop() {
                    stack.last_mut().unwrap().push(Block::List { start, items });
                }
            }
            Event::Start(Tag::Item) => stack.push(Frame::Item(ListItem::default())),
            Event::End(TagEnd::Item) => {
                // Élément « serré » : son texte n'est pas dans un paragraphe.
                flush_paragraph(&mut stack, &mut inline, &mut images);
                if let Some(Frame::Item(item)) = stack.pop() {
                    if let Some(Frame::List { items, .. }) = stack.last_mut() {
                        items.push(item);
                    }
                }
            }
            Event::TaskListMarker(done) => {
                if let Some(Frame::Item(item)) = stack.last_mut() {
                    item.task = Some(done);
                }
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                flush_paragraph(&mut stack, &mut inline, &mut images);
                let _ = matches!(kind, CodeBlockKind::Fenced(_));
                code = Some(String::new());
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some(c) = code.take() {
                    stack.last_mut().unwrap().push(Block::Code(c.trim_end_matches('\n').to_string()));
                }
            }
            Event::Start(Tag::Table(align)) => table = Some(TableState { align, ..TableState::default() }),
            Event::Start(Tag::TableHead) => {}
            Event::End(TagEnd::TableHead) => {
                if let Some(t) = table.as_mut() {
                    t.head = std::mem::take(&mut t.row);
                }
            }
            Event::Start(Tag::TableRow) => {}
            Event::End(TagEnd::TableRow) => {
                if let Some(t) = table.as_mut() {
                    let row = std::mem::take(&mut t.row);
                    t.rows.push(row);
                }
            }
            Event::Start(Tag::TableCell) => {}
            Event::End(TagEnd::TableCell) => {
                let spans = inline.take();
                if let Some(t) = table.as_mut() {
                    t.row.push(spans);
                }
            }
            Event::End(TagEnd::Table) => {
                if let Some(t) = table.take() {
                    stack.last_mut().unwrap().push(Block::Table { align: t.align, head: t.head, rows: t.rows });
                }
            }
            Event::Start(Tag::Strong) => inline.bold += 1,
            Event::End(TagEnd::Strong) => inline.bold = inline.bold.saturating_sub(1),
            Event::Start(Tag::Emphasis) => inline.italic += 1,
            Event::End(TagEnd::Emphasis) => inline.italic = inline.italic.saturating_sub(1),
            Event::Start(Tag::Strikethrough) => inline.strike += 1,
            Event::End(TagEnd::Strikethrough) => inline.strike = inline.strike.saturating_sub(1),
            Event::Start(Tag::Link { .. }) => inline.link += 1,
            Event::End(TagEnd::Link) => inline.link = inline.link.saturating_sub(1),
            Event::Start(Tag::Image { dest_url, .. }) => {
                let url = dest_url.to_string();
                // Seules les images locales sont lues (aucun accès réseau pendant une conversion).
                let path = if url.contains("://") { PathBuf::new() } else { base.join(url.trim_start_matches("file:")) };
                image = Some((path, String::new()));
            }
            Event::End(TagEnd::Image) => {
                if let Some((path, alt)) = image.take() {
                    if path.as_os_str().is_empty() {
                        inline.text(&alt, false);
                    } else {
                        images.push(Block::Image { path, alt });
                    }
                }
            }
            Event::Text(t) => {
                if let Some(c) = code.as_mut() {
                    c.push_str(&t);
                } else if let Some((_, alt)) = image.as_mut() {
                    alt.push_str(&t);
                } else {
                    inline.text(&t, false);
                }
            }
            Event::Code(t) => inline.text(&t, true),
            Event::SoftBreak => inline.text(" ", false),
            Event::HardBreak => inline.text("\n", false),
            Event::Rule => {
                flush_paragraph(&mut stack, &mut inline, &mut images);
                stack.last_mut().unwrap().push(Block::Rule)
            }
            // HTML, notes de bas de page, formules : non pris en charge, ignorés.
            _ => {}
        }
    }
    flush_paragraph(&mut stack, &mut inline, &mut images);
    while stack.len() > 1 {
        let frame = stack.pop().unwrap();
        let block = match frame {
            Frame::Quote(v) => Block::Quote(v),
            Frame::List { start, items } => Block::List { start, items },
            Frame::Item(item) => Block::List { start: None, items: vec![item] },
            Frame::Root(_) => continue,
        };
        stack.last_mut().unwrap().push(block);
    }
    match stack.pop() {
        Some(Frame::Root(v)) => v,
        _ => vec![],
    }
}

/// Texte brut : un paragraphe préformaté par ligne (les lignes vides sont gardées).
pub fn plain(text: &str) -> Vec<Block> {
    vec![Block::Code(text.replace("\r\n", "\n").replace('\t', "    "))]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_blocks() {
        let md = "# Titre\n\nUn **gras** et *italique* avec `code`.\n\n- un\n- [x] fait\n\n1. a\n2. b\n\n> cité\n\n```\nfn main() {}\n```\n\n---\n";
        let blocks = parse(md, Path::new("."));
        assert!(matches!(&blocks[0], Block::Heading { level: 1, .. }));
        let Block::Paragraph(spans) = &blocks[1] else { panic!("paragraphe attendu") };
        assert!(spans.iter().any(|s| s.bold && s.text == "gras"));
        assert!(spans.iter().any(|s| s.code && s.text == "code"));
        let Block::List { start: None, items } = &blocks[2] else { panic!("liste attendue") };
        assert_eq!(items.len(), 2);
        assert_eq!(items[1].task, Some(true));
        assert!(matches!(&blocks[3], Block::List { start: Some(1), .. }));
        assert!(matches!(&blocks[4], Block::Quote(_)));
        assert_eq!(blocks[5], Block::Code("fn main() {}".into()));
        assert_eq!(blocks[6], Block::Rule);
    }

    #[test]
    fn parses_tables_and_images() {
        let md = "| A | B |\n|---|--:|\n| 1 | 2 |\n\n![logo](img/a.png)\n";
        let blocks = parse(md, Path::new("base"));
        let Block::Table { head, rows, align } = &blocks[0] else { panic!("tableau attendu") };
        assert_eq!(head.len(), 2);
        assert_eq!(rows.len(), 1);
        assert_eq!(align[1], Alignment::Right);
        let Block::Image { path, alt } = &blocks[1] else { panic!("image attendue") };
        assert_eq!(path, &Path::new("base").join("img/a.png"));
        assert_eq!(alt, "logo");
    }

    #[test]
    fn nested_lists() {
        let blocks = parse("- a\n  - b\n", Path::new("."));
        let Block::List { items, .. } = &blocks[0] else { panic!() };
        assert!(items[0].blocks.iter().any(|b| matches!(b, Block::List { .. })));
    }
}
