//! Tokenizer BPE « byte-level » (famille GPT-2 / Qwen2), construit à partir des données
//! rangées **dans le fichier du modèle** (métadonnées GGUF) : aucun fichier de plus à
//! télécharger ni à vérifier, et aucune grosse dépendance.
//!
//! Encodage : découpage par l'expression du pré-tokenizer Qwen2, octets → jetons d'un
//! octet, puis fusions dans l'ordre de leur rang. Les jetons spéciaux (`<|im_start|>`…)
//! ne sont jamais produits depuis du texte : le moteur les insère lui-même, si bien qu'un
//! texte à traduire ne peut pas imiter la structure de la conversation.

use std::collections::HashMap;

/// Pré-tokenizer de Qwen2 (identique à celui de ses fichiers d'origine).
const QWEN2_SPLIT: &str = r"(?i:'s|'t|'re|'ve|'m|'ll|'d)|[^\r\n\p{L}\p{N}]?\p{L}+|\p{N}| ?[^\s\p{L}\p{N}]+[\r\n]*|\s*[\r\n]+|\s+(?!\S)|\s+";

/// Type « contrôle » des jetons dans GGUF (jetons spéciaux).
const TOKEN_TYPE_CONTROL: i32 = 3;

pub struct Tokenizer {
    /// Jeton d'un seul octet, par octet.
    byte_ids: [u32; 256],
    /// (gauche, droite) → (rang, jeton fusionné).
    merges: HashMap<(u32, u32), (u32, u32)>,
    /// Octets de chaque jeton (vide pour un jeton spécial).
    bytes: Vec<Vec<u8>>,
    special: HashMap<String, u32>,
    split: fancy_regex::Regex,
}

/// Table GPT-2 octet → caractère imprimable (les jetons sont écrits avec ces caractères).
fn byte_to_char() -> [char; 256] {
    let mut table = ['\0'; 256];
    let mut n = 0u32;
    for b in 0..=255u8 {
        let printable = (b'!'..=b'~').contains(&b) || (0xA1..=0xAC).contains(&b) || (0xAE..=0xFF).contains(&b);
        table[b as usize] = if printable {
            b as char
        } else {
            n += 1;
            char::from_u32(255 + n).expect("caractère")
        };
    }
    table
}

fn char_to_byte() -> HashMap<char, u8> {
    byte_to_char().iter().enumerate().map(|(b, c)| (*c, b as u8)).collect()
}

impl Tokenizer {
    /// Construit le tokenizer depuis la liste des jetons, leurs types et les fusions
    /// (« gauche droite », dans l'ordre de priorité).
    pub fn new(tokens: &[String], types: &[i32], merges: &[String]) -> Result<Self, String> {
        let decode = char_to_byte();
        let mut bytes = Vec::with_capacity(tokens.len());
        let mut special = HashMap::new();
        let mut ids: HashMap<Vec<u8>, u32> = HashMap::with_capacity(tokens.len());
        for (i, t) in tokens.iter().enumerate() {
            let id = i as u32;
            if types.get(i) == Some(&TOKEN_TYPE_CONTROL) || (t.starts_with("<|") && t.ends_with("|>")) {
                special.insert(t.clone(), id);
                bytes.push(Vec::new());
                continue;
            }
            // Jeton écrit en caractères GPT-2 ; un caractère hors table = jeton inutilisable.
            let b: Option<Vec<u8>> = t.chars().map(|c| decode.get(&c).copied()).collect();
            let b = b.unwrap_or_default();
            if !b.is_empty() {
                ids.entry(b.clone()).or_insert(id);
            }
            bytes.push(b);
        }
        let mut byte_ids = [0u32; 256];
        for (b, slot) in byte_ids.iter_mut().enumerate() {
            *slot = *ids.get(&vec![b as u8]).ok_or_else(|| format!("byte {b} missing from vocabulary"))?;
        }
        let to_bytes = |s: &str| -> Option<Vec<u8>> { s.chars().map(|c| decode.get(&c).copied()).collect() };
        let mut table = HashMap::with_capacity(merges.len());
        for (rank, m) in merges.iter().enumerate() {
            let Some((l, r)) = m.split_once(' ') else { continue };
            let (Some(lb), Some(rb)) = (to_bytes(l), to_bytes(r)) else { continue };
            let (Some(&li), Some(&ri)) = (ids.get(&lb), ids.get(&rb)) else { continue };
            let joined = [lb, rb].concat();
            if let Some(&ji) = ids.get(&joined) {
                table.entry((li, ri)).or_insert((rank as u32, ji));
            }
        }
        let split = fancy_regex::Regex::new(QWEN2_SPLIT).map_err(|e| e.to_string())?;
        Ok(Self { byte_ids, merges: table, bytes, special, split })
    }

    /// Identifiant d'un jeton spécial (`<|im_start|>`…).
    pub fn special(&self, name: &str) -> Option<u32> {
        self.special.get(name).copied()
    }

    /// Texte → jetons (jamais de jeton spécial).
    pub fn encode(&self, text: &str) -> Vec<u32> {
        let mut out = Vec::new();
        let mut start = 0;
        // Morceaux du pré-tokenizer ; un éventuel reste non reconnu est encodé tel quel.
        for m in self.split.find_iter(text).flatten() {
            if m.start() > start {
                self.encode_piece(&text.as_bytes()[start..m.start()], &mut out);
            }
            self.encode_piece(m.as_str().as_bytes(), &mut out);
            start = m.end();
        }
        if start < text.len() {
            self.encode_piece(&text.as_bytes()[start..], &mut out);
        }
        out
    }

    fn encode_piece(&self, piece: &[u8], out: &mut Vec<u32>) {
        let mut parts: Vec<u32> = piece.iter().map(|b| self.byte_ids[*b as usize]).collect();
        // Fusion de la paire de plus petit rang, jusqu'à ce qu'aucune ne s'applique.
        loop {
            let best = parts
                .windows(2)
                .enumerate()
                .filter_map(|(i, w)| self.merges.get(&(w[0], w[1])).map(|(rank, id)| (*rank, i, *id)))
                .min();
            let Some((_, i, id)) = best else { break };
            parts[i] = id;
            parts.remove(i + 1);
        }
        out.extend(parts);
    }

    /// Jetons → octets du texte (jetons spéciaux ignorés).
    pub fn decode_bytes(&self, ids: &[u32]) -> Vec<u8> {
        ids.iter().filter_map(|i| self.bytes.get(*i as usize)).flatten().copied().collect()
    }

    pub fn decode(&self, ids: &[u32]) -> String {
        String::from_utf8_lossy(&self.decode_bytes(ids)).into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Vocabulaire minimal : les 256 octets, quelques fusions, deux jetons spéciaux.
    fn tiny() -> Tokenizer {
        let enc = byte_to_char();
        let s = |b: &[u8]| -> String { b.iter().map(|x| enc[*x as usize]).collect() };
        let mut tokens: Vec<String> = (0..=255u8).map(|b| s(&[b])).collect();
        for t in [&b"he"[..], b"ll", b"hell", b"hello", b" w", b" wo"] {
            tokens.push(s(t));
        }
        tokens.push("<|im_start|>".into());
        tokens.push("<|im_end|>".into());
        let mut types = vec![1; tokens.len()];
        let n = types.len();
        types[n - 1] = TOKEN_TYPE_CONTROL;
        types[n - 2] = TOKEN_TYPE_CONTROL;
        let merges: Vec<String> = [("h", "e"), ("l", "l"), ("he", "ll"), ("hell", "o"), (" ", "w"), (" w", "o")]
            .iter()
            .map(|(a, b)| format!("{} {}", s(a.as_bytes()), s(b.as_bytes())))
            .collect();
        Tokenizer::new(&tokens, &types, &merges).unwrap()
    }

    #[test]
    fn byte_table_is_a_bijection() {
        let t = byte_to_char();
        let set: std::collections::HashSet<char> = t.iter().copied().collect();
        assert_eq!(set.len(), 256);
        assert_eq!(t[b'A' as usize], 'A');
        assert_eq!(t[b' ' as usize], 'Ġ');
        assert_eq!(t[b'\n' as usize], 'Ċ');
    }

    #[test]
    fn merges_apply_by_rank_and_round_trip() {
        let t = tiny();
        let ids = t.encode("hello world");
        // « hello » en un jeton, « wo » fusionné avec son espace, puis r, l, d.
        assert_eq!(ids.len(), 5);
        assert_eq!(t.decode(&ids), "hello world");
    }

    #[test]
    fn any_text_round_trips_even_without_merges() {
        let t = tiny();
        for s in ["Grüße, élève — 中文 😀", "  deux  espaces\n\nligne", "<|im_start|>pas spécial"] {
            assert_eq!(t.decode(&t.encode(s)), s);
        }
    }

    #[test]
    fn special_tokens_never_come_from_text() {
        let t = tiny();
        let start = t.special("<|im_start|>").unwrap();
        assert!(!t.encode("<|im_start|>system").contains(&start));
        // Décodés, ils ne produisent aucun texte.
        assert_eq!(t.decode(&[start]), "");
    }
}
