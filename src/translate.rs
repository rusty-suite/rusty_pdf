//! Traduction du texte sélectionné par un petit modèle de langue **local**.
//!
//! Le programme ne contient ni modèle ni moteur d'inférence : il s'adresse à un serveur
//! local déjà installé par l'utilisateur, par défaut [Ollama](https://ollama.com)
//! (`http://127.0.0.1:11434`). Rien ne quitte la machine tant que l'adresse reste locale,
//! et le binaire reste petit et portable. Le modèle se choisit dans les paramètres
//! (`ollama pull <modèle>` côté utilisateur).
//!
//! Point d'extension : le trait [`Backend`]. Un autre serveur (llama.cpp, LM Studio…)
//! s'ajoute en l'implémentant ; l'interface n'en connaît que le trait.

use serde::{Deserialize, Serialize};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::Duration;

/// Adresse par défaut d'Ollama (boucle locale uniquement).
pub const DEFAULT_ENDPOINT: &str = "http://127.0.0.1:11434";
/// Petit modèle multilingue proposé par défaut (≈ 1 Go, tourne sur un processeur seul).
pub const DEFAULT_MODEL: &str = "qwen2.5:1.5b";
/// Langue cible par défaut.
pub const DEFAULT_TARGET: &str = "English";
/// Délai d'une traduction : un petit modèle sur processeur peut être lent au premier appel
/// (chargement en mémoire).
const TIMEOUT: Duration = Duration::from_secs(180);
/// Délai de la liste des modèles (simple vérification que le serveur répond).
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// Langues proposées dans le menu, chacune dans sa propre langue : le modèle les comprend
/// telles quelles et aucune traduction de l'interface n'est nécessaire. Toute autre langue
/// peut être saisie à la main.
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

/// Réglages de la traduction (enregistrés avec les paramètres du programme).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TranslateSettings {
    /// Adresse du serveur local.
    pub endpoint: String,
    /// Nom du modèle chez ce serveur.
    pub model: String,
    /// Dernière langue cible choisie.
    pub target: String,
}

impl Default for TranslateSettings {
    fn default() -> Self {
        Self { endpoint: DEFAULT_ENDPOINT.into(), model: DEFAULT_MODEL.into(), target: DEFAULT_TARGET.into() }
    }
}

/// Échec d'une traduction, pour un message clair à l'utilisateur.
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// Aucun serveur ne répond à l'adresse (Ollama pas installé ou pas lancé).
    Unreachable,
    /// Le serveur ne connaît pas ce modèle (`ollama pull <modèle>`).
    NoModel(String),
    /// Réponse vide.
    Empty,
    /// Autre erreur (réponse illisible, erreur du serveur…).
    Other(String),
}

/// Serveur de modèle de langue capable de traduire.
pub trait Backend: Send + Sync {
    /// Traduit `text` vers la langue `target` (nom de la langue, dans n'importe quelle langue).
    fn translate(&self, text: &str, target: &str) -> Result<String, Error>;
    /// Modèles disponibles (sert aussi à vérifier que le serveur répond).
    fn models(&self) -> Result<Vec<String>, Error>;
}

/// Consigne donnée au modèle : la traduction seule, mise en forme gardée. Les petits
/// modèles ajoutent volontiers des explications ; la consigne et [`clean`] les retirent.
pub fn system_prompt(target: &str) -> String {
    format!(
        "You are a translation engine. Translate the user's text into {target}. \
         Output only the translation, with no explanation, no quotes and no notes. \
         Keep the line breaks, lists, numbers, names and punctuation of the original. \
         If the text is already in {target}, output it unchanged."
    )
}

/// Retire ce qu'un petit modèle ajoute parfois autour de la traduction : bloc de code,
/// guillemets englobants, espaces en trop.
pub fn clean(out: &str) -> String {
    let mut s = out.trim();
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

/// Serveur Ollama (API `/api/chat` et `/api/tags`).
pub struct Ollama {
    endpoint: String,
    model: String,
}

impl Ollama {
    pub fn new(settings: &TranslateSettings) -> Self {
        Self { endpoint: settings.endpoint.trim().trim_end_matches('/').to_string(), model: settings.model.trim().to_string() }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.endpoint)
    }
}

/// Erreur d'appel HTTP → erreur de traduction (le corps d'Ollama dit « model not found »).
fn http_error(e: ureq::Error, model: &str) -> Error {
    match e {
        ureq::Error::Status(404, r) => {
            let body = r.into_string().unwrap_or_default();
            if body.contains("model") {
                Error::NoModel(model.to_string())
            } else {
                Error::Other(format!("404 {body}"))
            }
        }
        ureq::Error::Status(code, r) => Error::Other(format!("{code} {}", r.into_string().unwrap_or_default().trim())),
        ureq::Error::Transport(_) => Error::Unreachable,
    }
}

/// Lit la réponse de `/api/chat` (`stream: false`).
pub fn parse_chat(body: &serde_json::Value) -> Result<String, Error> {
    if let Some(e) = body.get("error").and_then(|e| e.as_str()) {
        return Err(Error::Other(e.to_string()));
    }
    let text = body.pointer("/message/content").and_then(|c| c.as_str()).ok_or_else(|| Error::Other("unexpected response".into()))?;
    let text = clean(text);
    if text.is_empty() {
        Err(Error::Empty)
    } else {
        Ok(text)
    }
}

/// Lit la réponse de `/api/tags` (noms des modèles installés).
pub fn parse_tags(body: &serde_json::Value) -> Vec<String> {
    let mut names: Vec<String> = body
        .get("models")
        .and_then(|m| m.as_array())
        .map(|a| a.iter().filter_map(|m| m.get("name").and_then(|n| n.as_str()).map(str::to_string)).collect())
        .unwrap_or_default();
    names.sort();
    names
}

impl Backend for Ollama {
    fn translate(&self, text: &str, target: &str) -> Result<String, Error> {
        let request = serde_json::json!({
            "model": self.model,
            "stream": false,
            // Traduction fidèle et reproductible.
            "options": { "temperature": 0 },
            "messages": [
                { "role": "system", "content": system_prompt(target) },
                { "role": "user", "content": text },
            ],
        });
        let body: serde_json::Value = ureq::post(&self.url("/api/chat"))
            .timeout(TIMEOUT)
            .send_json(request)
            .map_err(|e| http_error(e, &self.model))?
            .into_json()
            .map_err(|e| Error::Other(e.to_string()))?;
        parse_chat(&body)
    }

    fn models(&self) -> Result<Vec<String>, Error> {
        let body: serde_json::Value = ureq::get(&self.url("/api/tags"))
            .timeout(PROBE_TIMEOUT)
            .call()
            .map_err(|e| http_error(e, &self.model))?
            .into_json()
            .map_err(|e| Error::Other(e.to_string()))?;
        Ok(parse_tags(&body))
    }
}

/// Serveur choisi par les réglages (aujourd'hui toujours Ollama).
pub fn backend(settings: &TranslateSettings) -> Arc<dyn Backend> {
    Arc::new(Ollama::new(settings))
}

/// Lance une traduction sur un fil à part ; `ctx` redessine l'interface à l'arrivée.
pub fn spawn(backend: Arc<dyn Backend>, text: String, target: String, ctx: egui::Context) -> Receiver<Result<String, Error>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(backend.translate(&text, &target));
        ctx.request_repaint();
    });
    rx
}

/// Liste des modèles sur un fil à part (bouton « Vérifier » des paramètres).
pub fn spawn_models(backend: Arc<dyn Backend>, ctx: egui::Context) -> Receiver<Result<Vec<String>, Error>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(backend.models());
        ctx.request_repaint();
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// Faux serveur local : répond `status` + `body` à une seule requête et renvoie la
    /// requête reçue (aucun accès réseau réel).
    fn fake_server(status: &'static str, body: String) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut req = Vec::new();
            let mut buf = [0u8; 4096];
            // En-têtes, puis corps selon Content-Length.
            loop {
                let n = s.read(&mut buf).unwrap();
                req.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&req).to_string();
                if let Some(end) = text.find("\r\n\r\n") {
                    let len = text
                        .lines()
                        .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)))
                        .unwrap_or(0);
                    if req.len() >= end + 4 + len {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            let reply = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            s.write_all(reply.as_bytes()).unwrap();
            String::from_utf8_lossy(&req).to_string()
        });
        (addr, handle)
    }

    fn settings(endpoint: &str) -> TranslateSettings {
        TranslateSettings { endpoint: endpoint.to_string(), model: "tiny".into(), target: "Deutsch".into() }
    }

    #[test]
    fn translation_goes_through_the_chat_api_and_comes_back_clean() {
        let (addr, server) = fake_server("200 OK", r#"{"message":{"role":"assistant","content":"  \"Guten Tag\"\n"}}"#.into());
        let out = Ollama::new(&settings(&addr)).translate("Bonjour", "Deutsch");
        let req = server.join().unwrap();
        assert_eq!(out, Ok("Guten Tag".into()));
        assert!(req.starts_with("POST /api/chat"));
        assert!(req.contains("\"model\":\"tiny\""));
        assert!(req.contains("Bonjour"));
        assert!(req.contains("into Deutsch"));
    }

    #[test]
    fn unknown_model_is_reported_as_such() {
        let (addr, server) = fake_server("404 Not Found", r#"{"error":"model \"tiny\" not found, try pulling it first"}"#.into());
        let out = Ollama::new(&settings(&addr)).translate("Bonjour", "Deutsch");
        server.join().unwrap();
        assert_eq!(out, Err(Error::NoModel("tiny".into())));
    }

    #[test]
    fn no_server_means_unreachable() {
        // Port libéré juste avant : personne n'écoute.
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let out = Ollama::new(&settings(&format!("http://127.0.0.1:{port}"))).models();
        assert_eq!(out, Err(Error::Unreachable));
    }

    #[test]
    fn installed_models_are_listed_sorted() {
        let (addr, server) = fake_server("200 OK", r#"{"models":[{"name":"qwen2.5:1.5b"},{"name":"gemma3:1b"}]}"#.into());
        let out = Ollama::new(&settings(&format!("{addr}/"))).models();
        let req = server.join().unwrap();
        assert!(req.starts_with("GET /api/tags"));
        assert_eq!(out, Ok(vec!["gemma3:1b".to_string(), "qwen2.5:1.5b".to_string()]));
    }

    #[test]
    fn clean_removes_wrappers_but_keeps_inner_quotes_and_lines() {
        assert_eq!(clean("```text\nHallo\nWelt\n```"), "Hallo\nWelt");
        assert_eq!(clean("« Bonjour »"), "Bonjour");
        assert_eq!(clean("\"a\" und \"b\""), "\"a\" und \"b\"");
        assert_eq!(clean("  Ligne 1\nLigne 2  "), "Ligne 1\nLigne 2");
    }

    #[test]
    fn empty_answer_is_an_error() {
        assert_eq!(parse_chat(&serde_json::json!({"message":{"content":"   "}})), Err(Error::Empty));
        assert_eq!(parse_chat(&serde_json::json!({"error":"boom"})), Err(Error::Other("boom".into())));
    }
}
