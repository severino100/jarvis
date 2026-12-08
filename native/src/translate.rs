//! Tradução em reuniões: what is said in Portuguese comes out spoken in another language, on the audio device the
//! person chooses (a virtual audio cable that Teams or Zoom then uses as the microphone).
//!
//! Microphone (rodio) → Soniox real-time speech-to-text with translation (one WebSocket) → each finished sentence →
//! ElevenLabs Flash v2.5 (HTTP streaming, raw PCM) → the output device. `Interpreter` and `Speaker` are the two
//! seams: another provider implements one of them and nothing else changes.
//!
//! The one paid part of Jarvis: Soniox bills per use and ElevenLabs is a subscription, both with the person's own
//! keys (encrypted on this PC). Nothing here runs until the person saves the keys and presses "Começar".

use crate::{
    settings,
    theme::{self, Accent},
    ui_kit::{self, button, display},
};
use eframe::egui::{self, RichText, Ui};
use rodio::Source;
use serde_json::{json, Value};
use std::{
    io::Read,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

/// The languages the translation speaks: (code for Soniox and ElevenLabs, name on screen).
pub const LANGS: [(&str, &str); 6] = [("en", "Inglês"), ("es", "Espanhol"), ("fr", "Francês"), ("de", "Alemão"), ("zh", "Chinês"), ("ar", "Árabe")];

/// What Soniox hears: 16 kHz mono, 16 bits.
const RATE: u32 = 16_000;
/// Translated words that got no sentence end and no end of speech for this long are spoken as they are.
const IDLE_FLUSH: Duration = Duration::from_millis(1200);

/* ---------- the keys ---------- */

fn seal(key: &str) -> String {
    use base64::Engine;
    if key.trim().is_empty() {
        return String::new();
    }
    crate::tasks::dpapi::protect(key.trim().as_bytes()).map(|b| base64::engine::general_purpose::STANDARD.encode(b)).unwrap_or_default()
}

fn unseal(saved: &str) -> Option<String> {
    use base64::Engine;
    let raw = base64::engine::general_purpose::STANDARD.decode(saved).ok()?;
    crate::tasks::dpapi::unprotect(&raw).and_then(|b| String::from_utf8(b).ok()).filter(|k| !k.is_empty())
}

/* ---------- from Soniox tokens to sentences ---------- */

pub enum Heard {
    /// What is being said now, and the translation still changing.
    Live { original: String, partial: String },
    /// A finished piece of translation, ready to be spoken.
    Sentence(String),
}

/// Where the last finished sentence of `s` ends (a byte index), 0 when there is none yet. A full stop only counts
/// when something follows it after a space, so "3.5" and a sentence still arriving are not cut.
fn sentence_end(s: &str) -> usize {
    let mut cut = 0;
    let mut chars = s.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let after = i + c.len_utf8();
        match c {
            '。' | '！' | '？' => cut = after,
            '.' | '!' | '?' | '…' | '؟' if chars.peek().is_some_and(|(_, n)| n.is_whitespace()) => cut = after,
            _ => {}
        }
    }
    cut
}

/// Joins the tokens of the Soniox results: the original words on one side, the translated ones on the other, cut
/// into sentences as they become final.
#[derive(Default)]
struct Assembler {
    said: String,
    pending: String,
    changed: Option<Instant>,
}

impl Assembler {
    fn push(&mut self, ev: &Value) -> Vec<Heard> {
        let (mut live, mut partial, mut end) = (String::new(), String::new(), false);
        for t in ev["tokens"].as_array().into_iter().flatten() {
            let text = t["text"].as_str().unwrap_or_default();
            // The end of an utterance (endpoint detection) and of a manual finalize.
            if text == "<end>" || text == "<fin>" {
                end = true;
                continue;
            }
            let is_final = t["is_final"].as_bool().unwrap_or(false);
            if t["translation_status"] == "translation" {
                if is_final {
                    self.pending.push_str(text);
                    self.changed = Some(Instant::now());
                } else {
                    partial.push_str(text);
                }
            } else if is_final {
                self.said.push_str(text);
            } else {
                live.push_str(text);
            }
        }
        let mut out = vec![Heard::Live { original: format!("{}{live}", self.said).trim().to_owned(), partial: format!("{}{partial}", self.pending).trim().to_owned() }];
        let cut = if end { self.pending.len() } else { sentence_end(&self.pending) };
        let sentence: String = self.pending.drain(..cut).collect();
        if !sentence.trim().is_empty() {
            out.push(Heard::Sentence(sentence.trim().to_owned()));
        }
        if end {
            self.said.clear();
        }
        out
    }

    /// The translated words left waiting for longer than `after`.
    fn idle(&mut self, after: Duration) -> Option<String> {
        if self.pending.trim().is_empty() || !self.changed.is_some_and(|c| c.elapsed() > after) {
            return None;
        }
        Some(std::mem::take(&mut self.pending).trim().to_owned())
    }
}

/* ---------- the two seams ---------- */

/// Speech to translated sentences. `audio` brings 16 kHz mono chunks; runs until `stop` or an error.
pub trait Interpreter: Send {
    fn run(&mut self, audio: &mpsc::Receiver<Vec<i16>>, target: &str, stop: &AtomicBool, on: &mut dyn FnMut(Heard)) -> Result<(), String>;
}

/// A sentence to speech, in pieces as they arrive (mono, at `rate()`).
pub trait Speaker: Send {
    fn rate(&self) -> u32;
    fn speak(&self, text: &str, lang: &str, stop: &AtomicBool, out: &mut dyn FnMut(Vec<f32>)) -> Result<(), String>;
}

/* ---------- Soniox ---------- */

struct Soniox {
    key: String,
}

const SONIOX_URL: &str = "wss://stt-rt.soniox.com/transcribe-websocket";

fn soniox_config(target: &str) -> Value {
    json!({
        "model": "stt-rt-v6",
        "audio_format": "pcm_s16le",
        "sample_rate": RATE,
        "num_channels": 1,
        "language_hints": ["pt"],
        "language_hints_strict": true,
        "enable_endpoint_detection": true,
        // The shortest wait Soniox allows between the end of speech and the end of the utterance.
        "max_endpoint_delay_ms": 500,
        "translation": { "type": "one_way", "target_language": target },
    })
}

/// A write or a read that could not finish now on the non-blocking socket is not an error: it goes on next round.
fn soft(r: Result<(), tungstenite::Error>) -> Result<(), String> {
    match r {
        Err(tungstenite::Error::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => Ok(()),
        other => other.map_err(|e| format!("A ligação ao Soniox falhou ({e}).")),
    }
}

impl Interpreter for Soniox {
    fn run(&mut self, audio: &mpsc::Receiver<Vec<i16>>, target: &str, stop: &AtomicBool, on: &mut dyn FnMut(Heard)) -> Result<(), String> {
        use tungstenite::{client::IntoClientRequest, stream::MaybeTlsStream, Error, Message};
        let mut req = SONIOX_URL.into_client_request().map_err(|e| e.to_string())?;
        req.headers_mut().insert("Authorization", format!("Bearer {}", self.key).parse().map_err(|_| "A chave do Soniox tem caracteres inválidos.".to_owned())?);
        let (mut ws, _) = tungstenite::connect(req).map_err(|e| match e {
            Error::Http(r) if matches!(r.status().as_u16(), 401 | 403) => "O Soniox recusou a chave. Vê se está certa e se a conta tem saldo.".to_owned(),
            e => format!("Não consegui ligar ao Soniox ({e})."),
        })?;
        ws.send(Message::text(soniox_config(target).to_string())).map_err(|e| format!("A ligação ao Soniox falhou ({e})."))?;
        // From here one thread both sends the audio and reads the results: the socket must not block on either.
        match ws.get_mut() {
            MaybeTlsStream::NativeTls(s) => s.get_mut().set_nonblocking(true),
            MaybeTlsStream::Plain(s) => s.set_nonblocking(true),
            _ => Ok(()),
        }
        .map_err(|e| e.to_string())?;
        let mut asm = Assembler::default();
        loop {
            if stop.load(Ordering::SeqCst) {
                // An empty message ends the stream on the Soniox side.
                let _ = ws.write(Message::text(""));
                let _ = ws.flush();
                return Ok(());
            }
            let mut busy = false;
            loop {
                match audio.try_recv() {
                    Ok(chunk) => {
                        let bytes: Vec<u8> = chunk.iter().flat_map(|s| s.to_le_bytes()).collect();
                        soft(ws.write(Message::binary(bytes)))?;
                        busy = true;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    // The microphone thread ended and said why.
                    Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
                }
            }
            soft(ws.flush())?;
            match ws.read() {
                Ok(Message::Text(t)) => {
                    busy = true;
                    let ev: Value = serde_json::from_str(t.as_str()).unwrap_or_default();
                    if !ev["error_code"].is_null() {
                        let msg = ev["error_message"].as_str().unwrap_or("erro desconhecido");
                        return Err(match ev["error_code"].as_i64() {
                            Some(401) => "O Soniox recusou a chave. Vê se está certa.".to_owned(),
                            Some(402) => "A conta do Soniox está sem saldo.".to_owned(),
                            _ => format!("O Soniox devolveu um erro: {msg}"),
                        });
                    }
                    asm.push(&ev).into_iter().for_each(&mut *on);
                    if ev["finished"] == true {
                        return Err("O Soniox terminou a sessão. Carrega em Começar para continuar.".to_owned());
                    }
                }
                Ok(Message::Close(_)) | Err(Error::ConnectionClosed | Error::AlreadyClosed) => return Err("O Soniox fechou a ligação. Carrega em Começar para continuar.".to_owned()),
                Ok(_) => {}
                Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(format!("A ligação ao Soniox falhou ({e}).")),
            }
            if let Some(s) = asm.idle(IDLE_FLUSH) {
                on(Heard::Sentence(s));
            }
            if !busy {
                thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

/* ---------- ElevenLabs ---------- */

struct ElevenLabs {
    key: String,
    voice: String,
}

const ELEVEN_API: &str = "https://api.elevenlabs.io";
const ELEVEN_MODEL: &str = "eleven_flash_v2_5";

fn eleven_error(e: ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(401) => "O ElevenLabs recusou a chave (401). Vê se está certa.".to_owned(),
        ureq::Error::StatusCode(402 | 429) => "O ElevenLabs recusou o pedido: os créditos do plano acabaram ou há pedidos a mais.".to_owned(),
        ureq::Error::StatusCode(404) => "O ElevenLabs não encontrou a voz escolhida. Carrega as vozes e escolhe outra.".to_owned(),
        e => format!("O ElevenLabs falhou ({e})."),
    }
}

impl Speaker for ElevenLabs {
    fn rate(&self) -> u32 {
        24_000
    }

    fn speak(&self, text: &str, lang: &str, stop: &AtomicBool, out: &mut dyn FnMut(Vec<f32>)) -> Result<(), String> {
        let url = format!("{ELEVEN_API}/v1/text-to-speech/{}/stream?output_format=pcm_24000", self.voice);
        let res = ureq::post(&url).header("xi-api-key", &self.key).send_json(json!({ "text": text, "model_id": ELEVEN_MODEL, "language_code": lang })).map_err(eleven_error)?;
        let mut body = res.into_body().into_reader();
        // 16-bit little-endian samples; a read may end in the middle of one.
        let (mut buf, mut carry) = ([0u8; 4800], None::<u8>);
        loop {
            if stop.load(Ordering::SeqCst) {
                return Ok(());
            }
            let n = body.read(&mut buf).map_err(|e| format!("O áudio do ElevenLabs foi interrompido ({e})."))?;
            if n == 0 {
                return Ok(());
            }
            let bytes: Vec<u8> = carry.take().into_iter().chain(buf[..n].iter().copied()).collect();
            let pairs = bytes.chunks_exact(2);
            carry = pairs.remainder().first().copied();
            out(pairs.map(|p| i16::from_le_bytes([p[0], p[1]]) as f32 / 32768.0).collect());
        }
    }
}

/// The voices of the ElevenLabs account: (id, name). A cloned voice shows up here like the others.
fn eleven_voices(key: &str) -> Result<Vec<(String, String)>, String> {
    let mut res = ureq::get(&format!("{ELEVEN_API}/v2/voices?page_size=100")).header("xi-api-key", key).call().map_err(eleven_error)?;
    let v: Value = res.body_mut().read_json().map_err(|e| format!("Resposta estranha do ElevenLabs ({e})."))?;
    let mut voices: Vec<(String, String)> =
        v["voices"].as_array().into_iter().flatten().filter_map(|x| Some((x["voice_id"].as_str()?.to_owned(), x["name"].as_str().unwrap_or("(sem nome)").to_owned()))).collect();
    voices.sort_by_key(|(_, name)| name.to_lowercase());
    Ok(voices)
}

/* ---------- audio in and out ---------- */

/// The names of the audio outputs Windows offers (speakers, headphones, virtual cables).
pub fn out_names() -> Vec<String> {
    use rodio::cpal::traits::{DeviceTrait, HostTrait};
    rodio::cpal::default_host().output_devices().map(|ds| ds.filter_map(|d| d.description().ok().map(|x| x.name().to_owned())).collect()).unwrap_or_default()
}

/// Opens the chosen output; empty: the Windows default.
fn open_out(name: &str) -> Result<rodio::MixerDeviceSink, String> {
    use rodio::cpal::traits::{DeviceTrait, HostTrait};
    if name.is_empty() {
        return rodio::DeviceSinkBuilder::open_default_sink().map_err(|_| "Não encontrei colunas nem auscultadores: vê o som do Windows.".to_owned());
    }
    let dev = rodio::cpal::default_host()
        .output_devices()
        .map_err(|e| e.to_string())?
        .find(|d| d.description().is_ok_and(|x| x.name() == name))
        .ok_or_else(|| format!("A saída \"{name}\" já não está ligada. Escolhe outra."))?;
    rodio::DeviceSinkBuilder::from_device(dev).and_then(|b| b.open_stream()).map_err(|e| format!("Não consegui abrir a saída \"{name}\" ({e})."))
}

/// Mono samples at the microphone's rate to 16 kHz, 16 bits. A rate that is a multiple of 16 kHz (48 kHz, the usual
/// one) is averaged, which also filters it; any other goes through the voice's resampler.
fn to_16k(mono: &[f32], rate: u32) -> Vec<i16> {
    let x = if rate.is_multiple_of(RATE) {
        mono.chunks((rate / RATE) as usize).map(|c| c.iter().sum::<f32>() / c.len() as f32).collect()
    } else {
        crate::voice::resample(mono, rate, RATE)
    };
    x.iter().map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16).collect()
}

/* ---------- the session ---------- */

#[derive(Default)]
pub struct TranslateState {
    pub on: bool,
    pub status: String,
    pub error: String,
    pub level: f32,
    pub original: String,
    pub partial: String,
    /// The sentences already spoken, oldest first.
    pub log: Vec<String>,
    /// From a finished sentence to its first sound, in milliseconds (the last one measured).
    pub delay_ms: Option<u128>,
}

#[derive(Clone)]
pub struct Translator {
    st: Arc<Mutex<TranslateState>>,
    /// The stop flag of the session running; each session gets its own, so an old one never comes back to life.
    stop: Arc<Mutex<Arc<AtomicBool>>>,
    ctx: egui::Context,
}

impl Translator {
    pub fn new(ctx: egui::Context) -> Self {
        Self { st: Arc::default(), stop: Arc::default(), ctx }
    }

    pub fn with<R>(&self, f: impl FnOnce(&TranslateState) -> R) -> R {
        f(&self.st.lock().unwrap())
    }

    fn set(&self, f: impl FnOnce(&mut TranslateState)) {
        f(&mut self.st.lock().unwrap());
        self.ctx.request_repaint();
    }

    pub fn stop(&self) {
        self.stop.lock().unwrap().store(true, Ordering::SeqCst);
        self.set(|s| {
            s.on = false;
            s.level = 0.0;
            s.status = "Parado".into();
        });
    }

    /// Starts translating with what is saved in the settings; says what is missing when it cannot.
    pub fn start(&self) {
        let s = settings::load();
        let missing = |what: &str| self.set(|st| st.error = what.to_owned());
        let Some(soniox) = unseal(&s.soniox_key) else { return missing("Falta a chave do Soniox.") };
        let Some(eleven) = unseal(&s.elevenlabs_key) else { return missing("Falta a chave do ElevenLabs.") };
        if s.translate_voice.is_empty() {
            return missing("Falta escolher a voz: carrega as vozes e escolhe uma.");
        }
        let stop = Arc::new(AtomicBool::new(false));
        *self.stop.lock().unwrap() = stop.clone();
        self.set(|st| *st = TranslateState { on: true, status: "A ligar…".into(), ..Default::default() });
        let me = self.clone();
        let (lang, out) = (s.translate_lang, s.translate_out);
        thread::spawn(move || {
            let r = me.session(Box::new(Soniox { key: soniox }), Box::new(ElevenLabs { key: eleven, voice: s.translate_voice }), &lang, &out, &stop);
            // Stopped by the person: `stop()` already wrote the state, and a new session may be running.
            if !stop.swap(true, Ordering::SeqCst) {
                me.set(|st| {
                    st.on = false;
                    st.level = 0.0;
                    st.status = "Parado".into();
                    if let Err(e) = r {
                        st.error = e;
                    }
                });
            }
        });
    }

    /// A problem in the microphone or the speaker thread: shown, and the session ends.
    fn fail(&self, stop: &AtomicBool, e: String) {
        if !stop.swap(true, Ordering::SeqCst) {
            self.set(|st| {
                st.on = false;
                st.level = 0.0;
                st.status = "Parado".into();
                st.error = e;
            });
        }
    }

    fn session(&self, mut ears: Box<dyn Interpreter>, voice: Box<dyn Speaker>, lang: &str, out: &str, stop: &Arc<AtomicBool>) -> Result<(), String> {
        let (audio_tx, audio_rx) = mpsc::channel::<Vec<i16>>();
        let (say_tx, say_rx) = mpsc::channel::<(String, Instant)>();

        let (me, flag) = (self.clone(), stop.clone());
        thread::spawn(move || {
            if let Err(e) = me.capture(&audio_tx, &flag) {
                me.fail(&flag, e);
            }
        });

        let (me, flag, lang_out, out) = (self.clone(), stop.clone(), lang.to_owned(), out.to_owned());
        thread::spawn(move || {
            if let Err(e) = me.speak_all(&*voice, &say_rx, &lang_out, &out, &flag) {
                me.fail(&flag, e);
            }
        });

        self.set(|st| st.status = "A ouvir e a traduzir".into());
        ears.run(&audio_rx, lang, stop, &mut |h| match h {
            Heard::Live { original, partial } => self.set(|st| {
                st.original = original;
                st.partial = partial;
            }),
            Heard::Sentence(text) => {
                self.set(|st| {
                    st.log.push(text.clone());
                    let n = st.log.len();
                    if n > 40 {
                        st.log.drain(..n - 40);
                    }
                });
                let _ = say_tx.send((text, Instant::now()));
            }
        })
    }

    /// The microphone, in 40 ms pieces at 16 kHz, until the session stops.
    fn capture(&self, tx: &mpsc::Sender<Vec<i16>>, stop: &AtomicBool) -> Result<(), String> {
        let mic = crate::voice::open_mic().map_err(|e| format!("Não consegui abrir o microfone ({e}). Vê-o em Definições → Voz."))?;
        let (rate, ch) = (mic.sample_rate().get(), mic.channels().get() as usize);
        let frame = (rate as usize / 25).max(1);
        let mut it = mic.into_iter();
        let mut buf = Vec::with_capacity(frame);
        while !stop.load(Ordering::SeqCst) {
            buf.clear();
            for _ in 0..frame {
                let mut sum = 0.0;
                for _ in 0..ch {
                    sum += it.next().ok_or("O microfone deixou de responder.")?;
                }
                buf.push(sum / ch as f32);
            }
            let rms = (buf.iter().map(|x| x * x).sum::<f32>() / buf.len() as f32).sqrt();
            self.set(|st| st.level = (rms * 12.0).min(1.0));
            if tx.send(to_16k(&buf, rate)).is_err() {
                break;
            }
        }
        Ok(())
    }

    /// Speaks the sentences in order on the chosen output, each one as its audio arrives.
    fn speak_all(&self, voice: &dyn Speaker, rx: &mpsc::Receiver<(String, Instant)>, lang: &str, out: &str, stop: &AtomicBool) -> Result<(), String> {
        let sink = open_out(out)?;
        let player = rodio::Player::connect_new(sink.mixer());
        let (one, rate) = (1.try_into().unwrap(), voice.rate().try_into().map_err(|_| "Taxa de áudio inválida.".to_owned())?);
        while !stop.load(Ordering::SeqCst) {
            let Ok((text, since)) = rx.recv_timeout(Duration::from_millis(100)) else {
                // The interpreter ended (the sender is gone) or nothing to say yet.
                if matches!(rx.try_recv(), Err(mpsc::TryRecvError::Disconnected)) {
                    break;
                }
                continue;
            };
            let mut first = true;
            voice.speak(&text, lang, stop, &mut |samples| {
                if std::mem::take(&mut first) {
                    let ms = since.elapsed().as_millis();
                    self.set(|st| st.delay_ms = Some(ms));
                }
                player.append(rodio::buffer::SamplesBuffer::new(one, rate, samples));
            })?;
        }
        player.stop();
        Ok(())
    }
}

/* ---------- the page ---------- */

type Voices = Arc<Mutex<Option<Result<Vec<(String, String)>, String>>>>;

#[derive(Default)]
pub struct TranslateUi {
    soniox_draft: String,
    eleven_draft: String,
    voices: Voices,
    loading_voices: bool,
    outs: Option<Vec<String>>,
}

fn title(ui: &mut Ui, text: &str, hint: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(text.to_uppercase()).font(display(13.0)).color(theme::BRIGHT).extra_letter_spacing(1.6));
    if !hint.is_empty() {
        ui.label(RichText::new(hint).small().color(theme::MUTED));
    }
}

/// One key: saved (with "Remover") or a field to paste it. Returns the new encrypted value when it changed.
fn key_row(ui: &mut Ui, name: &str, saved: bool, draft: &mut String, acc: Accent) -> Option<String> {
    let mut new = None;
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(name).color(theme::BRIGHT).strong());
        if saved {
            ui.label(RichText::new("guardada, cifrada neste PC").color(theme::GREEN));
            if button(ui, "Remover", false, acc).clicked() {
                new = Some(String::new());
            }
        } else {
            ui.add(egui::TextEdit::singleline(draft).password(true).hint_text("chave da API").desired_width(260.0));
            if button(ui, "Guardar", true, acc).clicked() && !draft.trim().is_empty() {
                new = Some(seal(draft));
                draft.clear();
            }
        }
    });
    new
}

pub fn view(ui: &mut Ui, tr: &Translator, st: &mut TranslateUi, acc: Accent) {
    let mut s = settings::load();
    let before = s.clone();
    let on = tr.with(|t| t.on);

    ui_kit::hint(ui, "Esta é a única parte do Jarvis que gasta dinheiro além das subscrições das IA: o Soniox cobra por tempo de utilização (saldo pré-pago) e o ElevenLabs é uma subscrição mensal. Usa as tuas chaves e só corre enquanto estiver ligada.", true, acc);
    ui.add_space(10.0);

    title(ui, "Chaves", "soniox.com (transcrição e tradução) e elevenlabs.io (voz). Ficam cifradas neste PC.");
    if let Some(k) = key_row(ui, "Soniox", !s.soniox_key.is_empty(), &mut st.soniox_draft, acc) {
        s.soniox_key = k;
    }
    if let Some(k) = key_row(ui, "ElevenLabs", !s.elevenlabs_key.is_empty(), &mut st.eleven_draft, acc) {
        s.elevenlabs_key = k;
        *st.voices.lock().unwrap() = None;
    }
    ui.add_space(10.0);

    title(ui, "Língua de saída", "Falas em português; a reunião ouve nesta língua.");
    ui.horizontal_wrapped(|ui| {
        for (code, name) in LANGS {
            if button(ui, name, s.translate_lang == code, acc).clicked() {
                s.translate_lang = code.to_owned();
            }
        }
    });
    ui.add_space(10.0);

    title(ui, "Voz", "As vozes da tua conta ElevenLabs. Uma voz clonada por ti aparece nesta lista como as outras.");
    ui.horizontal_wrapped(|ui| {
        let loaded = st.voices.lock().unwrap().clone();
        if loaded.is_some() {
            st.loading_voices = false;
        }
        let shown = if s.translate_voice.is_empty() { "Nenhuma escolhida".to_owned() } else { s.translate_voice_name.clone() };
        egui::ComboBox::from_id_salt("translate-voice").selected_text(shown).width(260.0).show_ui(ui, |ui| {
            for (id, name) in loaded.iter().flatten().flatten() {
                if ui.selectable_label(s.translate_voice == *id, name).clicked() {
                    s.translate_voice = id.clone();
                    s.translate_voice_name = name.clone();
                }
            }
        });
        if button(ui, if st.loading_voices { "A carregar…" } else { "Carregar as vozes" }, false, acc).clicked() && !st.loading_voices {
            match unseal(&s.elevenlabs_key) {
                Some(key) => {
                    st.loading_voices = true;
                    let (slot, ctx) = (st.voices.clone(), ui.ctx().clone());
                    thread::spawn(move || {
                        *slot.lock().unwrap() = Some(eleven_voices(&key));
                        ctx.request_repaint();
                    });
                }
                None => *st.voices.lock().unwrap() = Some(Err("Guarda primeiro a chave do ElevenLabs.".to_owned())),
            }
        }
        if let Some(Err(e)) = &loaded {
            ui.label(RichText::new(e).color(theme::AMBER));
        }
    });
    ui.add_space(10.0);

    title(ui, "Saída de áudio", "Para a reunião ouvir a tradução, instala um cabo de áudio virtual (por exemplo o VB-CABLE), escolhe aqui \"CABLE Input\" e, no Teams ou no Zoom, escolhe \"CABLE Output\" como microfone. Com a saída predefinida, a tradução sai nas tuas colunas.");
    ui.horizontal_wrapped(|ui| {
        let outs = st.outs.get_or_insert_with(out_names).clone();
        let shown = if s.translate_out.is_empty() { "Predefinida do Windows".to_owned() } else { s.translate_out.clone() };
        egui::ComboBox::from_id_salt("translate-out").selected_text(shown).width(320.0).show_ui(ui, |ui| {
            if ui.selectable_label(s.translate_out.is_empty(), "Predefinida do Windows").clicked() {
                s.translate_out.clear();
            }
            for n in &outs {
                if ui.selectable_label(s.translate_out == *n, n).clicked() {
                    s.translate_out = n.clone();
                }
            }
        });
        if button(ui, "Atualizar a lista", false, acc).clicked() {
            st.outs = None;
        }
    });
    ui.add_space(14.0);

    if s.soniox_key != before.soniox_key || s.elevenlabs_key != before.elevenlabs_key || s.translate_lang != before.translate_lang || s.translate_voice != before.translate_voice || s.translate_out != before.translate_out {
        let new = s.clone();
        settings::update(|x| {
            x.soniox_key = new.soniox_key;
            x.elevenlabs_key = new.elevenlabs_key;
            x.translate_lang = new.translate_lang;
            x.translate_voice = new.translate_voice;
            x.translate_voice_name = new.translate_voice_name;
            x.translate_out = new.translate_out;
        });
    }

    ui.horizontal_wrapped(|ui| {
        if on {
            if button(ui, "Parar", true, acc).clicked() {
                tr.stop();
            }
        } else if button(ui, "Começar", true, acc).on_hover_text("Abre o microfone e começa a traduzir. As alterações acima aplicam-se ao começar.").clicked() {
            tr.start();
        }
        tr.with(|t| {
            if !t.status.is_empty() {
                ui.label(RichText::new(&t.status).color(if t.on { theme::GREEN } else { theme::MUTED }));
            }
            if t.on {
                let (r, _) = ui.allocate_exact_size(egui::vec2(80.0, 6.0), egui::Sense::hover());
                ui.painter().rect_filled(r, 3.0, theme::alpha(acc.main, 0.15));
                ui.painter().rect_filled(egui::Rect::from_min_size(r.min, egui::vec2(r.width() * t.level, r.height())), 3.0, acc.main);
            }
            if let Some(ms) = t.delay_ms {
                ui.label(RichText::new(format!("da frase ao som: {ms} ms")).small().color(theme::MUTED));
            }
        });
    });
    tr.with(|t| {
        if !t.error.is_empty() {
            ui.add_space(8.0);
            ui_kit::hint(ui, &t.error, true, acc);
        }
        if !t.original.is_empty() || !t.partial.is_empty() {
            ui.add_space(12.0);
            ui.label(RichText::new(&t.original).color(theme::TEXT));
            ui.label(RichText::new(&t.partial).color(theme::MUTED).italics());
        }
        if !t.log.is_empty() {
            ui.add_space(12.0);
            for line in t.log.iter().rev().take(12) {
                ui.label(RichText::new(line).color(theme::BRIGHT));
            }
        }
    });
    ui.add_space(24.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tok(text: &str, is_final: bool, translated: bool) -> Value {
        json!({ "text": text, "is_final": is_final, "translation_status": if translated { "translation" } else { "original" } })
    }

    fn sentences(out: Vec<Heard>) -> Vec<String> {
        out.into_iter().filter_map(|h| if let Heard::Sentence(s) = h { Some(s) } else { None }).collect()
    }

    #[test]
    fn sentence_end_waits_for_what_follows() {
        assert_eq!(sentence_end("Hello there"), 0);
        // The last full stop may still be the middle of a number or of a sentence arriving.
        assert_eq!(sentence_end("It costs 3.5 euros."), 0);
        assert_eq!(sentence_end("Hello. How are"), 6);
        assert_eq!(sentence_end("¿Qué tal? Bien"), "¿Qué tal?".len());
        assert_eq!(sentence_end("你好。再见"), "你好。".len());
        assert_eq!(sentence_end("كيف حالك؟ بخير"), "كيف حالك؟".len());
    }

    #[test]
    fn final_translation_is_cut_into_sentences() {
        let mut a = Assembler::default();
        let out = a.push(&json!({ "tokens": [tok("Olá.", true, false), tok(" Tudo", false, false), tok("Hello.", true, true), tok(" How", true, true), tok(" are", false, true)] }));
        match &out[0] {
            Heard::Live { original, partial } => {
                assert_eq!(original, "Olá. Tudo");
                assert_eq!(partial, "Hello. How are");
            }
            Heard::Sentence(_) => panic!("the live text comes first"),
        }
        assert_eq!(sentences(out), ["Hello."]);
        // The end of the utterance speaks what was left, even without a full stop.
        let out = a.push(&json!({ "tokens": [tok(" are you", true, true), tok("<end>", true, false)] }));
        assert_eq!(sentences(out), ["How are you"]);
        assert!(a.pending.is_empty() && a.said.is_empty());
    }

    #[test]
    fn words_left_waiting_are_spoken_after_a_pause() {
        let mut a = Assembler::default();
        assert!(sentences(a.push(&json!({ "tokens": [tok("Good morning", true, true)] }))).is_empty());
        assert_eq!(a.idle(Duration::from_secs(60)), None);
        assert_eq!(a.idle(Duration::ZERO).as_deref(), Some("Good morning"));
        assert_eq!(a.idle(Duration::ZERO), None);
    }

    #[test]
    fn the_microphone_is_brought_to_16k() {
        assert_eq!(to_16k(&[0.5; 6], 48_000).len(), 2);
        assert_eq!(to_16k(&[1.5, -1.5], 16_000), [32767, -32767]);
    }

    #[test]
    fn soniox_config_asks_for_one_way_translation() {
        let c = soniox_config("es");
        assert_eq!(c["translation"], json!({ "type": "one_way", "target_language": "es" }));
        assert_eq!(c["audio_format"], "pcm_s16le");
    }
}
