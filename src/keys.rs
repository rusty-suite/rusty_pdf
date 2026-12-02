//! Raccourcis clavier du programme : une seule table, utilisée par la fenêtre d'aide F1
//! et par les étiquettes affichées quand F1 est maintenue (voir `rusty_ui::help`).
//! Les touches elles-mêmes sont lues dans `App::shortcuts`.

/// (touches, clé de texte de l'action).
pub const SHORTCUTS: &[(&str, &str)] = &[
    (OPEN, "toolbar.open"),
    (NEW, "toolbar.new"),
    (NEW_WINDOW, "toolbar.new_window"),
    (SAVE, "toolbar.save"),
    (SAVE_AS, "toolbar.save_as"),
    (PRINT, "toolbar.print"),
    (UNDO, "keys.undo"),
    (REDO, "keys.redo"),
];

pub const OPEN: &str = "Ctrl+O";
pub const NEW: &str = "Ctrl+N";
pub const NEW_WINDOW: &str = "Ctrl+Shift+N";
pub const SAVE: &str = "Ctrl+S";
pub const SAVE_AS: &str = "Ctrl+Shift+S";
pub const PRINT: &str = "Ctrl+P";
pub const UNDO: &str = "Ctrl+Z";
pub const REDO: &str = "Ctrl+Y";

/// Lignes de la fenêtre d'aide, traduites.
pub fn help_rows(lang: &crate::lang::Lang) -> Vec<(String, String)> {
    SHORTCUTS.iter().map(|(k, t)| (k.to_string(), lang.t(t))).collect()
}
