//! Traduction et correction (orthographe, grammaire) du texte sélectionné par un petit
//! modèle de langue **intégré**.
//!
//! - `engine` : moteur d'inférence compilé dans le programme (candle, Rust pur) ;
//! - `catalog` : modèles proposés, figés (révision, taille, SHA-256) ;
//! - `download` : téléchargement sur demande, vérifié, annulable ;
//! - `bpe` : tokenizer lu dans le fichier du modèle ;
//! - `system` : ressources de la machine, pour conseiller un modèle.
//!
//! Rien ne quitte l'ordinateur : le seul accès réseau est le téléchargement d'un modèle,
//! demandé et confirmé par l'utilisateur. Le modèle n'est pas dans l'exécutable, qui reste
//! léger ; il est rangé une fois pour toutes dans le dossier de données du programme.
//!
//! Point d'extension : le trait [`Backend`] (un autre moteur s'ajoute en l'implémentant).

pub mod bpe;
pub mod catalog;
pub mod download;
pub mod engine;
pub mod system;

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;

/// Langue cible par défaut.
pub const DEFAULT_TARGET: &str = "English";

/// Langues proposées dans le menu, chacune dans sa propre langue (aucune traduction de
/// l'interface n'est nécessaire) ; la consigne au modèle ajoute leur nom anglais
/// (`prompt_language`). Toute autre langue peut être saisie à la main.
pub const LANGUAGES: &[&str] = &[
    "English",
    "Français",
    "Deutsch",
    "Italiano",
    "Español",
    "Português",
    "Nederlands",
    "Polski",
    "Čeština",
    "Svenska",
    "Русский",
    "Українська",
    "Türkçe",
    "Ελληνικά",
    "العربية",
    "עברית",
    "हिन्दी",
    "中文",
    "日本語",
    "한국어",
];

/// Nom anglais de chaque langue du menu, et son écriture quand elle n'est pas latine.
/// Les petits modèles suivent mal une consigne anglaise qui nomme la langue dans sa propre
/// écriture (« into 日本語 ») : la consigne donne les deux (« Japanese (日本語) »), et le
/// résultat d'une langue à écriture propre est vérifié (voir `script_ok`).
const LANGUAGE_INFO: &[(&str, &str, Option<Script>)] = &[
    ("English", "English", None),
    ("Français", "French", None),
    ("Deutsch", "German", None),
    ("Italiano", "Italian", None),
    ("Español", "Spanish", None),
    ("Português", "Portuguese", None),
    ("Nederlands", "Dutch", None),
    ("Polski", "Polish", None),
    ("Čeština", "Czech", None),
    ("Svenska", "Swedish", None),
    ("Русский", "Russian", Some(Script::Cyrillic)),
    ("Українська", "Ukrainian", Some(Script::Cyrillic)),
    ("Türkçe", "Turkish", None),
    ("Ελληνικά", "Greek", Some(Script::Greek)),
    ("العربية", "Arabic", Some(Script::Arabic)),
    ("עברית", "Hebrew", Some(Script::Hebrew)),
    ("हिन्दी", "Hindi", Some(Script::Devanagari)),
    ("中文", "Chinese", Some(Script::Han)),
    ("日本語", "Japanese", Some(Script::Japanese)),
    ("한국어", "Korean", Some(Script::Hangul)),
];

/// Écriture attendue d'une traduction.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Script {
    Cyrillic,
    Greek,
    Arabic,
    Hebrew,
    Devanagari,
    Han,
    Japanese,
    Hangul,
}

impl Script {
    fn has(self, c: char) -> bool {
        let u = c as u32;
        let han = (0x4E00..=0x9FFF).contains(&u) || (0x3400..=0x4DBF).contains(&u);
        match self {
            Script::Cyrillic => (0x0400..=0x04FF).contains(&u),
            Script::Greek => (0x0370..=0x03FF).contains(&u) || (0x1F00..=0x1FFF).contains(&u),
            Script::Arabic => (0x0600..=0x06FF).contains(&u) || (0x0750..=0x077F).contains(&u),
            Script::Hebrew => (0x0590..=0x05FF).contains(&u),
            Script::Devanagari => (0x0900..=0x097F).contains(&u),
            Script::Han => han,
            Script::Japanese => han || (0x3040..=0x30FF).contains(&u),
            Script::Hangul => (0xAC00..=0xD7AF).contains(&u) || (0x1100..=0x11FF).contains(&u),
        }
    }
}

/// Langue du menu correspondant à `target` (nom local ou anglais, sans casse).
fn language(target: &str) -> Option<&'static (&'static str, &'static str, Option<Script>)> {
    let t = target.trim().to_lowercase();
    LANGUAGE_INFO.iter().find(|(name, en, _)| name.to_lowercase() == t || en.to_lowercase() == t)
}

/// Nom de la langue dans la consigne : « German (Deutsch) » pour une langue du menu, le
/// texte saisi tel quel sinon.
pub fn prompt_language(target: &str) -> String {
    match language(target) {
        Some((name, en, _)) if name != en => format!("{en} ({name})"),
        Some((_, en, _)) => en.to_string(),
        None => target.trim().to_string(),
    }
}

/// Le résultat est-il écrit dans l'écriture de la langue cible (au moins la moitié des
/// lettres : un nom propre étranger reste permis) ? Toujours vrai pour les
/// langues en alphabet latin et celles saisies à la main (rien de sûr à vérifier), et pour
/// un texte sans lettres (nombres, codes).
pub fn script_ok(target: &str, output: &str) -> bool {
    let Some((_, _, Some(script))) = language(target) else { return true };
    let letters: Vec<char> = output.chars().filter(|c| c.is_alphabetic()).collect();
    letters.is_empty() || letters.iter().filter(|c| script.has(**c)).count() * 2 >= letters.len()
}

/// Réglages de la traduction (enregistrés avec les paramètres du programme).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TranslateSettings {
    /// Modèle utilisé (`catalog::ModelInfo::id`) ; vide : pas encore choisi.
    pub model: String,
    /// Dernière langue cible choisie (vide : `DEFAULT_TARGET`).
    pub target: String,
}

impl TranslateSettings {
    pub fn target(&self) -> &str {
        if self.target.trim().is_empty() {
            DEFAULT_TARGET
        } else {
            &self.target
        }
    }
}

/// Dossier des modèles, dans le dossier de données du programme.
pub fn models_dir(work_dir: &Path) -> PathBuf {
    work_dir.join("models")
}

/// Échec d'une traduction ou d'un téléchargement.
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// Le modèle choisi n'est pas (ou plus) téléchargé.
    NotInstalled,
    /// Fichier différent de celui attendu (taille ou somme SHA-256) : refusé.
    Corrupt,
    /// Arrêté par l'utilisateur.
    Cancelled,
    /// Paragraphe trop long pour le modèle.
    TooLong,
    /// Réponse vide.
    Empty,
    /// Téléchargement impossible (réseau, serveur).
    Download(String),
    Other(String),
}

/// Moteur de traduction.
pub trait Backend: Send + Sync {
    /// Réponse du modèle à une consigne et un texte.
    fn chat(&self, system: &str, user: &str, cancel: &AtomicBool) -> Result<String, Error>;
}

impl Backend for engine::Engine {
    fn chat(&self, system: &str, user: &str, cancel: &AtomicBool) -> Result<String, Error> {
        engine::Engine::chat(self, system, user, cancel)
    }
}

/// Travail demandé au modèle sur le texte visé.
#[derive(Clone, Debug, PartialEq)]
pub enum Task {
    /// Traduire vers une langue (nom de la langue, dans n'importe quelle langue).
    Translate(String),
    /// Corriger l'orthographe, la grammaire et la ponctuation, sans changer de langue.
    Correct,
}

impl Task {
    /// Consigne générale (message système).
    pub fn system_prompt(&self) -> String {
        match self {
            Task::Translate(target) => {
                let target = prompt_language(target);
                format!(
                    "You are a professional translator. You translate every sentence into {target}. Proper names, codes, numbers and dates stay as they are. You never answer, question or comment the text, and you reply with the {target} translation only."
                )
            }
            Task::Correct => "You are a careful proofreader. You correct spelling, grammar and punctuation mistakes without translating, rephrasing or changing the meaning, and reply with the corrected text only.".to_string(),
        }
    }

    /// Message envoyé pour un paragraphe : les petits modèles suivent mieux une consigne
    /// répétée juste avant le texte que dans le seul message système. Le texte est entre
    /// balises pour rester une donnée : sans elles, un titre court ou un fragment mal lu
    /// était pris pour une question (« Je ne comprends pas ce que vous demandez »).
    pub fn user_prompt(&self, text: &str) -> String {
        match self {
            Task::Translate(target) => {
                let target = prompt_language(target);
                format!(
                "Translate into {target}:\n\n<text>{text}</text>"
            )
            }
            Task::Correct => format!(
                "Correct the spelling, grammar and punctuation of the text between <text> and </text>. Keep its language, its words and its meaning; change only what is wrong, and copy unchanged what you do not understand. Never answer it or comment on it. Reply with the corrected text only.\n\n<text>{text}</text>"
            ),
        }
    }
}

/// Retire ce qu'un petit modèle ajoute parfois autour de la traduction : balises du
/// message, bloc de code, guillemets englobants, espaces en trop.
pub fn clean(out: &str) -> String {
    let mut s = out.trim();
    // Balises du message recopiées par le modèle.
    s = s.strip_prefix("<text>").unwrap_or(s);
    s = s.strip_suffix("</text>").unwrap_or(s).trim();
    if let Some(rest) = s.strip_prefix("```") {
        // Première ligne du bloc : éventuel nom de langage.
        let rest = rest.split_once('\n').map(|(_, r)| r).unwrap_or(rest);
        s = rest.strip_suffix("```").unwrap_or(rest).trim();
    }
    // Un seul couple englobant : des guillemets à l'intérieur du texte restent.
    for (open, close) in [('"', '"'), ('“', '”'), ('«', '»'), ('„', '“')] {
        if s.len() > 2 && s.starts_with(open) && s.ends_with(close) && s.matches(open).count() == if open == close { 2 } else { 1 } {
            s = s[open.len_utf8()..s.len() - close.len_utf8()].trim();
            break;
        }
    }
    s.to_string()
}

/// Longueur « visuelle » : un idéogramme ou un caractère de syllabaire vaut environ trois
/// lettres latines (une traduction du chinois vers le français est bien plus longue en
/// caractères sans être suspecte).
fn weight(s: &str) -> usize {
    s.chars().filter(|c| !c.is_whitespace()).map(|c| if (c as u32) >= 0x2E80 { 3 } else { 1 }).sum()
}

/// Distance d'édition (caractères) ; lignes courtes, calcul en O(n·m) suffisant.
fn edit_distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            cur[j + 1] = (prev[j] + usize::from(ca != cb)).min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        prev = cur;
    }
    prev[b.len()]
}

/// Le résultat ressemble-t-il à un résultat ? Un petit modèle répond parfois au texte
/// (« Pourriez-vous reformuler ? », « The text is already correct. ») quand il ne le
/// comprend pas, malgré la consigne :
/// - correction : le texte corrigé reste proche de l'original (au plus la moitié change) ;
/// - traduction : longueur proportionnée (au plus deux fois et demie, plus une marge pour
///   les textes très courts).
pub fn plausible(task: &Task, input: &str, output: &str) -> bool {
    match task {
        Task::Correct => {
            let n = input.chars().count().max(output.chars().count()).max(1);
            edit_distance(input, output) * 2 <= n
        }
        Task::Translate(_) => weight(output) * 2 <= weight(input) * 5 + 30,
    }
}

/// Message d'avancement d'un travail (traduction, correction).
pub enum Msg {
    /// Paragraphes traduits / total.
    Progress(usize, usize),
    Done(Result<String, Error>),
}

/// Traite `text` paragraphe par paragraphe : les retours à la ligne et les lignes vides
/// restent exactement à leur place, et un long texte avance par étapes visibles.
pub fn run(backend: &dyn Backend, text: &str, task: &Task, cancel: &AtomicBool, progress: &dyn Fn(usize, usize)) -> Result<String, Error> {
    let lines: Vec<&str> = text.split('\n').collect();
    let total = lines.iter().filter(|l| !l.trim().is_empty()).count();
    let system = task.system_prompt();
    let mut done = 0;
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        if line.trim().is_empty() {
            out.push(line.to_string());
            continue;
        }
        progress(done, total);
        // Espaces de début gardés (retraits).
        let indent = &line[..line.len() - line.trim_start().len()];
        let mut t = clean(&backend.chat(&system, &task.user_prompt(line.trim()), cancel)?);
        // Langue à écriture propre mais résultat dans une autre écriture (souvent resté en
        // anglais) : un second essai, consigne de langue répétée en tête du message.
        if let Task::Translate(target) = task {
            if !script_ok(target, &t) {
                let again = format!("Write the answer in {}.\n{}", prompt_language(target), task.user_prompt(line.trim()));
                t = clean(&backend.chat(&system, &again, cancel)?);
            }
        }
        if t.is_empty() {
            return Err(Error::Empty);
        }
        // Réponse du modèle au lieu d'un résultat (texte illisible, fragment) : la ligne
        // reste telle quelle plutôt que de mettre un message du modèle dans le document.
        let t = if plausible(task, line.trim(), &t) { t.replace('\n', " ") } else { line.trim().to_string() };
        out.push(format!("{indent}{t}"));
        done += 1;
    }
    progress(done, total);
    Ok(out.join("\n"))
}

/// Lance un travail sur un fil à part ; `ctx` redessine l'interface à chaque étape.
pub fn spawn(backend: Arc<dyn Backend>, text: String, task: Task, cancel: Arc<AtomicBool>, ctx: egui::Context) -> Receiver<Msg> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let progress = |d, t| {
            let _ = tx.send(Msg::Progress(d, t));
            ctx.request_repaint();
        };
        let r = run(backend.as_ref(), &text, &task, &cancel, &progress);
        let _ = tx.send(Msg::Done(r));
        ctx.request_repaint();
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Faux moteur : traduit en majuscules, corrige la majuscule initiale, note le texte
    /// reçu entre les balises.
    struct Upper(Mutex<Vec<String>>);

    impl Backend for Upper {
        fn chat(&self, system: &str, user: &str, _: &AtomicBool) -> Result<String, Error> {
            assert!(system.contains("into German (Deutsch)") || system.contains("proofreader"));
            let text = user.rsplit_once("<text>").and_then(|(_, t)| t.strip_suffix("</text>")).expect("texte entre balises");
            self.0.lock().unwrap().push(text.to_string());
            if system.contains("proofreader") {
                let mut c = text.chars();
                return Ok(c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default());
            }
            Ok(format!("« {} »", text.to_uppercase()))
        }
    }

    #[test]
    fn paragraphs_are_translated_one_by_one_and_layout_is_kept() {
        let b = Upper(Mutex::new(vec![]));
        let steps = Mutex::new(vec![]);
        let task = Task::Translate("Deutsch".into());
        let out = run(&b, "Bonjour\n\n  - un point\nfin", &task, &AtomicBool::new(false), &|d, t| steps.lock().unwrap().push((d, t))).unwrap();
        assert_eq!(out, "BONJOUR\n\n  - UN POINT\nFIN");
        assert_eq!(*b.0.lock().unwrap(), vec!["Bonjour", "- un point", "fin"]);
        assert_eq!(steps.lock().unwrap().last(), Some(&(3, 3)));
    }

    #[test]
    fn correction_keeps_the_language_and_sends_the_text_after_the_instruction() {
        let t = Task::Correct;
        assert!(t.system_prompt().contains("without translating"));
        let u = t.user_prompt("Il ont manger.");
        assert!(u.ends_with("\n\n<text>Il ont manger.</text>"));
        assert!(u.contains("Keep its language"));
        let b = Upper(Mutex::new(vec![]));
        assert_eq!(run(&b, "il a\nfin", &t, &AtomicBool::new(false), &|_, _| {}).unwrap(), "Il a\nFin");
    }

    #[test]
    fn clean_removes_wrappers_but_keeps_inner_quotes() {
        assert_eq!(clean("```text\nHallo\nWelt\n```"), "Hallo\nWelt");
        assert_eq!(clean("« Bonjour »"), "Bonjour");
        assert_eq!(clean("\"Guten Tag\""), "Guten Tag");
        assert_eq!(clean("\"a\" und \"b\""), "\"a\" und \"b\"");
    }

    #[test]
    fn default_target_when_none_was_chosen() {
        assert_eq!(TranslateSettings::default().target(), DEFAULT_TARGET);
    }

    #[test]
    fn model_replies_are_not_taken_for_results() {
        let tr = Task::Translate("Français".into());
        assert!(plausible(&tr, "Invoice", "Facture"));
        assert!(plausible(&tr, "OK", "D'accord"));
        assert!(plausible(&tr, "会议推迟到下周一。", "La réunion est reportée à lundi prochain."));
        assert!(!plausible(&tr, "TE T A co ea e ea", "Je ne peux pas traduire ce texte car il semble être une phrase en wolof. Pourriez-vous reformuler votre demande ?"));
        assert!(plausible(&Task::Correct, "She dont like apples.", "She doesn't like apples."));
        assert!(!plausible(&Task::Correct, "TE T A co ea e ea", "The text is already correct."));
    }

    #[test]
    fn target_language_is_named_in_english_and_its_own_script() {
        assert_eq!(prompt_language("Deutsch"), "German (Deutsch)");
        assert_eq!(prompt_language("日本語"), "Japanese (日本語)");
        assert_eq!(prompt_language("english"), "English");
        assert_eq!(prompt_language(" Klingon "), "Klingon");
        assert!(script_ok("Русский", "Встреча перенесена."));
        assert!(!script_ok("Русский", "The meeting is postponed."));
        assert!(!script_ok("Русский", "Заседание postponed until next Monday."));
        assert!(script_ok("日本語", "会議は延期されました。"));
        assert!(script_ok("Deutsch", "anything"));
        assert!(script_ok("中文", "2026"));
    }
}
