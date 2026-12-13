//! Moteur intégré : modèle Qwen2 quantifié (GGUF) exécuté sur le processeur par candle
//! (Rust pur). Le modèle reste chargé entre deux traductions ; son fichier est vérifié
//! (SHA-256) avant chaque premier chargement.

use super::bpe::Tokenizer;
use super::catalog::ModelInfo;
use super::{download, Error};
use candle_core::quantized::gguf_file;
use candle_core::{Device, Tensor};
use candle_transformers::models::quantized_qwen2::ModelWeights;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// Jetons de texte au plus par morceau envoyé au modèle (un paragraphe, en pratique).
pub const MAX_INPUT_TOKENS: usize = 3000;
/// Pénalité de répétition : évite qu'un petit modèle boucle sur une phrase.
const REPEAT_PENALTY: f32 = 1.1;
const REPEAT_WINDOW: usize = 64;

struct Loaded {
    weights: ModelWeights,
    tok: Tokenizer,
    im_start: u32,
    im_end: u32,
    end_of_text: Option<u32>,
}

/// Modèle intégré (chargé à la première traduction).
pub struct Engine {
    model: &'static ModelInfo,
    path: PathBuf,
    loaded: Mutex<Option<Loaded>>,
}

fn other(e: impl std::fmt::Display) -> Error {
    Error::Other(e.to_string())
}

fn strings(ct: &gguf_file::Content, key: &str) -> Result<Vec<String>, Error> {
    let v = ct.metadata.get(key).ok_or_else(|| other(format!("{key} missing")))?;
    v.to_vec().map_err(other)?.iter().map(|x| x.to_string().cloned().map_err(other)).collect()
}

impl Engine {
    pub fn new(model: &'static ModelInfo, dir: &std::path::Path) -> Self {
        Self { model, path: download::path(model, dir), loaded: Mutex::new(None) }
    }

    pub fn model(&self) -> &'static ModelInfo {
        self.model
    }

    fn load(&self, cancel: &AtomicBool) -> Result<Loaded, Error> {
        if !download::installed(self.model, self.path.parent().unwrap_or(&self.path)) {
            return Err(Error::NotInstalled);
        }
        // Fichier modifié depuis le téléchargement : refusé (il serait lu tel quel).
        if download::sha256_file(&self.path, Some(cancel))? != self.model.sha256 {
            return Err(Error::Corrupt);
        }
        let mut file = std::fs::File::open(&self.path).map_err(other)?;
        let ct = gguf_file::Content::read(&mut file).map_err(other)?;
        let tokens = strings(&ct, "tokenizer.ggml.tokens")?;
        let merges = strings(&ct, "tokenizer.ggml.merges")?;
        let types: Vec<i32> = match ct.metadata.get("tokenizer.ggml.token_type") {
            Some(v) => v.to_vec().map_err(other)?.iter().map(|x| x.to_i32().unwrap_or(1)).collect(),
            None => vec![],
        };
        let tok = Tokenizer::new(&tokens, &types, &merges).map_err(Error::Other)?;
        let im_start = tok.special("<|im_start|>").ok_or_else(|| other("<|im_start|> missing"))?;
        let im_end = tok.special("<|im_end|>").ok_or_else(|| other("<|im_end|> missing"))?;
        let end_of_text = tok.special("<|endoftext|>");
        let weights = ModelWeights::from_gguf(ct, &mut file, &Device::Cpu).map_err(other)?;
        Ok(Loaded { weights, tok, im_start, im_end, end_of_text })
    }

    /// Réponse du modèle à une consigne (`system`) et un texte (`user`).
    pub fn chat(&self, system: &str, user: &str, cancel: &AtomicBool) -> Result<String, Error> {
        let mut guard = self.loaded.lock().map_err(|_| other("engine lock"))?;
        if guard.is_none() {
            *guard = Some(self.load(cancel)?);
        }
        let m = guard.as_mut().expect("modèle chargé");
        let input = m.tok.encode(user);
        if input.len() > MAX_INPUT_TOKENS {
            return Err(Error::TooLong);
        }
        // Gabarit de conversation de Qwen2 ; les jetons spéciaux sont posés ici seulement.
        let nl = m.tok.encode("\n");
        let mut prompt = vec![m.im_start];
        prompt.extend(m.tok.encode("system\n"));
        prompt.extend(m.tok.encode(system));
        prompt.push(m.im_end);
        prompt.extend(&nl);
        prompt.push(m.im_start);
        prompt.extend(m.tok.encode("user\n"));
        prompt.extend(&input);
        prompt.push(m.im_end);
        prompt.extend(&nl);
        prompt.push(m.im_start);
        prompt.extend(m.tok.encode("assistant\n"));
        // Une traduction fait rarement plus du double de l'original.
        let max_new = input.len() * 2 + 64;
        m.weights.clear_kv_cache();
        let mut out: Vec<u32> = Vec::new();
        let mut next_input = prompt.clone();
        let mut pos = 0;
        for _ in 0..max_new {
            if cancel.load(Ordering::Relaxed) {
                return Err(Error::Cancelled);
            }
            let x = Tensor::new(next_input.as_slice(), &Device::Cpu).and_then(|t| t.unsqueeze(0)).map_err(other)?;
            let logits = m.weights.forward(&x, pos).and_then(|l| l.squeeze(0)).map_err(other)?;
            pos += next_input.len();
            let start = out.len().saturating_sub(REPEAT_WINDOW);
            let logits = candle_transformers::utils::apply_repeat_penalty(&logits, REPEAT_PENALTY, &out[start..]).map_err(other)?;
            // Choix glouton : la traduction la plus probable, reproductible.
            let next = logits.argmax(0).and_then(|t| t.to_scalar::<u32>()).map_err(other)?;
            if next == m.im_end || Some(next) == m.end_of_text {
                break;
            }
            out.push(next);
            next_input = vec![next];
        }
        Ok(m.tok.decode(&out))
    }

    /// Libère la mémoire du modèle (changement de modèle, suppression du fichier).
    pub fn unload(&self) {
        if let Ok(mut g) = self.loaded.lock() {
            *g = None;
        }
    }
}

/// Essais avec le vrai modèle (téléchargé une fois) : lancés à la main avec
/// `RUSTY_PDF_MODELS_DIR=<dossier> [RUSTY_PDF_MODEL=<id>] cargo test --release -- --ignored real_model`.
#[cfg(test)]
mod real_model {
    use super::*;
    use crate::translate::catalog::MODELS;
    use crate::translate::download::Progress;

    fn engine() -> Engine {
        let dir = PathBuf::from(std::env::var("RUSTY_PDF_MODELS_DIR").expect("RUSTY_PDF_MODELS_DIR"));
        // Modèle essayé : `RUSTY_PDF_MODEL=<id>` (le plus léger par défaut).
        let m = std::env::var("RUSTY_PDF_MODEL").ok().and_then(|id| crate::translate::catalog::by_id(&id)).unwrap_or(&MODELS[0]);
        if !download::installed(m, &dir) {
            download::download(m, &dir, &Progress::default()).expect("téléchargement vérifié");
        }
        Engine::new(m, &dir)
    }

    #[test]
    #[ignore]
    fn real_model_tokenizer_matches_qwen() {
        let e = engine();
        let no = AtomicBool::new(false);
        let mut g = e.loaded.lock().unwrap();
        *g = Some(e.load(&no).expect("chargement"));
        let m = g.as_ref().unwrap();
        // Identifiants de référence du tokenizer officiel de Qwen2.5.
        assert_eq!(m.tok.encode("Hello world"), vec![9707, 1879]);
        assert_eq!((m.im_start, m.im_end), (151644, 151645));
        for s in ["Bonjour, comment allez-vous ?", "Grüße — 中文 😀\n  x", "  deux  espaces"] {
            assert_eq!(m.tok.decode(&m.tok.encode(s)), s);
        }
    }

    #[test]
    #[ignore]
    fn real_model_corrects() {
        let e = engine();
        let no = AtomicBool::new(false);
        for text in ["Les enfant on manger une pome hier.", "Ich habe gestern eine Apfel gegessen.", "She dont like apples."] {
            let t0 = std::time::Instant::now();
            let out = crate::translate::run(&e, text, &crate::translate::Task::Correct, &no, &|_, _| {}).expect("correction");
            eprintln!("[correct] {text} -> {out}  ({:.1} s)", t0.elapsed().as_secs_f32());
            assert!(!out.is_empty());
        }
    }

    #[test]
    #[ignore]
    fn real_model_translates() {
        let e = engine();
        let no = AtomicBool::new(false);
        let cases = [
            ("Bonjour, comment allez-vous ?", "English"),
            ("Le chat dort sur le canapé.", "Deutsch"),
            ("The meeting is postponed until next Monday.", "Français"),
        ];
        for (text, target) in cases {
            let t0 = std::time::Instant::now();
            let out = crate::translate::run(&e, text, &crate::translate::Task::Translate(target.into()), &no, &|_, _| {}).expect("traduction");
            eprintln!("[{target}] {text} -> {out}  ({:.1} s)", t0.elapsed().as_secs_f32());
            assert!(!out.is_empty() && out != text);
        }
        let out = crate::translate::run(&e, "Bonjour, comment allez-vous ?", &crate::translate::Task::Translate("English".into()), &no, &|_, _| {}).unwrap().to_lowercase();
        assert!(out.contains("hello") || out.contains("good"), "{out}");
    }

    /// Titre et fragment mal lu : traduits ou recopiés, jamais une réponse du modèle.
    #[test]
    #[ignore]
    fn real_model_keeps_titles_and_fragments_as_text() {
        let e = engine();
        let no = AtomicBool::new(false);
        for text in ["TEST A colleague leaving – 10.12.2026", "TE T A co ea e ea", "Invoice"] {
            for task in [crate::translate::Task::Translate("Français".into()), crate::translate::Task::Correct] {
                let out = crate::translate::run(&e, text, &task, &no, &|_, _| {}).expect("travail");
                eprintln!("{task:?} {text} -> {out}");
                let l = out.to_lowercase();
                assert!(!l.contains("comprends") && !l.contains("understand") && !l.contains("pouvez-vous") && !l.contains("could you"), "{out}");
            }
        }
    }

    /// Plusieurs langues à la suite avec le même moteur : chaque requête repart de zéro et
    /// suit la langue demandée.
    #[test]
    #[ignore]
    fn real_model_switches_languages() {
        let e = engine();
        let no = AtomicBool::new(false);
        let text = "The meeting is postponed until next Monday.";
        let expect: [(&str, &[&str]); 8] = [
            ("Español", &["reunión", "lunes"]),
            ("Deutsch", &["Besprechung", "Treffen", "Sitzung", "Montag"]),
            ("Italiano", &["riunione", "lunedì", "incontro"]),
            ("Русский", &[]),
            ("日本語", &[]),
            ("Português", &["reunião", "segunda"]),
            ("Ελληνικά", &[]),
            ("Français", &["réunion", "lundi"]),
        ];
        for (target, words) in expect {
            let out = crate::translate::run(&e, text, &crate::translate::Task::Translate(target.into()), &no, &|_, _| {}).expect("traduction");
            eprintln!("[{target}] {out}");
            assert!(crate::translate::script_ok(target, &out), "{target}: {out}");
            assert!(words.is_empty() || words.iter().any(|w| out.to_lowercase().contains(&w.to_lowercase())), "{target}: {out}");
        }
    }
}
