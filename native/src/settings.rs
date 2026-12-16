//! Settings and "already seen" board state, in %APPDATA%\Jarvis\state-native.json. The first run copies them from
//! the Electron Jarvis (state.json), so both versions can run side by side without overwriting each other.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    sync::{Mutex, OnceLock},
};

#[derive(Serialize, Deserialize, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub accent: String,
    pub poll_minutes: u32,
    pub notify: bool,
    /// A message from Jarvis in the item's conversation when something changes on the board or in a PR.
    pub inform_chat: bool,
    pub meeting_reminder: bool,
    /// auto | claude | gemini | codex
    pub model: String,
    /// Claude Code model for the analysis in Jarvis: auto (Sonnet, Opus when asked) | sonnet | opus | haiku
    pub claude_model: String,
    /// Claude Code model for the implementation session opened in the worktree: sonnet | opus | haiku
    pub implement_model: String,
    /// Which default changes were already applied to an existing settings file.
    // Missing in older files: must read as 0 (not the struct default), so the migration below runs.
    #[serde(default)]
    pub defaults_version: u32,
    /// Antigravity model id, or auto
    pub agy_model: String,
    /// Codex model id, or auto (the model in the user's Codex settings)
    pub codex_model: String,
    /// When an engine's plan runs out, the conversation continues on another installed engine.
    pub fallback: bool,
    /// auto | 100 | 110 | 125
    pub ui_scale: String,
    /// Sound when Jarvis opens: original | file | off
    pub startup_sound: String,
    /// The audio file for startup_sound = file (mp3, wav, flac)
    pub startup_sound_file: String,
    /// Favourite playlists: one per line, "Nome | link" (Spotify or Apple Music)
    pub music_links: String,
    /// The music player in its own small window, always on top (instead of the block on Hoje).
    pub music_window: bool,
    /// The conversation of the Jarvis menu entry (the free talk).
    pub jarvis_chat: String,
    /// The microphone the voice listens to, by the name Windows gives it; empty: the Windows default.
    pub mic: String,
    /// Two claps open the voice (the microphone listens for them while no conversation is on).
    pub claps: bool,
    /// Where "que tempo faz?" looks when no place is said; empty: Lisboa.
    pub city: String,
    /// Tradução em reuniões (translate.rs): the Soniox and ElevenLabs keys, encrypted (DPAPI) and in base64.
    pub soniox_key: String,
    pub elevenlabs_key: String,
    /// The language the translation speaks (a code of `translate::LANGS`).
    pub translate_lang: String,
    /// The ElevenLabs voice (id, and its name for the screen).
    pub translate_voice: String,
    pub translate_voice_name: String,
    /// The audio output the translation is spoken on, by the name Windows gives it; empty: the Windows default.
    pub translate_out: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            accent: "yellow".into(),
            poll_minutes: 5,
            notify: true,
            inform_chat: true,
            meeting_reminder: true,
            model: "auto".into(),
            claude_model: "opus".into(),
            implement_model: "sonnet".into(),
            defaults_version: DEFAULTS_VERSION,
            agy_model: "auto".into(),
            codex_model: "auto".into(),
            fallback: true,
            ui_scale: "auto".into(),
            startup_sound: "original".into(),
            startup_sound_file: String::new(),
            music_links: String::new(),
            music_window: false,
            jarvis_chat: String::new(),
            mic: String::new(),
            claps: true,
            city: String::new(),
            soniox_key: String::new(),
            elevenlabs_key: String::new(),
            translate_lang: "en".into(),
            translate_voice: String::new(),
            translate_voice_name: String::new(),
            translate_out: String::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct SeenPr {
    pub comments: Vec<String>,
    pub votes: HashMap<String, i64>,
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct State {
    pub initialized: bool,
    pub seen_back: HashMap<String, String>,
    pub seen_comment: HashMap<String, i64>,
    pub seen_now: Vec<i64>,
    pub seen_column: HashMap<String, String>,
    pub seen_pr: HashMap<String, SeenPr>,
    pub settings: Settings,
    /// The Electron conversations (chats.json) were copied into chats-native.json.
    pub imported_electron_chats: bool,
    /// The newest version already announced in a notice (update.rs), so each one is announced once.
    pub update_seen: String,
}

const DEFAULTS_VERSION: u32 = 1;

pub fn data_dir() -> PathBuf {
    // Dev aid: JARVIS_DATA_DIR=<folder> runs on a throw-away profile (the first run, screenshots), not the real one.
    if let Some(d) = std::env::var_os("JARVIS_DATA_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("Jarvis")
}

/// The source checkout this build came from, when it is still there (a developer's PC).
fn source_dir() -> Option<PathBuf> {
    let d = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/.."));
    d.join("native").join("Cargo.toml").exists().then_some(d)
}

/// Whisper, Piper and the voices: %LOCALAPPDATA%\Jarvis\vendor (where the installer puts them; local, so ~600 MB do
/// not roam), or the source checkout's vendor/ on a developer's PC. JARVIS_VENDOR overrides both.
pub fn vendor_dir() -> PathBuf {
    if let Ok(v) = std::env::var("JARVIS_VENDOR") {
        return PathBuf::from(v);
    }
    let local = dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("Jarvis").join("vendor");
    // A half-done download (the .zip files, an empty whisper folder) is not an installed voice.
    let has_voice = |v: &PathBuf| v.join("whisper").join("Release").join("whisper-cli.exe").exists() || v.join("whisper").join("whisper-cli.exe").exists();
    if has_voice(&local) {
        return local;
    }
    source_dir().map(|d| d.join("vendor")).filter(has_voice).unwrap_or(local)
}

/// Files Jarvis needs on disk (the generic guides the AI reads, the Outlook script), compiled into the executable
/// and written to %APPDATA%\Jarvis\recursos, so the installed jarvis.exe needs nothing next to it.
pub fn resources_dir() -> PathBuf {
    const FILES: [(&str, &str); 3] = [
        ("preparacao.md", include_str!("../../docs/preparacao.md")),
        ("testar-no-browser.md", include_str!("../../docs/testar-no-browser.md")),
        ("calendar.ps1", include_str!("../../scripts/calendar.ps1")),
    ];
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = data_dir().join("recursos");
        let _ = fs::create_dir_all(&dir);
        for (name, text) in FILES {
            let f = dir.join(name);
            if fs::read_to_string(&f).ok().as_deref() != Some(text) {
                let _ = fs::write(&f, text);
            }
        }
        dir
    })
    .clone()
}

fn file() -> PathBuf {
    data_dir().join("state-native.json")
}

fn store() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(|| {
        let own = fs::read_to_string(file()).ok().and_then(|s| serde_json::from_str::<State>(&s).ok());
        let state = own.unwrap_or_else(|| {
            // First run: the Electron settings and what it has already seen (so old news is not repeated).
            let old = fs::read_to_string(data_dir().join("state.json")).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()).unwrap_or_default();
            let mut s: State = serde_json::from_value(old.clone()).unwrap_or_default();
            s.settings = serde_json::from_value(old["settings"].clone()).unwrap_or_default();
            s
        });
        let mut state = state;
        // Defaults changed on 2026-11-18: Opus to analyse, Sonnet to implement (an existing "auto" moves to Opus).
        if state.settings.defaults_version < 1 {
            if state.settings.claude_model.is_empty() || state.settings.claude_model == "auto" {
                state.settings.claude_model = "opus".into();
            }
            if state.settings.implement_model.is_empty() {
                state.settings.implement_model = "sonnet".into();
            }
            state.settings.defaults_version = DEFAULTS_VERSION;
        }
        Mutex::new(state)
    })
}

pub fn load() -> Settings {
    store().lock().unwrap().settings.clone()
}

pub fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut s = store().lock().unwrap();
    let r = f(&mut s);
    if let Ok(text) = serde_json::to_string_pretty(&*s) {
        let _ = fs::create_dir_all(data_dir());
        let _ = fs::write(file(), text);
    }
    r
}

pub fn update(f: impl FnOnce(&mut Settings)) {
    with_state(|s| f(&mut s.settings));
}
