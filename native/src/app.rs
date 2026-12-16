//! Main window: sidebar (sprint, sections with counts, refresh), HUD background with the reactor, and the views.

use crate::{
    hud,
    agenda::{self, Agenda, AgendaUi},
    azdo,
    board::Board,
    brain,
    chat::{self, ChatEvent, Chats},
    chat_view::{self, Action, ChatUi},
    cleanup::{self, CleanupUi},
    dashboard, events, motion, notify, prs::{self, Prs},
    sysmon::SysMon,
    settings, settings_view,
    tasks::{self, TasksUi},
    theme, ui_kit, views,
    voice::Voice,
};
use eframe::egui::{self, pos2, vec2, Align, Color32, CornerRadius, Frame, Layout, Margin, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender},
        Arc, OnceLock,
    },
    time::Instant,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    Today,
    /// The free conversation: talk, tasks, emails (chat_view in the "geral" mode).
    Jarvis,
    Agenda,
    /// The personal list (Notion and own tasks): "Pessoais" in the menu.
    Tasks,
    /// The board in one page, "Tarefas" in the menu: mine in Refined, doing now, free to pick up, review and QA, hours.
    Work,
    Prs,
    Chat,
    Cleanup,
    /// "O meu processo" (rh mode): the stages, the Excel, the criteria, the follow-ups and the templates.
    Process,
    /// Tradução em reuniões: what is said in Portuguese, spoken in another language (translate.rs).
    Translate,
    /// The first screen: the orb and the cards (hud.rs). Every other view is a page a card leads to.
    Briefing,
    /// A tab a team pack adds (`[[tab]]`): the index in `profile::pack_tabs`.
    Pack(usize),
    Settings,
}


/// Where a card on the orb screen leads: deeper (its own cards), to a page, or to a small action.
#[derive(Clone, Copy, PartialEq)]
enum Target {
    Section(View),
    Go(View),
    More,
    Back,
    Weather,
    Briefing,
    Notifications,
}

/// The spoken summary of the day. A narrator thread says one step after another (Piper) and moves `idx`; the screen
/// shows the caption and brings that step's card in front. A step without a card is the closing line.
struct Brief {
    steps: Vec<(Option<LiveKind>, String)>,
    idx: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// When each step began, for the cards' entrance.
    seen: Vec<Option<f64>>,
}

/// What a live card around the orb is, to know what its buttons do.
#[derive(Clone, Copy, PartialEq)]
enum LiveKind {
    Tasks,
    Weather,
    Prs,
    Music,
    Agenda,
    Notices,
    Chats,
    Sys,
}

/// The cards that open more cards around the orb; the others go straight to their page.
fn has_children(v: View) -> bool {
    // Every page opens in the middle straight away: sub-cards that all led to the same page were noise.
    let _ = v;
    false
}

const NAV: [(View, &str); 8] = [
    (View::Today, "Hoje"),
    (View::Work, "Tarefas"),
    (View::Tasks, "Pessoais"),
    (View::Prs, "PRs"),
    (View::Chat, "Chat"),
    (View::Process, "O meu processo"),
    (View::Translate, "Tradução"),
    (View::Cleanup, "Limpeza"),
];

/// Views of the development mode (board, PRs, hours, cleanup): not in the menu when that mode is off.
fn dev_only(v: View) -> bool {
    matches!(v, View::Work | View::Prs | View::Cleanup)
}

/// Views of the rh mode: not in the menu when that mode is off.
fn rh_only(v: View) -> bool {
    matches!(v, View::Process)
}

/// The key a menu entry is saved under in `Profile.menu_hidden` ("agenda", "prs"…).
fn menu_key(v: View) -> String {
    format!("{v:?}").to_lowercase()
}

/// The menu entries a person may hide (Hoje always stays): (key, label, only with the dev mode).
pub fn menu_entries() -> Vec<(String, &'static str, bool)> {
    NAV.iter().filter(|(v, _)| *v != View::Today && (!rh_only(*v) || crate::profile::has_mode(crate::profile::RH))).map(|(v, l)| (menu_key(*v), *l, dev_only(*v))).collect()
}

/// Whether a view belongs to the modes that are on and was not hidden by the person (Definições → O meu Jarvis).
pub fn shown(v: View) -> bool {
    (!dev_only(v) || crate::profile::dev()) && (!rh_only(v) || crate::profile::has_mode(crate::profile::RH)) && (matches!(v, View::Today | View::Settings | View::Briefing) || !crate::profile::get().menu_hidden.contains(&menu_key(v)))
}

#[derive(Clone)]
pub enum AppEvent {
    Show,
    /// Ctrl+Alt+J: talk to Jarvis.
    Hotkey,
    Voice,
    Refresh,
    Quit,
    OpenUrl(String),
    OpenChat(String),
    /// A new general conversation, opened in the Chat view.
    NewChat,
    /// "Fazer a entrevista" in O meu processo: a conversation (rh) where Jarvis asks about the person's process.
    ProcessInterview,
    Go(View),
    /// Something changed (a notice): just draw a new frame.
    Repaint,
    Music(crate::music::Cmd),
    /// The music player in its own small window (true) or back on Hoje (false).
    MusicWindow(bool),
    /// Opens (or brings to the front) the notifications window.
    Notifications,
}

static POST: OnceLock<(Sender<AppEvent>, egui::Context)> = OnceLock::new();

pub fn init_post(tx: Sender<AppEvent>, ctx: egui::Context) {
    let _ = POST.set((tx, ctx));
}

/// Sends an event to the app from anywhere (toasts, voice, background threads) and wakes it up.
pub fn post(ev: AppEvent) {
    if let Some((tx, ctx)) = POST.get() {
        let _ = tx.send(ev);
        ctx.request_repaint();
    }
}

pub struct JarvisApp {
    view: View,
    acc: theme::Accent,
    board: Board,
    events: Receiver<AppEvent>,
    quitting: bool,
    started: Instant,
    hotkey_note: Option<String>,
    /// The notifications window: open, and to be brought to the front on the next frame.
    notif_open: bool,
    notif_focus: bool,
    shot: Option<(PathBuf, bool, String)>,
    shot_done: Arc<AtomicBool>,
    chats: Chats,
    chat_ui: ChatUi,
    agenda: Agenda,
    agenda_ui: AgendaUi,
    tasks_ui: TasksUi,
    prs: Prs,
    cleanup_ui: CleanupUi,
    hours_ui: views::HoursUi,
    pack_ui: crate::pack_tab::PackUi,
    voice: Voice,
    translator: crate::translate::Translator,
    translate_ui: crate::translate::TranslateUi,
    reminded: std::collections::HashSet<String>,
    last_board: Option<Instant>,
    last_prs: u64,
    last_tick: Instant,
    sysmon: SysMon,
    music: crate::music::Music,
    /// Accumulated reactor rotation and the time of the last frame (the reactor speeds up while Jarvis works).
    reactor_phase: f32,
    last_time: f64,
    /// The view on screen and when it arrived (for the entrance), and a counter that restarts the section rule.
    view_shown: View,
    /// In a narrow window the menu is a drawer: opened with the Menu button, closed when a section is picked.
    /// The card open on the home (None = the first level) and when it opened.
    section: Option<View>,
    section_at: f64,
    /// "Ver mais" is open: the cards that are not in the main row.
    more: bool,
    /// The live card (tasks, PRs, music, agenda) brought to the front of the orb.
    front: Option<usize>,
    /// Pages popped out into a window of their own.
    popped: Vec<View>,
    /// The spoken summary of the day that runs when "Hoje" is clicked.
    brief: Option<Brief>,
    shot_brief: bool,
    /// How busy Jarvis is (0..1), for the orb in the home.
    energy: f32,
    view_at: f64,
    view_seq: u64,
    /// "Começar" waiting for the engine choice.
    start_choice: Option<StartChoice>,
    /// Start-up sequence: when it began (None once done or when skipped).
    boot: Option<f64>,
    /// The guided first run, while it is on screen (a person who never had a profile).
    welcome: Option<crate::welcome::Welcome>,
    // Kept alive for the whole run: dropping them removes the tray icon / unregisters the hotkey.
    _tray: Option<tray_icon::TrayIcon>,
    _hotkey: Option<global_hotkey::GlobalHotKeyManager>,
}

fn view_from(name: &str) -> View {
    match name {
        "work" | "board" | "now" | "review" | "refined" | "hours" => View::Work,
        "chat" | "chat-rh" | "chat-review" => View::Chat,
        "agenda" => View::Agenda,
        "tasks" => View::Tasks,
        "prs" => View::Prs,
        "cleanup" => View::Cleanup,
        "process" | "processo" => View::Process,
        "translate" => View::Translate,
        "settings" => View::Settings,
        "jarvis" => View::Jarvis,
        "today" | "hoje" => View::Today,
        "briefing" | "hud" | "inicio" => View::Briefing,
        n if n.starts_with("pack") => View::Pack(n[4..].parse().unwrap_or(0)),
        "eu" => {
            settings_view::open_mine();
            View::Settings
        }
        _ => View::Briefing,
    }
}

impl JarvisApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        events: Receiver<AppEvent>,
        tray: Option<tray_icon::TrayIcon>,
        hotkey: Option<global_hotkey::GlobalHotKeyManager>,
        hotkey_note: Option<String>,
    ) -> Self {
        let s = settings::load();
        let acc = theme::accent(&s.accent);
        theme::install_fonts(&cc.egui_ctx);
        theme::install_style(&cc.egui_ctx, acc);
        cc.egui_ctx.set_zoom_factor(settings_view::zoom(&s));
        let poll = if s.poll_minutes == 0 { 5 } else { s.poll_minutes };
        let board = Board::start(cc.egui_ctx.clone(), poll);
        // Dev aid: JARVIS_SHOT_RS=<file.png>[ JARVIS_SHOT_VIEW=now|review|refined|hours] saves one screenshot and quits.
        let shot_view = std::env::var("JARVIS_SHOT_VIEW").unwrap_or_default();
        let chats = Chats::load(cc.egui_ctx.clone());
        if shot_view == "chat-rh" {
            chats.seed_demo_rh();
        }
        if shot_view == "chat" {
            chats.seed_demo();
        }
        if shot_view == "chat-review" {
            chats.seed_demo_review();
        }
        let mut app = Self {
            view: view_from(&shot_view),
            acc,
            board: board.clone(),
            events,
            quitting: false,
            started: Instant::now(),
            hotkey_note,
            notif_open: std::env::var("JARVIS_SHOT_VIEW").is_ok_and(|v| v == "notificacoes"),
            notif_focus: false,
            shot: std::env::var("JARVIS_SHOT_RS").ok().map(|p| (PathBuf::from(p), false, shot_view.clone())),
            shot_done: Arc::new(AtomicBool::new(false)),
            chats: chats.clone(),
            chat_ui: ChatUi::default(),
            agenda: Agenda::new(cc.egui_ctx.clone()),
            agenda_ui: AgendaUi::default(),
            tasks_ui: TasksUi::default(),
            prs: Prs::start(cc.egui_ctx.clone(), poll),
            cleanup_ui: CleanupUi::default(),
            hours_ui: views::HoursUi::default(),
            pack_ui: Default::default(),
            voice: Voice::new(cc.egui_ctx.clone(), chats.clone(), board),
            translator: crate::translate::Translator::new(cc.egui_ctx.clone()),
            translate_ui: Default::default(),
            reminded: Default::default(),
            last_board: None,
            last_prs: 0,
            last_tick: Instant::now(),
            sysmon: SysMon::start(cc.egui_ctx.clone()),
            music: crate::music::Music::start(cc.egui_ctx.clone()),
            reactor_phase: 0.0,
            start_choice: None,
            last_time: 0.0,
            view_shown: View::Today,
            section: std::env::var("JARVIS_SHOT_SECTION").ok().map(|s| view_from(&s)),
            section_at: 0.0,
            more: false,
            front: std::env::var("JARVIS_SHOT_FRONT").ok().and_then(|s| s.parse().ok()),
            popped: Vec::new(),
            brief: None,
            shot_brief: false,
            energy: 0.0,
            view_at: 0.0,
            view_seq: 0,
            boot: (!std::env::args().any(|a| a == "--hidden") && std::env::var("JARVIS_SHOT_RS").is_err() && !motion::reduced()).then_some(-1.0),
            welcome: (crate::profile::needs_welcome() || shot_view == "welcome").then(crate::welcome::Welcome::new),
            _tray: tray,
            _hotkey: hotkey,
        };
        // The team packs follow their git repositories, so a skill changed by the team reaches everyone.
        std::thread::spawn(|| {
            let lines = crate::profile::update_packs();
            if !lines.is_empty() {
                crate::notify::notify("Pacotes de equipa", &lines.join(" "), AppEvent::Go(View::Settings));
                post(AppEvent::Refresh);
            }
        });
        // A new release on GitHub: a notice once and "Atualizar" at the bottom of the menu.
        if std::env::var("JARVIS_SHOT_RS").is_err() || std::env::var("JARVIS_UPDATE_FROM").is_ok() {
            crate::update::start();
        }
        // The start-up sound, with the start-up sequence (not when starting hidden in the tray, nor for screenshots).
        if !std::env::args().any(|a| a == "--hidden") && std::env::var("JARVIS_SHOT_RS").is_err() {
            crate::sound::play_startup(if s.startup_sound.is_empty() { "original" } else { &s.startup_sound }, &s.startup_sound_file);
        }
        // Two claps open the voice (Definições → Voz turns it off). Not in the screenshot runs: no microphone there.
        if std::env::var("JARVIS_SHOT_VOICE").is_err() && std::env::var("JARVIS_DATA_DIR").is_err() {
            crate::clap::start(app.voice.clone());
        }
        // JARVIS_SHOT_START=<id>: the engine question of "Começar", for screenshots.
        if let Some(id) = std::env::var("JARVIS_SHOT_START").ok().and_then(|v| v.parse().ok()) {
            app.start_choice = Some(StartChoice { id, title: "Exemplo de item".into(), engine: "claude".into(), model: "auto".into(), remember: false });
        }
        // JARVIS_SHOT_NOTIFY=1: two notices inside the window, for screenshots.
        if std::env::var("JARVIS_SHOT_NOTIFY").is_ok() {
            notify::notify("#8777 voltou para trás", "Ana Silva: a localização continua a ficar disabled ao manter no fornecedor", AppEvent::Show);
            notify::notify("Comentário no PR !3211", "Nuno Chumbo: falta o data-test-id no botão novo", AppEvent::Show);
        }
        if std::env::var("JARVIS_SHOT_VOICE").is_ok() {
            app.voice.demo();
        }
        // JARVIS_SHOT_WINDOW=1 also opens the demo conversation in its own window (checks the extra viewports).
        if shot_view == "chat" && std::env::var("JARVIS_SHOT_WINDOW").is_ok() {
            if let Some(id) = app.chats.with(|cs| cs.first().map(|c| c.id.clone())) {
                app.open_window(&id);
            }
        }
        app
    }

    fn show_window(ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }
}

impl eframe::App for JarvisApp {
    // Runs even while the window is hidden in the tray, whenever the tray or the hotkey wakes us up.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(ev) = self.events.try_recv() {
            match ev {
                AppEvent::Show => {
                    Self::show_window(ctx);
                    crate::update::on_show();
                }
                AppEvent::Repaint => {}
                AppEvent::Music(c) => self.music.send(c),
                AppEvent::MusicWindow(on) => settings::update(|s| s.music_window = on),
                AppEvent::Notifications => {
                    self.notif_open = true;
                    self.notif_focus = true;
                }
                AppEvent::Hotkey | AppEvent::Voice => self.voice.toggle(),
                AppEvent::Refresh => {
                    self.board.refresh();
                    self.prs.refresh();
                }
                AppEvent::OpenUrl(u) => brain::open(&u),
                AppEvent::OpenChat(id) => self.open_window(&id),
                AppEvent::NewChat => {
                    self.chat_ui.selected = Some(self.chats.create(None, None, None));
                    self.view = View::Chat;
                    Self::show_window(ctx);
                }
                AppEvent::ProcessInterview => {
                    let id = self.chats.create_rh("O meu processo");
                    self.chats.send(&id, &crate::processo::interview_prompt(), false, chat::engine());
                    self.chat_ui.selected = Some(id);
                    self.view = View::Chat;
                    Self::show_window(ctx);
                }
                AppEvent::Go(v) => {
                    self.view = v;
                    Self::show_window(ctx);
                }
                AppEvent::Quit => {
                    self.voice.end();
                    self.chats.stop_all();
                    self.quitting = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
        for ev in self.chats.take_events() {
            match ev {
                ChatEvent::Handoff(url) => brain::open(&url),
                ChatEvent::Implement(id) => {
                    if let Some(w) = self.chats.with(|cs| cs.iter().find(|c| c.id == id).and_then(|c| c.worktree.clone())) {
                        brain::exclude_jarvis_dir(&w);
                    }
                    self.board.refresh();
                    self.open_window(&id);
                    if let Some(title) = self.chats.with(|cs| cs.iter().find(|c| c.id == id).map(|c| c.title.clone())) {
                        notify::alert("Pronto para implementar", &format!("{title}: escolhe Claude Code ou Antigravity."), AppEvent::OpenChat(id.clone()));
                    }
                }
                ChatEvent::TurnEnd(id) => self.turn_ended(ctx, &id),
            }
        }
        self.background(ctx);
        // F11: full screen and back; Esc also leaves it.
        let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        if ctx.input(|i| i.key_pressed(egui::Key::F11)) || (full && ctx.input(|i| i.key_pressed(egui::Key::Escape))) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
        }
        // Closing the window hides it in the tray; Sair in the tray menu quits.
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
        if let Some((path, requested, _)) = &mut self.shot {
            let ready = self.board.with(|b| b.data.is_some() || b.error.is_some());
            if self.shot_done.load(Ordering::SeqCst) {
                self.quitting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if !*requested && ready && self.started.elapsed().as_secs_f32() > std::env::var("JARVIS_SHOT_DELAY").ok().and_then(|s| s.parse().ok()).unwrap_or(2.0) {
                *requested = true;
                let (path, done, repaint) = (path.clone(), self.shot_done.clone(), ctx.clone());
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
                    let [w, h] = img.size;
                    let rgba: Vec<u8> = img.pixels.iter().flat_map(|p| p.to_array()).collect();
                    if let Some(buf) = image::RgbaImage::from_raw(w as u32, h as u32, rgba) {
                        let _ = buf.save(&path);
                    }
                    done.store(true, Ordering::SeqCst);
                    repaint.request_repaint();
                })));
            }
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let acc = self.acc;
        self.chat_ui.voice_on = self.voice.with(|v| v.on);
        // The reactor turns slowly; 30 fps is plenty and keeps the CPU quiet.
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));

        // Jarvis at work (a reply, the board or the PRs loading, the voice thinking) spins the reactor up and makes
        // the core pulse; it settles back when the work is done.
        let now = motion::now(ui.ctx());
        let dt = if self.last_time > 0.0 { (now - self.last_time).clamp(0.0, 0.1) as f32 } else { 0.0 };
        self.last_time = now;
        let working = self.chats.with(|cs| cs.iter().any(|c| c.busy))
            || self.board.with(|b| b.loading)
            || self.prs.with(|p| p.loading)
            || self.brief.is_some()
            || self.voice.with(|v| v.on && v.phase != "idle");
        let energy = motion::tween(ui.ctx(), egui::Id::unique("reactor-energy"), if working { 1.0 } else { 0.0 }, 0.6, 0.0);
        let speed = if motion::reduced() { 0.5 } else { 1.0 + 2.6 * energy };
        self.reactor_phase += dt * speed;
        let t = self.reactor_phase;
        // A view of a mode that was switched off (or asked for by a screenshot) falls back to Hoje.
        if !shown(self.view) {
            self.view = View::Briefing;
        }

        // The first run takes the whole window until it is done or skipped.
        if let Some(w) = &mut self.welcome {
            let mut done = false;
            egui::CentralPanel::default().frame(Frame::new().fill(theme::BG).inner_margin(Margin { left: 34, right: 34, top: 28, bottom: 10 })).show(ui, |ui| {
                paint_grid(ui, acc);
                ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    let width = ui.available_width().min(760.0);
                    let pad = ((ui.available_width() - width) / 2.0).max(0.0);
                    ui.horizontal_top(|ui| {
                        ui.add_space(pad);
                        ui.vertical(|ui| {
                        ui.set_width(width);
                        ui.horizontal(|ui| {
                            let (rect, _) = ui.allocate_exact_size(vec2(64.0, 64.0), Sense::hover());
                            paint_reactor(ui, rect, acc, t, energy, 1.0);
                            ui.add_space(8.0);
                            ui.vertical(|ui| {
                                ui.add_space(12.0);
                                ui.label(RichText::new("Jarvis").font(ui_kit::display(26.0)).color(theme::BRIGHT));
                                ui.label(RichText::new("Primeiro arranque").font(ui_kit::display(11.5)).color(acc.light));
                            });
                        });
                        ui.add_space(22.0);
                        done = crate::welcome::view(ui, w, acc);
                        });
                    });
                });
            });
            if done {
                self.welcome = None;
                self.view = View::Briefing;
                self.view_at = now;
            }
            self.boot_overlay(ui.ctx(), acc, t, now);
            notify::draw(ui.ctx(), acc);
            return;
        }

        // Esc goes one level back: from a page to the cards, from the cards of a section to the first level.
        if ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) && ui.ctx().memory(|m| m.focused().is_none()) && self.boot.is_none() {
            if let Some(b) = self.brief.take() {
                b.stop.store(true, std::sync::atomic::Ordering::SeqCst);
            } else if self.front.take().is_some() {
            } else if self.view != View::Briefing {
                self.view = View::Briefing;
            } else if self.section.is_some() {
                self.section = None;
                self.section_at = now;
            } else if self.more {
                self.more = false;
                self.section_at = now;
            }
        }
        self.energy = energy;
        // The orb screen is always there. A page is not another screen: it comes to the front, in the middle, over
        // the orb and its cards (the same way a card of the home comes to the front), and Esc or a click outside sends
        // it back.
        if self.view != self.view_shown {
            self.view_shown = self.view;
            self.view_at = now;
            self.view_seq += 1;
            ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("view-seq"), self.view_seq));
        }
        egui::CentralPanel::default().frame(Frame::new().fill(theme::BG)).show(ui, |ui| {
            self.home_screen(ui, acc);
        });
        if self.view != View::Briefing {
            self.stage(&ui.ctx().clone(), acc, now);
        }
        self.start_dialog(&ui.ctx().clone(), acc);
        self.boot_overlay(ui.ctx(), acc, t, now);
        notify::draw(ui.ctx(), acc);

        let ctx = ui.ctx().clone();
        if let Some(id) = ui_kit::take_start(&ctx) {
            self.start_item(id);
        }
        if let Some((key, thread)) = prs::take_fix(&ctx) {
            self.fix_pr(&key, thread);
        }
        if let Some(key) = prs::take_review(&ctx) {
            self.review_pr(&key);
        }
        if let Some(key) = prs::take_conflicts(&ctx) {
            self.resolve_conflicts_pr(&key);
        }
        self.chat_windows(&ctx, acc);
        self.page_windows(&ctx, acc);
        self.voice_panel(&ctx, acc, t);
        self.music_window(&ctx, acc);
        self.notifications_window(&ctx, acc);
    }
}

impl JarvisApp {
    /// Start-up: the reactor lights up in the middle of the window and its rings draw in, then the HUD shows through.
    /// About a second; a click skips it. Not shown when starting hidden, in screenshots or with reduced motion.
    fn boot_overlay(&mut self, ctx: &egui::Context, acc: theme::Accent, phase: f32, now: f64) {
        let Some(start) = self.boot else { return };
        let start = if start < 0.0 {
            self.boot = Some(now);
            now
        } else {
            start
        };
        let e = (now - start) as f32;
        if e > 1.35 || ctx.input(|i| i.pointer.any_click() || i.key_pressed(egui::Key::Escape)) {
            self.boot = None;
            // The screen behind arrives as the start-up sequence leaves.
            self.view_at = now;
            return;
        }
        ctx.request_repaint();
        let screen = ctx.content_rect();
        let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("boot")));
        let fade = 1.0 - motion::ease_out(((e - 0.95) / 0.4).max(0.0));
        p.rect_filled(screen, 0.0, theme::alpha(theme::BG, fade));
        let drawn = motion::ease_out(e / 0.8);
        let size = 120.0 + 40.0 * motion::ease_out(e / 1.0);
        let c = screen.center() - vec2(0.0, 24.0);
        let ui = egui::Ui::new(ctx.clone(), egui::Id::unique("boot-ui"), egui::UiBuilder::new().layer_id(p.layer_id()).max_rect(screen));
        let mut ui = ui;
        ui.set_opacity(fade);
        paint_reactor(&ui, Rect::from_center_size(c, vec2(size, size)), acc, phase * 3.0, 1.0 - drawn * 0.6, drawn);
        let name_k = motion::ease_out(((e - 0.3) / 0.5).max(0.0));
        ui.painter().text(
            c + vec2(0.0, size / 2.0 + 34.0),
            egui::Align2::CENTER_CENTER,
            "J A R V I S",
            ui_kit::display(26.0),
            theme::alpha(theme::BRIGHT, name_k * fade),
        );
        let _ = &mut ui;
    }

    /// The orb: a click starts a new, clean conversation (or ends the voice one that is on).
    fn talk(&mut self) {
        if self.voice.with(|v| v.on) {
            self.voice.toggle();
        } else {
            self.chat_ui.selected = Some(self.chats.create(None, None, None));
            self.view = View::Jarvis;
        }
    }

    /// A page, in the middle over the orb screen: the same kind of card as the ones that come to the front on the
    /// home. Esc, "Fechar" or a click outside send it back.
    fn stage(&mut self, ctx: &egui::Context, acc: theme::Accent, now: f64) {
        let screen = ctx.content_rect();
        let w = (screen.width() * 0.80).clamp(480.0, 1180.0).min(screen.width() - 24.0);
        let h = (screen.height() * 0.88).min(screen.height() - 24.0);
        let frame = Frame::new()
            .fill(Color32::from_rgba_unmultiplied(10, 9, 6, 246))
            .stroke(Stroke::new(1.0, theme::alpha(acc.main, 0.55)))
            .corner_radius(CornerRadius::same(theme::R))
            .inner_margin(Margin::symmetric(24, 16));
        let modal = egui::Modal::new(egui::Id::unique("stage")).backdrop_color(Color32::from_black_alpha(150)).frame(frame).show(ctx, |ui| {
            ui.set_width(w - 48.0);
            ui.set_height(h - 32.0);
            let k = motion::ease_out(((now - self.view_at) as f32 / 0.26).min(1.0));
            if k < 1.0 {
                ui.set_opacity(0.15 + 0.85 * k);
                ui.ctx().request_repaint();
            }
            // Corner brackets, as on every card.
            let r = ui.max_rect().expand2(vec2(23.0, 15.0));
            let p = ui.ctx().layer_painter(ui.layer_id());
            let s = Stroke::new(1.5, theme::alpha(acc.light, 0.7));
            for (c, dx, dy) in [(r.left_top(), 1.0, 1.0), (r.right_top(), -1.0, 1.0), (r.left_bottom(), 1.0, -1.0), (r.right_bottom(), -1.0, -1.0)] {
                p.line_segment([c, c + vec2(16.0 * dx, 0.0)], s);
                p.line_segment([c, c + vec2(0.0, 16.0 * dy)], s);
            }
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui_kit::button(ui, "Fechar  ✕", false, acc).on_hover_text("Volta ao orbe (Esc)").clicked() {
                            self.view = View::Briefing;
                        }
                        if ui_kit::button(ui, "Abrir em janela", false, acc).on_hover_text("Tira esta página do orbe para uma janela só dela").clicked() {
                            if !self.popped.contains(&self.view) {
                                self.popped.push(self.view);
                            }
                            self.view = View::Briefing;
                        }
                    });
                });
                self.content(ui, acc);
            });
        });
        if modal.should_close() {
            self.view = View::Briefing;
        }
    }

    /// (count, alert dot) for a card on the home, the numbers the menu used to carry.
    fn nav_meta(&mut self, view: View) -> (Option<usize>, bool) {
        let dev = crate::profile::dev();
        self.board.with(|b| {
            let d = b.data.as_ref().filter(|_| dev);
            let count = d.and_then(|d| match view {
                View::Work => Some(d.now.iter().filter(|i| i.owner.is_some()).count() + d.mine_refined.len()).filter(|n| *n > 0),
                _ => None,
            });
            let count = count.or(match view {
                View::Tasks => Some(self.tasks_ui.open_count()).filter(|n| *n > 0),
                View::Prs => self.prs.with(|p| p.data.as_ref().map(|x| x.active.len())),
                View::Chat => Some(self.chats.with(|cs| cs.iter().filter(|c| c.busy).count())).filter(|n| *n > 0),
                _ => None,
            });
            let pr_alert = view == View::Prs && self.prs.with(|p| p.data.as_ref().is_some_and(|x| x.active.iter().any(|pr| !pr.open_threads.is_empty())));
            let alert = d.is_some_and(|d| match view {
                View::Work => d.now.iter().any(|i| i.back.is_some()) || d.tasks.iter().any(|t| !views::task_flags(t).is_empty()),
                _ => false,
            });
            (count, alert || pr_alert)
        })
    }

    /// The cards of the first level, in order, each with where it leads. Their lines are live: what is left to do,
    /// the PRs to review or fix, the next meeting, what is playing.
    fn home_items(&mut self) -> Vec<(Target, hud::NavCard)> {
        let card = |tag: &str, title: &str, detail: String, (badge, alert): (Option<usize>, bool)| hud::NavCard { tag: tag.to_owned(), title: title.to_owned(), detail, badge, alert };
        let dev = crate::profile::dev();
        let work_line = self.board.with(|b| {
            b.data.as_ref().filter(|_| dev).map(|d| {
                let mine = d.now.iter().filter(|i| i.owner.is_some()).count();
                let back = d.now.iter().filter(|i| i.back.is_some()).count();
                let mut s = format!("{mine} em curso");
                if back > 0 {
                    s += &format!(" · {back} voltaram do QA");
                }
                if !d.review.is_empty() {
                    s += &format!(" · {} em revisão", d.review.len());
                }
                s
            })
        });
        let (to_review, to_fix) = self.prs.with(|p| p.data.as_ref().map(|x| (x.to_review.len(), x.active.iter().filter(|pr| !pr.open_threads.is_empty()).count())).unwrap_or((0, 0)));
        let prs_loaded = self.prs.with(|p| p.data.is_some());
        let next_meeting = {
            let now = chrono::Local::now();
            agenda::today_all(&self.agenda).into_iter().find(|e| !e.all_day && e.start_at().is_some_and(|s| s >= now)).map(|e| format!("{} · {}", e.start_at().map(|s| s.format("%H:%M").to_string()).unwrap_or_default(), e.subject))
        };
        let mut v: Vec<(Target, hud::NavCard)> = Vec::new();
        if let Some(w) = crate::assist::cached_forecast() {
            let mut d = format!("{} · {}", w.place, w.desc);
            if let (Some(max), Some(min)) = (w.max, w.min) {
                d += &format!(" · máx {max}° mín {min}°");
            }
            if let Some(r) = w.rain.filter(|r| *r >= 20) {
                d += &format!(" · chuva {r} %");
            }
            v.push((Target::Weather, card("CLIMA", &w.now.map(|n| format!("{n}°")).unwrap_or_else(|| "—".into()), d, (None, false))));
        }
        v.push((Target::Go(View::Jarvis), card("VOZ E TEXTO", "Falar com o Jarvis", "Pergunta, pede tarefas e e-mails em rascunho.".into(), (None, false))));
        for (view, label) in NAV.into_iter().filter(|(v, _)| shown(*v)) {
            let (tag, detail) = match view {
                View::Today => ("RESUMO", "Ouve o dia: o tempo, música, tarefas e reuniões.".to_owned()),
                View::Work => ("BOARD", work_line.clone().unwrap_or_else(|| "Refined, a fazer, para pegar, revisão e horas.".into())),
                View::Tasks => ("LISTA", "As tuas tarefas e o que vem do Notion.".to_owned()),
                View::Prs if prs_loaded => ("CÓDIGO", format!("{to_review} por rever · {to_fix} a corrigir")),
                View::Prs => ("CÓDIGO", "Os teus pull requests e os que te pedem revisão.".to_owned()),
                View::Chat => ("CONVERSAS", "A análise de cada item, por escrito ou por voz.".to_owned()),
                View::Process => ("RH", "Fases, critérios e modelos do teu processo.".to_owned()),
                View::Translate => ("REUNIÕES", "Falas em português, a reunião ouve noutra língua.".to_owned()),
                View::Cleanup => ("MANUTENÇÃO", "Worktrees e anexos que já não fazem falta.".to_owned()),
                _ => ("", String::new()),
            };
            let mut meta = self.nav_meta(view);
            if view == View::Prs {
                meta = (Some(to_review + to_fix).filter(|n| *n > 0), to_fix > 0);
            }
            let target = if view == View::Today { Target::Briefing } else if has_children(view) { Target::Section(view) } else { Target::Go(view) };
            v.push((target, card(tag, label, detail, meta)));
            if view == View::Today {
                v.push((Target::Go(View::Today), card("PÁGINA", "Hoje · página", "O trabalho, o que está livre e a agenda do dia.".into(), (None, false))));
            }
            if view == View::Tasks && shown(View::Agenda) {
                v.push((Target::Go(View::Agenda), card("AGENDA", "Agenda", next_meeting.clone().map(|m| format!("A seguir: {m}")).unwrap_or_else(|| "A tua semana do Outlook, como no Teams.".into()), (None, false))));
            }
        }
        for (i, t) in crate::profile::pack_tabs().into_iter().enumerate() {
            v.push((Target::Go(View::Pack(i)), card("EQUIPA", &t.title, t.about.clone(), (None, false))));
        }
        v.push((Target::Notifications, card("AVISOS", "Notificações", "Novidades do board, dos PRs e das reuniões.".into(), (Some(notify::unread()).filter(|n| *n > 0), false))));
        v.push((Target::Go(View::Settings), card("SISTEMA", "Definições", "Cor, tamanho, avisos, voz e o teu perfil.".into(), (None, false))));
        v
    }

    /// The cards a card opens, with real lines (the first item of each list); the last one opens the full page.
    fn section_children(&mut self, view: View) -> Vec<(Target, hud::NavCard)> {
        let card = |tag: &str, title: &str, detail: String, badge: Option<usize>, alert: bool| hud::NavCard { tag: tag.to_owned(), title: title.to_owned(), detail, badge, alert };
        let first = |it: Option<&crate::azdo::Item>, empty: &str| it.map(|i| format!("#{} {}", i.id, i.title)).unwrap_or_else(|| empty.to_owned());
        let mut v: Vec<(Target, hud::NavCard)> = Vec::new();
        match view {
            View::Work | View::Today => {
                self.board.with(|b| {
                    if let Some(d) = b.data.as_ref() {
                        let mine: Vec<_> = d.now.iter().filter(|i| i.owner.is_some()).collect();
                        let back: Vec<_> = d.now.iter().filter(|i| i.back.is_some()).collect();
                        v.push((Target::Go(view), card("A FAZER", "Em curso", first(mine.first().copied(), "Nada em curso."), Some(mine.len()).filter(|n| *n > 0), false)));
                        v.push((Target::Go(view), card("QA", "Voltaram do QA", first(back.first().copied(), "Nada devolvido."), Some(back.len()).filter(|n| *n > 0), !back.is_empty())));
                        v.push((Target::Go(view), card("REVISÃO", "Em revisão e QA", first(d.review.first(), "Nada em revisão."), Some(d.review.len()).filter(|n| *n > 0), false)));
                        v.push((Target::Go(view), card("REFINED", "Refined meus", first(d.mine_refined.first(), "Nada atribuído."), Some(d.mine_refined.len()).filter(|n| *n > 0), false)));
                    }
                });
                if view == View::Today && shown(View::Prs) {
                    let (r, f) = self.prs.with(|p| p.data.as_ref().map(|x| (x.to_review.len(), x.active.iter().filter(|pr| !pr.open_threads.is_empty()).count())).unwrap_or((0, 0)));
                    v.push((Target::Section(View::Prs), card("CÓDIGO", "PRs", format!("{r} por rever · {f} a corrigir"), Some(r + f).filter(|n| *n > 0), f > 0)));
                }
                if view == View::Today {
                    v.push((Target::Go(View::Agenda), card("AGENDA", "Agenda de hoje", format!("{} compromissos", agenda::today_all(&self.agenda).len()), None, false)));
                }
            }
            View::Prs => {
                let data = self.prs.with(|p| p.data.clone()).unwrap_or_default();
                let line = |p: Option<&crate::prs::Pr>, empty: &str| p.map(|p| format!("!{} {}", p.id, p.title)).unwrap_or_else(|| empty.to_owned());
                let fix: Vec<_> = data.active.iter().filter(|p| !p.open_threads.is_empty()).collect();
                v.push((Target::Go(View::Prs), card("REVER", "Por rever", line(data.to_review.first(), "Nada para rever."), Some(data.to_review.len()).filter(|n| *n > 0), false)));
                v.push((Target::Go(View::Prs), card("CORRIGIR", "A corrigir", line(fix.first().copied(), "Sem comentários abertos."), Some(fix.len()).filter(|n| *n > 0), !fix.is_empty())));
                v.push((Target::Go(View::Prs), card("OS MEUS", "Os meus abertos", line(data.active.first(), "Nenhum aberto."), Some(data.active.len()).filter(|n| *n > 0), false)));
            }
            View::Tasks => {
                let n = self.tasks_ui.open_count();
                v.push((Target::Go(View::Tasks), card("LISTA", "Abertas", format!("{n} por fazer"), Some(n).filter(|n| *n > 0), false)));
            }
            View::Chat => {
                let busy = self.chats.with(|cs| cs.iter().filter(|c| c.busy).count());
                v.push((Target::Go(View::Chat), card("CONVERSAS", "A trabalhar", format!("{busy} em curso"), Some(busy).filter(|n| *n > 0), false)));
            }
            _ => {}
        }
        let (title, _) = NAV.iter().find(|(x, _)| *x == view).copied().unwrap_or((view, "Abrir"));
        let _ = title;
        let label = NAV.iter().find(|(x, _)| *x == view).map(|(_, l)| *l).unwrap_or("Abrir");
        v.push((Target::Go(view), card("PÁGINA", &format!("Abrir {label}"), "Tudo num só ecrã, com os detalhes e as ações.".into(), None, false)));
        v
    }

    /// "Hoje": Jarvis says the weather, suggests music and sums up the tasks and the meetings of the day, while the
    /// cards arrive one by one. Clicking again (or Esc) stops it.
    fn start_briefing(&mut self, ctx: &egui::Context) {
        use chrono::Timelike;
        use std::sync::{atomic::{AtomicBool, AtomicUsize, Ordering}, Arc};
        if let Some(b) = self.brief.take() {
            b.stop.store(true, Ordering::SeqCst);
            return;
        }
        if self.voice.with(|v| v.on) {
            return;
        }
        let short = |s: &str| -> String {
            let s = s.trim();
            if s.chars().count() > 70 { format!("{}…", s.chars().take(70).collect::<String>().trim_end()) } else { s.to_owned() }
        };
        let list = |v: &[String]| -> String {
            match v.len() {
                0 => String::new(),
                1 => v[0].clone(),
                n => format!("{} e {}", v[..n - 1].join(", "), v[n - 1]),
            }
        };
        let first = crate::profile::name().split_whitespace().next().unwrap_or("").to_owned();
        let hello = match chrono::Local::now().hour() {
            6..=12 => "Bom dia",
            13..=19 => "Boa tarde",
            _ => "Boa noite",
        };
        let mut steps: Vec<(Option<LiveKind>, String)> = Vec::new();
        // The weather.
        let greet = if first.is_empty() { format!("{hello}.") } else { format!("{hello}, {first}.") };
        steps.push((
            Some(LiveKind::Weather),
            match crate::assist::cached_forecast() {
                Some(w) => {
                    let mut t = format!("{greet} Em {} estão {} graus, {}.", w.place, w.now.map(|n| n.to_string()).unwrap_or_else(|| "—".into()), w.desc);
                    if let (Some(max), Some(min)) = (w.max, w.min) {
                        t += &format!(" A máxima é de {max} e a mínima de {min}.");
                    }
                    if let Some(r) = w.rain.filter(|r| *r >= 40) {
                        t += &format!(" Há {r} por cento de probabilidade de chuva, leva guarda-chuva.");
                    }
                    t
                }
                None => format!("{greet} Ainda não consegui ver o tempo lá fora."),
            },
        ));
        // Music.
        let np = self.music.now();
        let favs: Vec<String> = crate::music::favorites().into_iter().map(|(n, _)| n).take(2).collect();
        steps.push((
            Some(LiveKind::Music),
            if !np.app.is_empty() && np.playing {
                format!("Estás a ouvir {}{}. Boa companhia para o dia.", np.title, if np.artist.is_empty() { String::new() } else { format!(", de {}", np.artist) })
            } else if !favs.is_empty() {
                format!("Para acompanhar o dia, sugiro música: {}. Tens à mão nos teus favoritos, é só carregar.", list(&favs.iter().map(|n| format!("a lista {n}")).collect::<Vec<_>>()))
            } else {
                "Para acompanhar o dia, podes abrir o Spotify ou o Apple Music aqui no cartão.".to_owned()
            },
        ));
        // What there is to do.
        let dev = crate::profile::dev();
        let (titles, back, review): (Vec<String>, usize, usize) = if dev {
            self.board
                .with(|b| {
                    b.data.as_ref().map(|d| {
                        let mine: Vec<String> = d.now.iter().filter(|i| i.owner.is_some()).map(|i| format!("o {}, {}", i.id, short(&i.title))).collect();
                        (mine, d.now.iter().filter(|i| i.back.is_some()).count(), d.review.len())
                    })
                })
                .unwrap_or_default()
        } else {
            (self.tasks_ui.open_titles(9).iter().map(|t| short(t)).collect(), 0, 0)
        };
        steps.push((
            Some(LiveKind::Tasks),
            if titles.is_empty() {
                if dev && self.board.with(|b| b.data.is_none()) { "As tarefas ainda estão a carregar; já as vês aqui no cartão.".to_owned() } else { "Não tens tarefas em curso neste momento.".to_owned() }
            } else {
                let mut t = format!("Tens {} {} em aberto. As primeiras: {}.", titles.len(), if titles.len() == 1 { "tarefa" } else { "tarefas" }, list(&titles.iter().take(3).cloned().collect::<Vec<_>>()));
                if back > 0 {
                    t += &format!(" {back} voltaram do QA, merecem atenção.");
                }
                if review > 0 {
                    t += &format!(" E {review} estão em revisão.");
                }
                t
            },
        ));
        if shown(View::Prs) {
            let (r, f) = self.prs.with(|p| p.data.as_ref().map(|x| (x.to_review.len(), x.active.iter().filter(|pr| !pr.open_threads.is_empty()).count())).unwrap_or((0, 0)));
            if r + f > 0 {
                steps.push((Some(LiveKind::Prs), format!("Nos pull requests, tens {r} por rever e {f} a corrigir.")));
            }
        }
        // The meetings.
        let ev = agenda::today_all(&self.agenda);
        steps.push((
            Some(LiveKind::Agenda),
            if ev.is_empty() {
                "Hoje não tens reuniões. O dia é todo teu.".to_owned()
            } else {
                let parts: Vec<String> = ev.iter().take(3).map(|e| if e.all_day { short(&e.subject) } else { format!("às {}, {}", e.start_at().map(|s| s.format("%H:%M").to_string()).unwrap_or_default(), short(&e.subject)) }).collect();
                format!("Hoje tens {} {}: {}.", ev.len(), if ev.len() == 1 { "reunião" } else { "reuniões" }, list(&parts))
            },
        ));
        steps.push((None, "Este é o resumo do dia. Diz-me por onde queres começar.".to_owned()));
        let idx = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let (texts, idx2, stop2, ctx2) = (steps.iter().map(|s| s.1.clone()).collect::<Vec<_>>(), idx.clone(), stop.clone(), ctx.clone());
        let wait = move |ms: u64, stop: &AtomicBool| {
            let mut e = 0;
            while e < ms && !stop.load(Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(50));
                e += 50;
            }
        };
        std::thread::spawn(move || {
            for (i, t) in texts.iter().enumerate() {
                if stop2.load(Ordering::SeqCst) {
                    return;
                }
                idx2.store(i, Ordering::SeqCst);
                ctx2.request_repaint();
                // Without a voice (Piper missing) the captions still run, at reading pace.
                if std::env::var_os("JARVIS_SHOT_BRIEF").is_some() || crate::voice::speak_text(t, &stop2).is_err() {
                    wait(t.chars().count() as u64 * 55 + 800, &stop2);
                }
                wait(450, &stop2);
            }
            idx2.store(texts.len(), Ordering::SeqCst);
            ctx2.request_repaint();
        });
        let n = steps.len();
        self.brief = Some(Brief { steps, idx, stop, seen: vec![None; n] });
        self.front = None;
        self.section = None;
        self.more = false;
    }

    /// The few controls that float over the orb screen (it has no bar, as in the video): update, sprint, refresh,
    /// notifications, settings and full screen.
    fn home_overlay(&mut self, ctx: &egui::Context, acc: theme::Accent) {
        let dev = crate::profile::dev();
        let board = self.board.clone();
        egui::Area::new(egui::Id::unique("home-overlay")).anchor(egui::Align2::RIGHT_TOP, vec2(-16.0, 12.0)).order(egui::Order::Foreground).show(ctx, |ui| {
            ui.horizontal(|ui| {
                update_box(ui, acc);
                if dev {
                    board.with(|b| {
                        if let Some(d) = b.data.as_ref() {
                            let left = ui_kit::parse(&d.sprint.finish).map(|f| (f.date_naive() - chrono::Local::now().date_naive()).num_days().max(0)).unwrap_or(0);
                            ui.label(RichText::new(format!("{} · {left} d", d.sprint.name)).monospace().size(12.0).color(acc.light));
                        }
                        if ui_kit::button(ui, if b.loading { "A atualizar…" } else { "Atualizar" }, false, acc).clicked() {
                            board.refresh();
                        }
                    });
                }
                let unread = notify::unread();
                if ui_kit::button(ui, &if unread > 0 { format!("Notificações · {unread}") } else { "Notificações".to_owned() }, false, acc).clicked() {
                    self.notif_open = true;
                    self.notif_focus = true;
                }
                if ui_kit::button(ui, "Definições", false, acc).clicked() {
                    self.view = View::Settings;
                }
                let full = ui.ctx().input(|i| i.viewport().fullscreen.unwrap_or(false));
                if fullscreen_button(ui, full, acc).on_hover_text(if full { "Sair do ecrã inteiro (F11 ou Esc)" } else { "Ecrã inteiro (F11)" }).clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
                }
            });
        });
    }

    /// The orb screen. Every level keeps the same layout (big orb, side panels, greeting) and only the row of cards
    /// changes: the main ones (weather, tasks, PRs, agenda, music…) with "Ver mais" at the end; a card with cards of
    /// its own, or "Ver mais", swaps the row for those and puts "Voltar" first.
    fn home_screen(&mut self, ui: &mut Ui, acc: theme::Accent) {
        use chrono::{Datelike, Timelike};
        self.home_overlay(&ui.ctx().clone(), acc);
        // Dev aid for screenshots: starts the briefing by itself (silent).
        if self.brief.is_none() && std::env::var_os("JARVIS_SHOT_BRIEF").is_some() && !self.shot_brief {
            self.shot_brief = true;
            self.start_briefing(&ui.ctx().clone());
        }
        let now = motion::now(ui.ctx());
        let clone = |c: &hud::NavCard| hud::NavCard { tag: c.tag.clone(), title: c.title.clone(), detail: c.detail.clone(), badge: c.badge, alert: c.alert };
        // The main cards, in this order and at most six; everything else waits behind "Ver mais".
        let rank = |t: &Target| match t {
            Target::Weather => Some(0),
            Target::Section(View::Work) | Target::Go(View::Work) => Some(1),
            Target::Section(View::Prs) | Target::Go(View::Prs) => Some(2),
            Target::Go(View::Agenda) => Some(3),
            Target::Briefing => Some(5),
            Target::Section(View::Tasks) | Target::Go(View::Tasks) => Some(6),
            _ => None,
        };
        let all = self.home_items();
        let mut main: Vec<(usize, Target, hud::NavCard)> = Vec::new();
        let mut rest: Vec<(Target, hud::NavCard)> = Vec::new();
        for (t, c) in all {
            match rank(&t) {
                Some(r) => main.push((r, t, c)),
                None => rest.push((t, c)),
            }
        }
        main.sort_by_key(|m| m.0);
        for (_, t, c) in main.split_off(main.len().min(6)) {
            rest.push((t, c));
        }
        let more_card = hud::NavCard { tag: "MAIS".into(), title: "Ver mais".into(), detail: "Chat, tradução, limpeza, equipa, avisos e definições.".into(), badge: Some(rest.len()).filter(|n| *n > 0), alert: false };
        let mut roots: Vec<(Target, hud::NavCard)> = main.into_iter().map(|(_, t, c)| (t, c)).collect();
        if !rest.is_empty() {
            roots.push((Target::More, more_card));
        }
        let back = (Target::Back, hud::NavCard { tag: "VOLTAR".into(), title: "‹  Voltar".into(), detail: "Aos cards anteriores (Esc).".into(), badge: None, alert: false });
        let (mut targets, mut cards): (Vec<Target>, Vec<hud::NavCard>) = match (self.section, self.more) {
            (Some(v), _) => self.section_children(v).into_iter().unzip(),
            (None, true) => rest.iter().map(|(t, c)| (*t, clone(c))).unzip(),
            _ => roots.iter().map(|(t, c)| (*t, clone(c))).unzip(),
        };
        if self.section.is_some() || self.more {
            targets.insert(0, back.0);
            cards.insert(0, back.1);
        }
        let working = self.energy > 0.3;
        let speaking = self.voice.with(|v| v.on && v.phase == "speaking");
        let label_of = |v: View| NAV.iter().find(|(x, _)| *x == v).map(|(_, l)| *l).unwrap_or("");
        let first = crate::profile::name().split_whitespace().next().unwrap_or("").to_owned();
        let status = match (self.section, self.more) {
            (Some(v), _) => label_of(v).to_uppercase(),
            (None, true) => "MAIS".to_owned(),
            _ => (if speaking { "FALANDO" } else if working { "A TRABALHAR" } else { "EM ESPERA" }).to_owned(),
        };
        let local = chrono::Local::now();
        let hello = match local.hour() {
            6..=12 => "Bom dia",
            13..=19 => "Boa tarde",
            _ => "Boa noite",
        };
        let greeting = if first.is_empty() { format!("{hello}.") } else { format!("{hello}, {first}.") };
        const DAYS: [&str; 7] = ["segunda-feira", "terça-feira", "quarta-feira", "quinta-feira", "sexta-feira", "sábado", "domingo"];
        const MONTHS: [&str; 12] = ["janeiro", "fevereiro", "março", "abril", "maio", "junho", "julho", "agosto", "setembro", "outubro", "novembro", "dezembro"];
        let sub = format!("{}, {} de {} · {}", DAYS[local.weekday().num_days_from_monday() as usize], local.day(), MONTHS[local.month0() as usize], local.format("%H:%M"));
        // The live cards around the orb: what is left to do, the PRs, what is playing, today's meetings.
        let dev = crate::profile::dev();
        let mut live: Vec<hud::LiveCard> = Vec::new();
        let mut kinds: Vec<LiveKind> = Vec::new();
        let mut task_ids: Vec<i64> = Vec::new();
        // (PR key, true when it is one to fix) for each line of the PRs card.
        let mut pr_lines: Vec<(String, bool)> = Vec::new();
        let lc = |tag: &str, title: &str, lines: Vec<(String, bool)>, badge: Option<usize>, buttons: Vec<String>| hud::LiveCard { tag: tag.to_owned(), title: title.to_owned(), lines, badge, buttons, clickable: !matches!(tag, "MÚSICA" | "CLIMA"), at: None };
        {
            let (lines, badge, ids) = if dev {
                self.board.with(|b| {
                    b.data.as_ref().map(|d| {
                        let mine: Vec<&azdo::Item> = d.now.iter().filter(|i| i.owner.is_some()).collect();
                        (mine.iter().map(|i| (format!("#{} {}", i.id, i.title), i.back.is_some())).collect::<Vec<_>>(), mine.len(), mine.iter().map(|i| i.id).collect::<Vec<_>>())
                    })
                })
                .unwrap_or_default()
            } else {
                let t = self.tasks_ui.open_titles(9);
                let n = t.len();
                (t.into_iter().map(|x| (x, false)).collect(), n, Vec::new())
            };
            task_ids = ids;
            live.push(lc("TAREFAS", "As minhas tarefas", lines, Some(badge).filter(|n| *n > 0), vec!["Abrir tarefas".into(), "Janela".into()]));
            kinds.push(LiveKind::Tasks);
        }
        let music = self.music.now();
        let favs = crate::music::favorites();
        {
            let mut buttons: Vec<String> = if music.title.is_empty() { vec!["Spotify".into(), "Apple Music".into()] } else { vec!["⏮".into(), (if music.playing { "⏸  Pausar" } else { "▶  Tocar" }).into(), "⏭".into()] };
            buttons.extend(favs.iter().take(2).map(|(n, _)| format!("♪ {n}")));
            let lines = if music.title.is_empty() {
                vec![("Nada a tocar neste momento.".to_owned(), false), ("Abre o Spotify ou o Apple Music.".to_owned(), false)]
            } else {
                let pos = format!("{}{} / {}", if music.app.is_empty() { String::new() } else { format!("{} · ", music.app) }, crate::music::clock(music.position_now()), crate::music::clock(music.duration));
                vec![(music.title.clone(), false), (music.artist.clone(), false), (pos, false)]
            };
            live.push(lc("MÚSICA", if music.title.is_empty() { "Música" } else if music.playing { "A tocar" } else { "Em pausa" }, lines, None, buttons));
            kinds.push(LiveKind::Music);
        }
        if shown(View::Prs) {
            let data = self.prs.with(|p| p.data.clone()).unwrap_or_default();
            let mut lines: Vec<(String, bool)> = data.active.iter().filter(|p| !p.open_threads.is_empty()).map(|p| (format!("Corrigir · !{} {}", p.id, p.title), true)).collect();
            pr_lines.extend(data.active.iter().filter(|p| !p.open_threads.is_empty()).map(|p| (p.key.clone(), true)));
            lines.extend(data.to_review.iter().map(|p| (format!("Rever · !{} {}", p.id, p.title), false)));
            pr_lines.extend(data.to_review.iter().map(|p| (p.key.clone(), false)));
            let n = lines.len();
            live.push(lc("PRS", "PRs abertos", lines, Some(n).filter(|n| *n > 0), vec!["Abrir PRs".into(), "Janela".into()]));
            kinds.push(LiveKind::Prs);
        }
        let recent: Vec<(String, String)> = self.chats.with(|cs| {
            let mut v: Vec<&chat::Chat> = cs.iter().collect();
            v.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
            v.into_iter().take(9).map(|c| (c.id.clone(), c.title.clone())).collect()
        });
        {
            let n = recent.len();
            let lines: Vec<(String, bool)> = recent.iter().map(|(_, t)| (t.clone(), false)).collect();
            live.push(lc("CONVERSAS", "Conversas recentes", lines, Some(n).filter(|n| *n > 0), vec!["Nova conversa".into(), "Janela".into()]));
            kinds.push(LiveKind::Chats);
        }
        {
            let s = self.sysmon.snapshot();
            let gb = |b: u64| b as f64 / 1_073_741_824.0;
            let lines = vec![
                (format!("CPU  {:.0} %", s.cpu), s.cpu > 85.0),
                (format!("Memória  {:.1} / {:.1} GB", gb(s.mem_used), gb(s.mem_total)), false),
                (format!("Disco livre  {:.0} / {:.0} GB", gb(s.disk_free), gb(s.disk_total)), false),
            ];
            let mut c = lc("SISTEMA", "Este computador", lines, None, Vec::new());
            c.clickable = false;
            live.push(c);
            kinds.push(LiveKind::Sys);
        }
        {
            let lines: Vec<(String, bool)> = match crate::assist::cached_forecast() {
                Some(w) => {
                    let mut v = vec![(format!("Agora {}° · {}", w.now.map(|n| n.to_string()).unwrap_or_else(|| "—".into()), w.desc), false)];
                    if let (Some(max), Some(min)) = (w.max, w.min) {
                        v.push((format!("Máxima {max}° · mínima {min}°"), false));
                    }
                    if let Some(r) = w.rain {
                        v.push((format!("Probabilidade de chuva {r} %"), r >= 60));
                    }
                    v
                }
                None => vec![("Sem previsão por agora.".to_owned(), false)],
            };
            let place = crate::assist::cached_forecast().map(|w| w.place).unwrap_or_else(|| "Tempo".into());
            live.push(lc("CLIMA", &place, lines, None, Vec::new()));
            kinds.push(LiveKind::Weather);
        }
        let notes = notify::entries();
        {
            let unread = notify::unread();
            let lines: Vec<(String, bool)> = notes.iter().take(9).map(|e| (if e.body.is_empty() { e.title.clone() } else { format!("{} · {}", e.title, e.body) }, !e.read)).collect();
            live.push(lc("AVISOS", "Notificações", lines, Some(unread).filter(|n| *n > 0), vec!["Marcar lidas".into(), "Limpar".into(), "Janela".into()]));
            kinds.push(LiveKind::Notices);
        }
        {
            let ev = agenda::today_all(&self.agenda);
            let lines: Vec<(String, bool)> = ev.iter().map(|e| (format!("{} {}", if e.all_day { "Dia todo".to_owned() } else { e.start_at().map(|s| s.format("%H:%M").to_string()).unwrap_or_default() }, e.subject), false)).collect();
            let n = lines.len();
            live.push(lc("AGENDA", "Agenda de hoje", lines, Some(n).filter(|n| *n > 0), vec!["Abrir agenda".into(), "Janela".into()]));
            kinds.push(LiveKind::Agenda);
        }
        // The weather card only exists for the briefing; during it only the cards already announced are there.
        let mut caption: Option<String> = None;
        let mut brief_front: Option<usize> = None;
        let mut order: Vec<usize> = (0..live.len()).filter(|i| kinds[*i] != LiveKind::Weather).collect();
        let mut ats: Vec<Option<f32>> = Vec::new();
        let mut finished = false;
        if let Some(b) = &mut self.brief {
            let i = b.idx.load(std::sync::atomic::Ordering::SeqCst);
            if i >= b.steps.len() {
                finished = true;
            } else {
                for j in 0..=i {
                    b.seen[j].get_or_insert(now);
                }
                caption = Some(b.steps[i].1.clone());
                order.clear();
                for k in [LiveKind::Weather, LiveKind::Music, LiveKind::Tasks, LiveKind::Prs, LiveKind::Agenda] {
                    let Some(step) = b.steps.iter().position(|s| s.0 == Some(k)).filter(|s| *s <= i) else { continue };
                    let Some(pos) = kinds.iter().position(|x| *x == k) else { continue };
                    order.push(pos);
                    ats.push(b.seen[step].map(|t| (now - t) as f32));
                    if b.steps[i].0 == Some(k) {
                        brief_front = Some(order.len() - 1);
                    }
                }
                ui.ctx().request_repaint();
            }
        }
        if finished {
            self.brief = None;
        }
        let in_brief = caption.is_some();
        let mut slots: Vec<Option<hud::LiveCard>> = live.into_iter().map(Some).collect();
        let (mut live, mut kinds2): (Vec<hud::LiveCard>, Vec<LiveKind>) = (Vec::new(), Vec::new());
        for (n, pos) in order.iter().enumerate() {
            if let Some(mut c) = slots[*pos].take() {
                if in_brief {
                    c.at = ats.get(n).copied().flatten();
                }
                live.push(c);
                kinds2.push(kinds[*pos]);
            }
        }
        let kinds = kinds2;
        let status = if in_brief { "FALANDO".to_owned() } else { status };
        let shown_front = if in_brief { brief_front } else { self.front };
        let since = (now - self.section_at) as f32;
        let out = hud::row_home(ui, acc, self.reactor_phase, since, self.energy, &status, &greeting, &sub, &cards, &live, shown_front, &self.sysmon.snapshot(), caption.as_deref());
        if let Some(f) = out.front.filter(|_| !in_brief) {
            self.front = f;
        }
        // A line of a card at the front: a task goes to "Começar", a PR to review opens its review, the rest open the page.
        if let Some((i, li)) = out.line {
            match kinds[i] {
                LiveKind::Tasks => match task_ids.get(li) {
                    Some(id) if dev => self.start_item(*id),
                    _ => self.view = View::Tasks,
                },
                LiveKind::Prs => match pr_lines.get(li) {
                    Some((key, false)) => self.review_pr(key),
                    _ => self.view = View::Prs,
                },
                LiveKind::Agenda => self.view = View::Agenda,
                LiveKind::Music | LiveKind::Sys | LiveKind::Weather => {}
                LiveKind::Chats => {
                    if let Some((id, _)) = recent.get(li) {
                        self.chat_ui.selected = Some(id.clone());
                        self.view = View::Jarvis;
                    }
                }
                LiveKind::Notices => {
                    if let Some(e) = notes.get(li) {
                        notify::mark_read(e.id);
                        post(notify::event_of(&e.target));
                    }
                }
            }
        }
        if let Some((i, b)) = out.button {
            match kinds[i] {
                LiveKind::Tasks => {
                    let v = if dev { View::Work } else { View::Tasks };
                    if b == 0 {
                        self.view = v;
                    } else if !self.popped.contains(&v) {
                        self.popped.push(v);
                    }
                }
                LiveKind::Prs => {
                    if b == 0 {
                        self.view = View::Prs;
                    } else if !self.popped.contains(&View::Prs) {
                        self.popped.push(View::Prs);
                    }
                }
                LiveKind::Agenda => {
                    if b == 0 {
                        self.view = View::Agenda;
                    } else if !self.popped.contains(&View::Agenda) {
                        self.popped.push(View::Agenda);
                    }
                }
                LiveKind::Sys | LiveKind::Weather => {}
                LiveKind::Chats => {
                    if b == 0 {
                        self.chat_ui.selected = Some(self.chats.create(None, None, None));
                        self.view = View::Jarvis;
                    } else if !self.popped.contains(&View::Jarvis) {
                        self.popped.push(View::Jarvis);
                    }
                }
                LiveKind::Notices => match b {
                    0 => notify::mark_all_read(),
                    1 => notify::clear(),
                    _ => {
                        self.notif_open = true;
                        self.notif_focus = true;
                    }
                },
                LiveKind::Music => {
                    let idle = music.title.is_empty();
                    let fixed = if idle { 2 } else { 3 };
                    if b >= fixed {
                        if let Some((_, link)) = favs.get(b - fixed) {
                            crate::brain::open(link);
                        }
                    } else if idle {
                        crate::music::open_app(if b == 0 { "spotify" } else { "apple" });
                    } else {
                        self.music.send(match b {
                            0 => crate::music::Cmd::Previous,
                            1 => crate::music::Cmd::Toggle,
                            _ => crate::music::Cmd::Next,
                        });
                    }
                }
            }
        }
        if out.talk {
            self.talk();
        }
        if let Some(i) = out.clicked {
            match targets[i] {
                Target::Back => {
                    if self.section.is_some() {
                        self.section = None;
                    } else {
                        self.more = false;
                    }
                    self.section_at = now;
                }
                Target::More => {
                    self.more = true;
                    self.section = None;
                    self.section_at = now;
                }
                Target::Section(v) => {
                    self.section = Some(v);
                    self.section_at = now;
                }
                Target::Go(v) => self.view = v,
                Target::Weather => {}
                Target::Briefing => self.start_briefing(&ui.ctx().clone()),
                Target::Notifications => {
                    self.notif_open = true;
                    self.notif_focus = true;
                }
            }
        }
    }

    fn content(&mut self, ui: &mut Ui, acc: theme::Accent) {
        if self.view == View::Briefing {
            self.home_screen(ui, acc);
            return;
        }
        let (title, sub) = match self.view {
            View::Today | View::Briefing => ("Hoje", ""),
            View::Agenda => ("Agenda", "A tua semana do Outlook, como no Teams. Clica numa reunião para os detalhes e para entrar no Teams."),
            View::Tasks => ("Pessoais", "A tua lista pessoal e o que vem do Notion."),
            View::Work => ("Tarefas", "O board numa página: o que tens em Refined, o que estás a fazer, o que está livre para pegar, revisão e QA e as horas do sprint."),
            View::Prs => ("PRs", "Os teus pull requests, os votos e os comentários do review (Corrigir abre uma conversa). Os que te pedem para rever: Rever com o Jarvis lê o diff com as regras da equipa e só publica depois de aprovares."),
            View::Chat if !crate::profile::dev() => ("Chat", "Escreve ou fala com o Jarvis: escreve, resume, analisa e propõe. Nada é enviado nem apagado sem o teu sim."),
            View::Chat => ("Chat", "A análise é feita aqui, por escrito ou por voz. A implementação segue para o Claude Code ou o Antigravity."),
            View::Jarvis => ("Falar com o Jarvis", "Escreve à vontade sobre o que quiseres, ou carrega em Falar para usar a voz: perguntas, ideias, tarefas e emails (em rascunho, para enviares tu)."),
            View::Pack(_) => ("", ""),
            View::Process => ("O meu processo", "Como trabalhas: as fases dos candidatos, o teu Excel, o que elimina um perfil e os teus modelos. O Jarvis lê isto em todas as conversas e muda quando mudares."),
            View::Translate => ("Tradução", "Falas em português e a reunião ouve noutra língua, quase em direto."),
            View::Cleanup => ("Limpeza", "Worktrees dos itens e anexos descarregados. Só limpa o que já não tem trabalho por enviar."),
            View::Settings => ("Definições", "Cor, tamanho, avisos, quem responde e voz. O Notion está em Pessoais; o que é só teu, em O meu Jarvis."),
        };
        let head = if let View::Pack(i) = self.view { crate::profile::pack_tabs().get(i).map(|t| (t.title.clone(), t.about.clone())) } else { None };
        let (title, sub) = head.as_ref().map(|(a, b)| (a.as_str(), b.as_str())).unwrap_or((title, sub));
        if self.view != View::Today {
            ui.label(RichText::new(title).heading().color(theme::BRIGHT));
            ui.label(RichText::new(sub).color(theme::MUTED));
            paint_ticks(ui, acc);
            ui.add_space(16.0);
        }

        if self.view == View::Chat {
            let chats = self.chats.clone();
            let acts = chats.with(|cs| chat_view::page(ui, cs, &mut self.chat_ui, acc));
            let ctx = ui.ctx().clone();
            self.apply(&ctx, acts);
            return;
        }
        // The free conversation, on the whole page ("Começar de novo" in its header starts another).
        if self.view == View::Jarvis {
            let chats = self.chats.clone();
            let id = chats.jarvis_id(false);
            let acts = chats.with(|cs| match cs.iter().find(|c| c.id == id) {
                Some(c) => chat_view::conversation(ui, c, &mut self.chat_ui, acc, false),
                None => Vec::new(),
            });
            let ctx = ui.ctx().clone();
            self.apply(&ctx, acts);
            return;
        }
        let board = self.board.clone();
        let mut go = None;
        let mut pack_do = None;
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            // Every page takes the whole width of the window: on a big screen the columns spread out and on a small one they stack.
            // Dev aid: JARVIS_SHOT_VIEW=notificacoes with JARVIS_SHOT_RS draws the notifications list here, to photograph it.
            if std::env::var("JARVIS_SHOT_RS").is_ok() && std::env::var("JARVIS_SHOT_VIEW").is_ok_and(|v| v == "notificacoes") {
                return notifications_view(ui, acc);
            }
            match self.view {
                View::Agenda => return agenda::view(ui, &self.agenda, &mut self.agenda_ui, acc),
                View::Tasks => return tasks::view(ui, &mut self.tasks_ui, acc),
                View::Prs => return prs::view(ui, &self.prs, acc),
                View::Pack(i) => {
                    let sprint: String = board.with(|b| b.data.as_ref().map(|d| d.sprint.name.chars().filter(char::is_ascii_digit).collect()).unwrap_or_default());
                    if let Some(t) = crate::profile::pack_tabs().get(i) {
                        pack_do = crate::pack_tab::view(ui, t, &mut self.pack_ui, &sprint, acc);
                    }
                    return;
                }
                View::Cleanup => return cleanup::view(ui, &mut self.cleanup_ui, acc),
                View::Process => return settings_view::process_view(ui, acc),
                View::Translate => return crate::translate::view(ui, &self.translator, &mut self.translate_ui, acc),
                View::Settings => {
                    if settings_view::view(ui, acc, self.voice_ready()) {
                        let s = settings::load();
                        self.acc = theme::accent(&s.accent);
                        theme::install_style(ui.ctx(), self.acc);
                        ui.ctx().set_zoom_factor(settings_view::zoom(&s));
                    }
                    return;
                }
                // Without the dev mode, Hoje does not wait for the board.
                View::Today if !crate::profile::dev() => {
                    let extras = self.dashboard_extras();
                    let since = (motion::now(ui.ctx()) - self.view_at) as f32;
                    dashboard::view(ui, None, &extras, acc, &mut go, since);
                    ui.add_space(24.0);
                    return;
                }
                _ => {}
            }
            board.with(|b| {
                if let Some(e) = &b.error {
                    ui_kit::hint(ui, e, true, acc);
                    ui.add_space(10.0);
                }
                let Some(d) = &b.data else {
                    if b.error.is_none() {
                        ui_kit::quiet(ui, "A ler o Azure DevOps…", acc);
                    }
                    return;
                };
                match self.view {
                    View::Today => {
                        let extras = self.dashboard_extras();
                        let since = (motion::now(ui.ctx()) - self.view_at) as f32;
                        dashboard::view(ui, Some(d), &extras, acc, &mut go, since);
                    }
                    View::Work => views::work(ui, d, acc, &mut self.hours_ui, &board),
                    _ => ui_kit::quiet(ui, "Esta secção ainda não existe.", acc),
                }
            });
            ui.add_space(24.0);
        });
        if let Some(v) = go {
            self.view = v;
        }
        match pack_do {
            Some(crate::pack_tab::Do::Open(what)) => brain::open(&what),
            Some(crate::pack_tab::Do::Ask(title, prompt)) => {
                let id = self.chats.create(Some(title), None, None);
                self.chats.send(&id, &prompt, false, chat::engine());
                self.open_window(&id);
            }
            None => {}
        }
    }
}

impl JarvisApp {
    /// Everything the start screen shows besides the board.
    fn dashboard_extras(&mut self) -> dashboard::Extras {
        let prs = self.prs.with(|p| p.data.clone()).unwrap_or_default();
        let busy = self.chats.with(|cs| {
            cs.iter()
                .filter(|c| c.busy)
                .map(|c| {
                    let start = c.messages.iter().rposition(|m| m.role == "user").unwrap_or(0);
                    let steps: usize = c.messages[start..].iter().map(|m| m.tools.len()).sum();
                    let secs = c.messages.get(start).and_then(|m| ui_kit::parse(&m.at)).map(|t| (chrono::Local::now() - t).num_seconds().max(0)).unwrap_or(0);
                    let engine = chat::engine_label(c.engine.as_deref().unwrap_or_else(|| chat::engine_of(&chat::engine().model)));
                    (c.id.clone(), c.title.clone(), engine.to_owned(), secs, steps)
                })
                .collect()
        });
        let mut feed: Vec<(String, String)> = self.chats.with(|cs| {
            cs.iter()
                .flat_map(|c| c.messages.iter().filter(|m| m.role == "inform"))
                .map(|m| {
                    let line = m.text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
                    (m.at.clone(), line.replace("**", "").trim_start_matches("> ").to_owned())
                })
                .collect()
        });
        feed.sort_by(|a, b| b.0.cmp(&a.0));
        feed.truncate(8);
        dashboard::Extras {
            dev: crate::profile::dev(),
            hidden: crate::profile::get().today_hidden,
            meetings: agenda::today_all(&self.agenda),
            todos: tasks::open_list(),
            prs: prs.active.iter().filter(|p| !p.open_threads.is_empty()).map(|p| (p.title.clone(), p.id, p.open_threads.len(), p.url.clone())).collect(),
            prs_open: prs.active.len(),
            busy,
            feed,
            sys: self.sysmon.snapshot(),
            music: self.music.now(),
            favorites: crate::music::favorites(),
            item_chats: self.chats.with(|cs| {
                let mut m = std::collections::HashMap::new();
                for c in cs.iter().filter(|c| !c.handed_off) {
                    if let Some(i) = c.item_id {
                        let talked = c.messages.iter().any(|m| m.role != "inform");
                        let e = m.entry(i).or_insert((false, false));
                        e.0 |= talked;
                        e.1 |= c.busy;
                    }
                }
                m
            }),
        }
    }

    fn voice_ready(&self) -> (bool, bool) {
        let v = settings::vendor_dir();
        let whisper = v.join("models").join("ggml-small.bin").exists()
            && (v.join("whisper").join("Release").join("whisper-cli.exe").exists() || v.join("whisper").join("whisper-cli.exe").exists());
        let piper = v.join("piper").join("piper.exe").exists() && v.join("voices").join("pt_PT-tugao-medium.onnx").exists();
        (whisper, piper)
    }

    /// A reply finished: a toast when Jarvis is not in front (and it was not a spoken turn, which is heard).
    fn turn_ended(&mut self, ctx: &egui::Context, id: &str) {
        self.board.refresh();
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(false));
        if focused || self.voice.with(|v| v.on && v.chat_id.as_deref() == Some(id)) {
            return;
        }
        let Some((title, last, error)) = self.chats.with(|cs| {
            cs.iter().find(|c| c.id == id).map(|c| {
                let m = c.messages.iter().rev().find(|m| m.role == "assistant" || m.role == "error");
                (c.title.clone(), m.map(|m| m.text.clone()).unwrap_or_default(), m.is_some_and(|m| m.role == "error"))
            })
        }) else {
            return;
        };
        let text: String = last.chars().filter(|c| !"#*`|>".contains(*c)).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
        let head = if error { format!("Erro em \"{title}\"") } else { format!("Jarvis respondeu: {title}") };
        notify::alert(&head, if text.is_empty() { "Resposta pronta." } else { &text }, AppEvent::OpenChat(id.to_owned()));
    }

    /// Work that runs every frame, cheaply: news from the board and the PRs, meeting reminders, cleaned items.
    fn background(&mut self, _ctx: &egui::Context) {
        let fetched = self.board.with(|b| b.fetched_at);
        if fetched.is_some() && fetched != self.last_board {
            self.last_board = fetched;
            let news = self.board.with(|b| b.data.as_ref().map(events::board).unwrap_or_default());
            self.apply_news(news);
            let tip = self.board.with(|b| match (&b.data, &b.error) {
                (Some(d), _) => {
                    let back = d.now.iter().filter(|i| i.back.is_some()).count();
                    format!("Jarvis — {} para fazer{}", d.now.len(), if back > 0 { format!(", {back} devolvido{} pelo QA", if back > 1 { "s" } else { "" }) } else { String::new() })
                }
                _ => "Jarvis — sem ligação ao Azure DevOps".to_owned(),
            });
            if let Some(t) = &self._tray {
                let _ = t.set_tooltip(Some(tip));
            }
        }
        let (version, news) = self.prs.with(|p| {
            if p.version == self.last_prs {
                return (p.version, Vec::new());
            }
            let me = self.board.with(|b| b.data.as_ref().map(|d| d.me.name.clone())).unwrap_or_default();
            (p.version, p.data.as_ref().map(|d| events::prs(d, &me)).unwrap_or_default())
        });
        self.last_prs = version;
        self.apply_news(news);
        if self.last_tick.elapsed().as_secs() >= 30 {
            self.last_tick = Instant::now();
            agenda::remind(&self.agenda, &mut self.reminded);
            crate::processo::remind_due();
        }
        for id in self.cleanup_ui.take_cleaned_items() {
            self.chats.remove_for_item(id);
        }
    }

    /// News from the board and the PRs go to the notifications list (and a toast); they no longer open conversations.
    fn apply_news(&mut self, news: Vec<events::News>) {
        if news.is_empty() {
            return;
        }
        let target = |n: &events::News| if n.pr_key.is_some() { "go:prs" } else if n.item_id.is_some() { "go:work" } else { "show" };
        for n in &news {
            notify::record(&n.title, &n.body, target(n));
        }
        if news.len() > 3 {
            notify::alert(&format!("Jarvis: {} novidades", news.len()), &news.iter().map(|n| n.title.clone()).collect::<Vec<_>>().join(" · "), AppEvent::Notifications);
        } else {
            for n in &news {
                notify::alert(&n.title, &n.body, notify::event_of(target(n)));
            }
        }
    }

    /// "Corrigir" on a PR: its conversation, opened on the review comment(s), in a conversation window.
    fn fix_pr(&mut self, key: &str, thread: Option<i64>) {
        let Some(pr) = self.prs.with(|p| p.data.as_ref().and_then(|d| d.active.iter().find(|x| x.key == key).cloned())) else { return };
        let id = match self.chats.for_pr(&pr.key) {
            Some(id) if self.chats.is_busy(&id) => {
                self.open_window(&id);
                return;
            }
            Some(id) => id,
            None => self.chats.create(Some(format!("PR !{} {}", pr.id, pr.title)), None, Some(pr.key.clone())),
        };
        self.chats.send(&id, &prs::fix_prompt(&pr, thread), false, chat::engine());
        self.open_window(&id);
    }

    /// "Rever com o Jarvis" on a PR that someone asked me to review: a conversation that reads the diff with the team's
    /// review rules and ends with a draft (comments and vote) that is only published when I approve it in the card.
    fn review_pr(&mut self, key: &str) {
        let Some(pr) = self.prs.with(|p| p.data.as_ref().and_then(|d| d.to_review.iter().chain(&d.active).find(|x| x.key == key).cloned())) else { return };
        let id = match self.chats.for_pr(&pr.key) {
            Some(id) if self.chats.is_busy(&id) => {
                self.open_window(&id);
                return;
            }
            Some(id) => id,
            None => self.chats.create(Some(format!("Review PR !{} {}", pr.id, pr.title)), None, Some(pr.key.clone())),
        };
        self.chats.send(&id, &prs::review_prompt(&pr), false, chat::engine());
        self.open_window(&id);
    }

    /// "Resolver conflitos" on an active PR: opens a Jarvis conversation to resolve merge conflicts safely.
    fn resolve_conflicts_pr(&mut self, key: &str) {
        let Some(pr) = self.prs.with(|p| p.data.as_ref().and_then(|d| d.active.iter().find(|x| x.key == key).cloned())) else { return };
        let id = match self.chats.for_pr(&pr.key) {
            Some(id) if self.chats.is_busy(&id) => {
                self.open_window(&id);
                return;
            }
            Some(id) => id,
            None => self.chats.create(Some(format!("Conflitos PR !{} {}", pr.id, pr.title)), None, Some(pr.key.clone())),
        };
        self.chats.send(&id, &prs::conflicts_prompt(&pr), false, chat::engine());
        self.open_window(&id);
    }

    /// The music player in a small window always on top (Definições keep it open across restarts). Closing it, or
    /// "Voltar ao Hoje", puts the Música block back on Hoje.
    fn music_window(&mut self, ctx: &egui::Context, acc: theme::Accent) {
        if !settings::load().music_window {
            return;
        }
        let monitor = ctx.input(|i| i.viewport().monitor_size).unwrap_or(vec2(1920.0, 1080.0));
        let size = vec2(380.0, 150.0);
        let builder = egui::ViewportBuilder::default()
            .with_title("Jarvis · música")
            .with_inner_size(size)
            .with_min_inner_size([320.0, 140.0])
            // Bottom right, clear of the taskbar (and of the title bar Windows adds on top).
            .with_position(pos2(monitor.x - size.x - 24.0, monitor.y - size.y - 120.0))
            .with_always_on_top();
        let now = self.music.now();
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("music-window"), builder, |ui, _| {
            if ui.ctx().input(|i| i.viewport().close_requested()) {
                post(AppEvent::MusicWindow(false));
            }
            egui::CentralPanel::default().frame(Frame::new().fill(theme::BG).inner_margin(Margin::symmetric(14, 10))).show(ui, |ui| {
                dashboard::player(ui, &now, &[], acc, true);
                if now.playing {
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
                }
                ui.with_layout(Layout::bottom_up(Align::Max), |ui| {
                    let back = ui.add(egui::Label::new(RichText::new("Voltar ao Hoje").small().color(theme::FAINT)).sense(Sense::click()));
                    if back.on_hover_text("Fecha esta janela e põe a música outra vez no Hoje").clicked() {
                        post(AppEvent::MusicWindow(false));
                    }
                });
            });
        });
    }

    /// The notifications window: only for notifications, newest first. A click goes where the notification points.
    fn notifications_window(&mut self, ctx: &egui::Context, acc: theme::Accent) {
        if !self.notif_open {
            return;
        }
        let builder = egui::ViewportBuilder::default().with_title("Jarvis · notificações").with_inner_size([460.0, 680.0]).with_min_inner_size([340.0, 320.0]);
        let vid = egui::ViewportId::from_hash_of("notifications-window");
        if std::mem::take(&mut self.notif_focus) {
            ctx.send_viewport_cmd_to(vid, egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd_to(vid, egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd_to(vid, egui::ViewportCommand::Focus);
        }
        let mut close = false;
        ctx.show_viewport_immediate(vid, builder, |ui, _| {
            close = ui.ctx().input(|i| i.viewport().close_requested());
            egui::CentralPanel::default().frame(Frame::new().fill(theme::BG).inner_margin(Margin::same(16))).show(ui, |ui| notifications_view(ui, acc));
        });
        if close {
            self.notif_open = false;
        }
    }

    /// The voice panel: a small window always on top, bottom right, while a spoken conversation is on.
    fn voice_panel(&mut self, ctx: &egui::Context, acc: theme::Accent, t: f32) {
        if !self.voice.with(|v| v.visible) {
            return;
        }
        let monitor = ctx.input(|i| i.viewport().monitor_size).unwrap_or(vec2(1920.0, 1080.0));
        let size = vec2(440.0, 420.0);
        let builder = egui::ViewportBuilder::default()
            .with_title("Jarvis · voz")
            .with_inner_size(size)
            .with_position(pos2(monitor.x - size.x - 16.0, monitor.y - size.y - 64.0))
            .with_always_on_top()
            .with_resizable(false);
        let voice = self.voice.clone();
        let mut open_chat = None;
        let draft_id = egui::Id::unique("voice-draft");
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("voice-panel"), builder, |ui, _| {
            if ui.ctx().input(|i| i.viewport().close_requested() || i.key_pressed(egui::Key::Escape)) {
                voice.hide();
            }
            egui::CentralPanel::default().frame(Frame::new().fill(theme::BG).inner_margin(Margin::same(16))).show(ui, |ui| {
                voice.with(|v| {
                    ui.horizontal(|ui| {
                        let grow = 1.0 + v.level;
                        let (rect, _) = ui.allocate_exact_size(vec2(64.0, 64.0), Sense::hover());
                        paint_reactor(ui, Rect::from_center_size(rect.center(), vec2(52.0 * grow, 52.0 * grow)), acc, t, if v.phase == "thinking" { 1.0 } else { v.level * 1.5 }, 1.0);
                        ui.vertical(|ui| {
                            ui.add_space(8.0);
                            ui.label(RichText::new("Jarvis").font(ui_kit::display(18.0)).color(theme::BRIGHT));
                            let c = match v.phase {
                                "listening" => theme::GREEN,
                                "speaking" => acc.light,
                                "thinking" => theme::AMBER,
                                _ => theme::MUTED,
                            };
                            ui.label(RichText::new(&v.status).color(c));
                        });
                    });
                    ui.add_space(8.0);
                    ScrollArea::vertical().max_height(250.0).stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
                        for l in &v.log {
                            match l.who {
                                "me" => {
                                    ui.label(RichText::new(&l.text).color(theme::BRIGHT).italics());
                                }
                                "jarvis" => {
                                    ui.label(RichText::new(&l.text).color(acc.light));
                                }
                                _ => {
                                    ui.label(RichText::new(&l.text).small().color(theme::FAINT));
                                }
                            }
                            ui.add_space(4.0);
                        }
                    });
                });
                ui.add_space(6.0);
                let mut draft: String = ui.ctx().data_mut(|d| d.get_temp(draft_id).unwrap_or_default());
                ui.horizontal(|ui| {
                    let on = voice.with(|v| v.on);
                    let hint = if on { "Fala, ou escreve aqui e carrega em Enter…" } else { "Escreve aqui e carrega em Enter…" };
                    let r = ui.add(egui::TextEdit::singleline(&mut draft).hint_text(hint).desired_width(ui.available_width() - 4.0));
                    // With the microphone off, the box is where you talk: it takes the keyboard straight away.
                    if !on && !r.has_focus() && !ui.ctx().memory(|m| m.focused().is_some()) {
                        r.request_focus();
                    }
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !draft.trim().is_empty() {
                        voice.write(draft.trim());
                        draft.clear();
                        r.request_focus();
                    }
                });
                ui.ctx().data_mut(|d| d.insert_temp(draft_id, draft));
                ui.horizontal(|ui| {
                    let on = voice.with(|v| v.on);
                    if ui_kit::button(ui, if on { "Parar de ouvir" } else { "Falar" }, !on, acc).clicked() {
                        if on { voice.end() } else { voice.toggle() }
                    }
                    if let Some(id) = voice.chat_id() {
                        if ui_kit::button(ui, "Abrir conversa", false, acc).clicked() {
                            open_chat = Some(id);
                        }
                    }
                    if ui_kit::button(ui, "Fechar", false, acc).clicked() {
                        voice.hide();
                    }
                });
            });
        });
        if let Some(id) = open_chat {
            self.open_window(&id);
        }
    }

    fn open_window(&mut self, id: &str) {
        if !self.chat_ui.windows.iter().any(|w| w == id) {
            self.chat_ui.windows.push(id.to_owned());
        }
        self.chat_ui.focus.push(id.to_owned());
    }

    /// Each open conversation in its own OS window (egui immediate viewport).
    /// The title of a page, for its window.
    fn view_title(&self, v: View) -> String {
        match v {
            View::Pack(i) => crate::profile::pack_tabs().get(i).map(|t| t.title.clone()).unwrap_or_else(|| "Equipa".into()),
            View::Jarvis => "Falar com o Jarvis".into(),
            View::Agenda => "Agenda".into(),
            View::Settings => "Definições".into(),
            _ => NAV.iter().find(|(x, _)| *x == v).map(|(_, l)| (*l).to_owned()).unwrap_or_else(|| "Jarvis".into()),
        }
    }

    /// Pages popped out of the orb: each one in a window of its own (any number at once), with the same content.
    fn page_windows(&mut self, ctx: &egui::Context, acc: theme::Accent) {
        let mut closed: Vec<View> = Vec::new();
        for v in self.popped.clone() {
            let builder = egui::ViewportBuilder::default().with_title(format!("Jarvis · {}", self.view_title(v))).with_inner_size([980.0, 820.0]).with_min_inner_size([420.0, 360.0]);
            let vid = egui::ViewportId::from_hash_of(("page-window", format!("{v:?}")));
            ctx.show_viewport_immediate(vid, builder, |ui, _| {
                if ui.ctx().input(|i| i.viewport().close_requested()) {
                    closed.push(v);
                }
                egui::CentralPanel::default().frame(Frame::new().fill(theme::BG).inner_margin(Margin::same(20))).show(ui, |ui| {
                    paint_grid(ui, acc);
                    // The page draws whatever `self.view` says: point it at this window's page for the call.
                    let keep = std::mem::replace(&mut self.view, v);
                    self.content(ui, acc);
                    self.view = keep;
                });
            });
        }
        self.popped.retain(|v| !closed.contains(v));
    }

    fn chat_windows(&mut self, ctx: &egui::Context, acc: theme::Accent) {
        let chats = self.chats.clone();
        let mut closed = Vec::new();
        let mut acts = Vec::new();
        for wid in self.chat_ui.windows.clone() {
            let Some(title) = chats.with(|cs| cs.iter().find(|c| c.id == wid).map(|c| c.title.clone())) else {
                closed.push(wid);
                continue;
            };
            let builder = egui::ViewportBuilder::default().with_title(format!("Jarvis · {title}")).with_inner_size([780.0, 860.0]).with_min_inner_size([420.0, 420.0]);
            let vid = egui::ViewportId::from_hash_of(("chat-window", &wid));
            if self.chat_ui.focus.contains(&wid) {
                ctx.send_viewport_cmd_to(vid, egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd_to(vid, egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd_to(vid, egui::ViewportCommand::Focus);
            }
            let chat_ui = &mut self.chat_ui;
            ctx.show_viewport_immediate(vid, builder, |ui, _| {
                if ui.ctx().input(|i| i.viewport().close_requested()) {
                    closed.push(wid.clone());
                }
                egui::CentralPanel::default().frame(Frame::new().fill(theme::BG).inner_margin(Margin::same(18))).show(ui, |ui| {
                    paint_grid(ui, acc);
                    chats.with(|cs| {
                        if let Some(c) = cs.iter().find(|c| c.id == wid) {
                            acts.extend(chat_view::conversation(ui, c, chat_ui, acc, true));
                        }
                    });
                });
            });
        }
        self.chat_ui.windows.retain(|w| !closed.contains(w));
        self.chat_ui.focus.clear();
        self.apply(ctx, acts);
    }

    fn apply(&mut self, ctx: &egui::Context, acts: Vec<Action>) {
        for a in acts {
            match a {
                Action::New => self.chat_ui.selected = Some(self.chats.create(None, None, None)),
                Action::FreshJarvis => {
                    self.chats.jarvis_id(true);
                }
                Action::Voice(id) => self.voice.talk_in(&id),
                Action::Select(id) => self.chat_ui.selected = Some(id),
                Action::Send(id, text) => {
                    self.chats.send(&id, &text, false, chat::engine());
                }
                Action::Stop(id) => self.chats.stop(&id),
                Action::Delete(id) => {
                    self.chats.remove(&id);
                    self.chat_ui.windows.retain(|w| w != &id);
                }
                Action::OpenInClaude(id) => match self.chats.open_in_claude(&id) {
                    Some(url) => brain::open(&url),
                    None => self.chats.add_note(&id, "Esta conversa ainda não tem sessão do Claude.", "error"),
                },
                Action::PopOut(id) => self.open_window(&id),
                Action::Implement(id, target) => self.implement(ctx, &id, target),
                Action::SetEngine(id, engine, model) => self.chats.set_engine(&id, engine, model),
                Action::SetMode(id, mode) => self.chats.set_mode(&id, mode),
                Action::Forget(id, msg) => self.chats.undo_remember(&id, &msg),
                Action::UndoSkill(id, msg) => self.chats.undo_skill(&id, &msg),
                Action::UndoProcess(id, msg) => self.chats.undo_process(&id, &msg),
                Action::ApplyExcel(id, msg) => self.chats.apply_excel(&id, &msg),
                Action::IgnoreExcel(id, msg) => self.chats.ignore_excel(&id, &msg),
                Action::Compact(id) => {
                    self.chats.compact(&id, chat::engine());
                }
            }
        }
    }

    /// "Começar": a conversation that already started just opens; a new analysis first asks which engine and model
    /// to use (`start_dialog`), then follows the normal flow (`start_confirmed`).
    fn start_item(&mut self, id: i64) {
        let existing = self.chats.with(|cs| cs.iter().find(|c| c.item_id == Some(id) && !c.handed_off && c.messages.iter().any(|m| m.role != "inform")).map(|c| c.id.clone()));
        if let Some(c) = existing {
            if let Some(b) = self.item_branch(id) {
                self.chats.set_branch(&c, b);
            }
            self.chat_ui.selected = Some(c.clone());
            self.open_window(&c);
            return;
        }
        let title = self.board.with(|b| {
            b.data.as_ref().and_then(|d| d.now.iter().chain(&d.review).chain(&d.refined).chain(&d.mine_refined).find(|i| i.id == id).map(|i| i.title.clone())).unwrap_or_default()
        });
        let engine = Some(chat::engine_of(&chat::engine().model)).filter(|e| chat::engine_installed(e)).unwrap_or("claude");
        self.start_choice = Some(StartChoice { id, title, engine: engine.into(), model: chat_view::default_model(engine), remember: false });
    }

    /// The question before an analysis starts: Claude Code, Antigravity or Codex, and which model.
    fn start_dialog(&mut self, ctx: &egui::Context, acc: theme::Accent) {
        let Some(choice) = self.start_choice.as_mut() else { return };
        let mut go = false;
        let mut cancel = false;
        let modal = egui::Modal::new(egui::Id::unique("start-choice"))
            .backdrop_color(theme::alpha(theme::BG, 0.75))
            .frame(Frame::new().fill(theme::GLASS).stroke(Stroke::new(1.0, theme::alpha(acc.main, 0.3))).corner_radius(CornerRadius::same(6)).inner_margin(Margin::same(24)))
            .show(ctx, |ui| {
                ui.set_width(720.0);
                ui.horizontal(|ui| {
                    ui_kit::id_link(ui, choice.id, &azdo::item_url(choice.id), acc);
                    ui.label(RichText::new("Com quem queres analisar?").font(ui_kit::display(theme::size::SUBTITLE)).color(theme::BRIGHT));
                });
                if !choice.title.is_empty() {
                    ui.add(egui::Label::new(RichText::new(&choice.title).color(theme::MUTED)).truncate());
                }
                ui.add_space(14.0);
                ui.columns(3, |cols| {
                    for (col, engine, text, missing) in [
                        (0, "claude", "Lê o código e o item, propõe o plano, cria as tarefas e o worktree quando aprovares. Gasta a tua utilização do Claude.", ""),
                        (1, "antigravity", "Gemini, Claude ou GPT pela tua conta Google. Lê o código, propõe o plano e, com o teu sim, cria as tarefas e o worktree.", "Indisponível: falta o Antigravity CLI (agy)."),
                        (2, "codex", "GPT pela tua conta ChatGPT. Lê o código e propõe o plano; corre comandos numa sandbox com escrita só na pasta dos projetos.", "Indisponível: instala a app Codex ou o Codex CLI."),
                    ] {
                        let name = chat::engine_label(engine);
                        let ui = &mut cols[col];
                        let selected = choice.engine == engine;
                        let enabled = chat::engine_installed(engine);
                        let r = Frame::new()
                            .fill(if selected { theme::alpha(acc.main, 0.14) } else { theme::alpha(acc.main, 0.03) })
                            .stroke(Stroke::new(if selected { 1.5 } else { 1.0 }, theme::alpha(acc.main, if selected { 0.8 } else { 0.2 })))
                            .corner_radius(CornerRadius::same(5))
                            .inner_margin(Margin::same(14))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.set_min_height(150.0);
                                ui.horizontal(|ui| {
                                    ui_kit::diamond(ui, selected, if selected { acc.main } else { theme::MUTED }, 5.0);
                                    ui.label(RichText::new(name).font(ui_kit::display(15.0)).color(if selected { theme::BRIGHT } else { theme::TEXT }));
                                });
                                ui.add_space(4.0);
                                ui.label(RichText::new(if enabled { text } else { missing }).size(13.0).color(theme::MUTED));
                            })
                            .response
                            .interact(egui::Sense::click());
                        if r.clicked() && enabled && !selected {
                            choice.engine = engine.into();
                            choice.model = chat_view::default_model(engine);
                        }
                        if r.double_clicked() && enabled {
                            choice.engine = engine.into();
                            go = true;
                        }
                    }
                });
                ui.add_space(12.0);
                let models = chat_view::model_options(&choice.engine);
                let label = models.iter().find(|(id, _)| *id == choice.model).map(|(_, l)| l.clone()).unwrap_or_else(|| choice.model.clone());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Modelo").font(ui_kit::display(11.5)).color(theme::MUTED));
                    egui::ComboBox::from_id_salt("start-model").selected_text(label).width(300.0).show_ui(ui, |ui| {
                        for (id, l) in &models {
                            ui.selectable_value(&mut choice.model, id.clone(), l);
                        }
                    });
                });
                ui.add_space(6.0);
                ui.checkbox(&mut choice.remember, "Usar sempre esta escolha nas conversas novas");
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    if ui_kit::button(ui, "Começar análise", true, acc).clicked() {
                        go = true;
                    }
                    if ui_kit::button(ui, "Cancelar", false, acc).clicked() {
                        cancel = true;
                    }
                    ui.label(RichText::new("Enter começa · Esc cancela").small().color(theme::FAINT));
                });
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    go = true;
                }
            });
        if modal.should_close() {
            cancel = true;
        }
        if go {
            let c = self.start_choice.take().unwrap();
            if c.remember {
                settings::update(|s| {
                    s.model = chat::setting_of(&c.engine).into();
                    match c.engine.as_str() {
                        "antigravity" => s.agy_model = c.model.clone(),
                        "codex" => s.codex_model = c.model.clone(),
                        _ => s.claude_model = c.model.clone(),
                    }
                });
            }
            self.start_confirmed(c.id, &c.engine, &c.model);
        } else if cancel {
            self.start_choice = None;
        }
    }

    /// The normal flow once the engine is chosen: the item's conversation in its own window, the analysis prompt,
    /// and the item claimed (assigned to me, current sprint, Planned).
    /// The item's branch by the team convention in the pack (e.g. fix/S{sprint}/{id} for a Bug), from the board data.
    fn item_branch(&self, id: i64) -> Option<String> {
        self.board.with(|b| {
            let d = b.data.as_ref()?;
            let it = d.now.iter().chain(&d.review).chain(&d.refined).chain(&d.mine_refined).find(|i| i.id == id)?;
            crate::profile::branch_for(&it.kind, &d.sprint.name, id)
        })
    }

    fn start_confirmed(&mut self, id: i64, engine: &str, model: &str) {
        let (title, prompt) = self.board.with(|b| {
            let d = b.data.as_ref();
            let all = d.map(|d| d.now.iter().chain(&d.review).chain(&d.refined).chain(&d.mine_refined).collect::<Vec<_>>()).unwrap_or_default();
            let it = all.iter().find(|i| i.id == id);
            let working = d.is_some_and(|d| d.now.iter().chain(&d.review).any(|x| x.id == id));
            let title = it.map(|i| format!("#{id} {}", i.title)).unwrap_or_else(|| format!("#{id}"));
            // The pack's board skill drives the flow when there is one; otherwise the request goes in plain words.
            let skill = crate::profile::skill_command().map(|c| format!("{c} ")).unwrap_or_default();
            let prompt = match it.and_then(|i| i.back.as_ref()) {
                Some(b) => format!("{skill}o #{id} voltou do QA ({} → {}). Lê os comentários desde que voltou, vê as imagens, encontra a causa e propõe a correção numa tarefa nova.", b.from, b.to),
                None if working => format!("{skill}continua o #{id}: vê o estado do item, das tarefas e do worktree e diz-me o que falta fazer."),
                None if skill.is_empty() => format!("Analisa o item #{id}: lê-o, encontra no código o que é preciso e propõe um plano."),
                None => format!("{skill}pega no {id}"),
            };
            (title, prompt)
        });
        let existing = self.chats.with(|cs| cs.iter().find(|c| c.item_id == Some(id) && !c.handed_off).map(|c| c.id.clone()));
        let chat_id = existing.unwrap_or_else(|| self.chats.create(Some(title), Some(id), None));
        self.chats.set_engine(&chat_id, Some(engine.to_owned()), Some(model.to_owned()).filter(|m| m != "auto"));
        if let Some(b) = self.item_branch(id) {
            self.chats.set_branch(&chat_id, b);
        }
        self.chats.send(&chat_id, &prompt, false, chat::engine());
        self.chat_ui.selected = Some(chat_id.clone());
        self.open_window(&chat_id);
        claim_in_background(&self.chats, &self.board, &chat_id, id);
    }

    /// Implementation leaves Jarvis: the Claude app resumes the analysis session; Antigravity (or any other AI) gets
    /// the worktree with .jarvis/HANDOFF.md, and the request goes to the clipboard.
    fn implement(&mut self, ctx: &egui::Context, id: &str, target: &str) {
        let Some((title, worktree)) = self.chats.with(|cs| cs.iter().find(|c| c.id == id).map(|c| (c.title.clone(), c.worktree.clone()))) else { return };
        let Some(w) = worktree else {
            self.chats.add_note(id, "Esta conversa ainda não tem worktree preparado.", "error");
            return;
        };
        let dir = std::path::Path::new(&w);
        if !dir.exists() {
            self.chats.add_note(id, &format!("Não encontrei a pasta {w}."), "error");
            return;
        }
        brain::exclude_jarvis_dir(&w);
        let _ = std::fs::create_dir_all(dir.join(".jarvis"));
        // No package from the analysis (e.g. it ran somewhere that could not write it): Jarvis writes one from the
        // conversation, so the implementation never starts blind.
        let handoff = dir.join(".jarvis").join("HANDOFF.md");
        if !handoff.exists() {
            let body = self.chats.with(|cs| {
                cs.iter().find(|c| c.id == id).map(|c| {
                    let answers: Vec<&str> = c.messages.iter().rev().filter(|m| m.role == "assistant").take(3).map(|m| m.text.as_str()).collect();
                    let item = c.item_id.map(|i| format!("\n\nItem: [#{i}]({})", azdo::item_url(i))).unwrap_or_default();
                    format!(
                        "# {}{item}\n\n_Escrito pelo Jarvis a partir da conversa de análise (a análise não deixou pacote de passagem). Lê também o item no Azure DevOps._\n\n{}",
                        c.title,
                        answers.into_iter().rev().collect::<Vec<_>>().join("\n\n---\n\n")
                    )
                })
            });
            if let Some(b) = body {
                let _ = std::fs::write(&handoff, b);
            }
        }
        let pack = handoff.exists();
        // The browser testing guide travels with every hand-off, so any AI tests the same way.
        let test_guide = crate::profile::read_guide(crate::profile::Guide::Test);
        let tested = !test_guide.is_empty() && std::fs::write(dir.join(".jarvis").join("TESTAR.md"), test_guide).is_ok();
        let prompt = format!(
            "Implementa o {title}. {}{}Trabalha só em {w}, segue o CLAUDE.md e as regras do repositório, e não faças commit nem push sem eu pedir.",
            if pack { "Lê primeiro o ficheiro .jarvis/HANDOFF.md deste workspace e as imagens em .jarvis/img/: tem a análise, o plano, como testar e as regras. " } else { "" },
            if tested {
                "Quando acabares, testa no browser seguindo .jarvis/TESTAR.md (porta própria, login feito por mim, consola e rede sem erros, capturas e resultado em .jarvis/test/) e diz-me o que passou e o que não conseguiste testar. "
            } else {
                ""
            }
        );
        ctx.copy_text(prompt.clone());
        let mut flash = |text: &str| {
            self.chat_ui.flash.insert(id.to_owned(), (text.to_owned(), Instant::now()));
        };
        match target {
            // With a hand-off package, the implementation starts as a NEW Claude Code session in the worktree, on the
            // implementation model (fixed in the worktree's .claude/settings.local.json, which git ignores): it reads
            // HANDOFF.md instead of re-reading the whole analysis. Without a package, the analysis session is resumed.
            "claude" if pack => {
                let model = settings::load().implement_model;
                let model = if model.is_empty() { "sonnet".to_owned() } else { model };
                set_worktree_model(dir, &model);
                let enc = |s: &str| s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>();
                // The same link the Claude app builds itself (folder=), plus q= to pre-fill the request; capped like its own check.
                let q: String = prompt.chars().take(14000).collect();
                brain::open(&format!("claude://code/new?folder={}&q={}", enc(&w), enc(&q)));
                self.chats.mark_implemented(id, "claude", &format!("Abri uma sessão nova do Claude Code no worktree, com o {model}: começa pelo HANDOFF.md. O pedido também ficou copiado, se não aparecer escrito."));
                flash("Sessão nova no Claude Code. Pedido copiado.");
            }
            "claude" => match self.chats.open_in_claude(id) {
                Some(url) => {
                    brain::open(&url);
                    flash("Aberto no Claude Code. Pedido copiado.");
                }
                None => self.chats.add_note(id, "Esta conversa ainda não tem sessão do Claude.", "error"),
            },
            "antigravity" => {
                let exe = dirs::data_local_dir().unwrap_or_default().join("Programs").join("antigravity").join("Antigravity.exe");
                if !exe.exists() {
                    self.chats.add_note(id, &crate::requisitos::missing_message("Antigravity"), "error");
                    return;
                }
                let _ = std::process::Command::new(exe).arg(&w).spawn();
                self.chats.mark_implemented(id, "antigravity", &format!("Abri o Antigravity em {w} e copiei o pedido: cola-o no agente."));
                flash("Antigravity aberto. Pedido copiado.");
            }
            "codex" => {
                let Some(exe) = brain::codex_exe() else {
                    self.chats.add_note(id, &crate::requisitos::missing_message("Codex"), "error");
                    return;
                };
                // The interactive Codex in its own console, in the worktree, with the request as its first message.
                let model = Some(settings::load().codex_model).filter(|m| !m.is_empty() && m != "auto");
                let mut cmd = std::process::Command::new(exe);
                if let Some(m) = &model {
                    cmd.args(["-m", m]);
                }
                use std::os::windows::process::CommandExt;
                let _ = cmd.arg(&prompt).current_dir(dir).creation_flags(0x0000_0010).spawn();
                self.chats.mark_implemented(id, "codex", &format!("Abri o Codex num terminal em {w}, já com o pedido."));
                flash("Codex aberto no worktree.");
            }
            _ => {
                let folder = if pack { dir.join(".jarvis") } else { dir.to_path_buf() };
                brain::open(&folder.to_string_lossy());
                self.chats.mark_implemented(id, "other", "Abri a pasta do pacote e copiei o pedido para dares a outra IA.");
                flash("Pasta aberta. Pedido copiado.");
            }
        }
    }
}

/// Opening an item's conversation claims it (assigned to me, current sprint, Planned), off the UI thread.
pub fn claim_in_background(chats: &Chats, board: &Board, chat_id: &str, id: i64) {
    let Some((me, sprint)) = board.with(|b| b.data.as_ref().map(|d| (d.me.clone(), d.sprint.clone()))) else { return };
    let (chats, board, chat_id) = (chats.clone(), board.clone(), chat_id.to_owned());
    std::thread::spawn(move || match azdo::claim(id, &me, &sprint) {
        Ok(text) if !text.is_empty() => {
            chats.add_note(&chat_id, &text, "note");
            board.refresh();
        }
        Ok(_) => {}
        Err(e) => chats.add_note(&chat_id, &format!("Não consegui atualizar o #{id} no Azure DevOps: {}", e.lines().next().unwrap_or_default()), "error"),
    });
}

/// A square button with four corner brackets: pointing out (enter full screen) or in (leave it).
fn fullscreen_button(ui: &mut Ui, full: bool, acc: theme::Accent) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(vec2(28.0, 26.0), Sense::click());
    let h = motion::hover(ui, &r);
    let p = ui.painter();
    p.rect(rect, CornerRadius::same(theme::R_SM), theme::alpha(acc.main, 0.03 + 0.1 * h), Stroke::new(1.0, theme::alpha(acc.main, 0.3 + 0.4 * h)), StrokeKind::Inside);
    let c = theme::mix(theme::TEXT, theme::BRIGHT, h);
    let box_ = Rect::from_center_size(rect.center(), vec2(12.0, 12.0));
    let l = 4.0;
    for (corner, dx, dy) in [(box_.left_top(), 1.0, 1.0), (box_.right_top(), -1.0, 1.0), (box_.left_bottom(), 1.0, -1.0), (box_.right_bottom(), -1.0, -1.0)] {
        // Out: the bracket hugs the corner; in: it is drawn from the corner inwards, as an arrow pointing in.
        let at = if full { corner + vec2(dx * l, dy * l) } else { corner };
        let s = if full { -1.0 } else { 1.0 };
        p.line_segment([at, at + vec2(dx * l * s, 0.0)], Stroke::new(1.5, c));
        p.line_segment([at, at + vec2(0.0, dy * l * s)], Stroke::new(1.5, c));
    }
    r
}

/// A new version on GitHub, at the bottom of the menu: "Atualizar" installs it and opens Jarvis again.
fn update_box(ui: &mut Ui, acc: theme::Accent) {
    use crate::update::State;
    let st = crate::update::state();
    let (text, button) = match &st {
        State::Available { version, .. } => (format!("Versão nova: {version}"), true),
        State::Downloading { version } => (format!("A instalar a {version}…"), false),
        _ => return,
    };
    Frame::new()
        .fill(theme::alpha(acc.main, 0.12))
        .stroke(Stroke::new(1.0, theme::alpha(acc.main, 0.45)))
        .corner_radius(CornerRadius::same(theme::R_SM))
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(text).small().color(theme::BRIGHT));
                if button {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let hint = format!("Tens a {}. Descarrega o instalador novo, fecha o Jarvis e volta a abri-lo; as conversas e as definições ficam.", crate::update::current());
                        if ui_kit::button(ui, "Instalar", true, acc).on_hover_text(hint).clicked() {
                            crate::update::install();
                        }
                    });
                }
            });
        });
}


/// One sidebar entry. The active highlight is drawn by the sidebar (it slides between entries); here only the hover
/// wash, the diamond, the label and the badges.

/// The blueprint grid, plus a faint scan line that sweeps down every few seconds (HUD life, nothing to read).
fn paint_grid(ui: &Ui, acc: theme::Accent) {
    crate::hud::page_backdrop(&ui.painter().with_clip_rect(ui.max_rect()), ui.max_rect(), acc);
}

fn paint_ticks(ui: &mut Ui, _acc: theme::Accent) {
    ui.add_space(6.0);
}

/// Concentric rotating rings with a glowing core. `phase` is the accumulated rotation (it speeds up while Jarvis
/// works), `energy` 0..1 brightens and pulses the core, `drawn` 0..1 draws the rings in (the start-up sequence).
pub fn paint_reactor(ui: &Ui, rect: Rect, acc: theme::Accent, phase: f32, energy: f32, drawn: f32) {
    let p = ui.painter();
    let c = rect.center();
    let r = rect.width() / 2.0;
    let tau = std::f32::consts::TAU;
    let arc = |radius: f32, start: f32, sweep: f32, width: f32, color: Color32| motion::arc(p, c, radius, start, sweep, Stroke::new(width, color));
    let ticks = (60.0 * drawn).round() as usize;
    for i in 0..ticks {
        let a = i as f32 / 60.0 * tau + phase * tau / 24.0;
        arc(r * 0.92, a, tau / 60.0 * 0.35, 1.6, theme::alpha(acc.main, 0.55));
    }
    for (start, len) in [(0.0, 26.0), (30.0, 6.0), (40.0, 26.0), (70.0, 6.0), (80.0, 26.0), (110.0, 6.0)] {
        let a = start / 120.0 * tau - phase * tau / 9.0;
        arc(r * 0.7, a, len / 120.0 * tau * drawn, 2.6, acc.main);
    }
    arc(r * 0.5, -tau / 4.0, tau * drawn, 1.2, theme::alpha(acc.light, 0.7));
    let pulse = 1.0 + energy * 0.18 * (phase * 1.7).sin();
    if energy > 0.01 {
        p.circle_filled(c, r * 0.46 * pulse, theme::alpha(acc.main, 0.10 * energy));
    }
    for (k, a) in [(0.34, 0.12), (0.27, 0.3), (0.2, 0.6), (0.12, 1.0)] {
        let a = (a * (0.85 + 0.3 * energy)).min(1.0) * drawn.powf(0.5);
        p.circle_filled(c, r * k * pulse, theme::alpha(if k < 0.15 { Color32::WHITE } else { acc.light }, a));
    }
}

/// "Começar" waiting for the user to pick the engine (and model) for a new analysis.
struct StartChoice {
    id: i64,
    title: String,
    /// claude | antigravity | codex
    engine: String,
    model: String,
    remember: bool,
}

/// The way into voice: a microphone and "Falar com o Jarvis"; while a spoken conversation is on, it pulses green and
/// stops it.

/// Puts `"model": "<model>"` in the worktree's .claude/settings.local.json (usually git-ignored), keeping whatever
/// else is there, so a Claude Code session opened in that folder starts on that model.
fn set_worktree_model(dir: &std::path::Path, model: &str) {
    let file = dir.join(".claude").join("settings.local.json");
    let mut v: serde_json::Value = std::fs::read_to_string(&file).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_else(|| serde_json::json!({}));
    if !v.is_object() {
        v = serde_json::json!({});
    }
    v["model"] = serde_json::Value::String(model.to_owned());
    let _ = std::fs::create_dir_all(dir.join(".claude"));
    let _ = std::fs::write(&file, serde_json::to_string_pretty(&v).unwrap_or_default());
}

/// "há 5 min", "há 3 h" or the day.
fn ago(at: i64) -> String {
    let secs = chrono::Utc::now().timestamp() - at;
    match secs {
        s if s < 60 => "agora".to_owned(),
        s if s < 3600 => format!("há {} min", s / 60),
        s if s < 86400 => format!("há {} h", s / 3600),
        _ => chrono::DateTime::from_timestamp(at, 0).map(|d| d.with_timezone(&chrono::Local).format("%d/%m %H:%M").to_string()).unwrap_or_default(),
    }
}

/// The content of the notifications window.
fn notifications_view(ui: &mut Ui, acc: theme::Accent) {
    let list = notify::entries();
    let unread = list.iter().filter(|e| !e.read).count();
    ui.horizontal(|ui| {
        ui.label(RichText::new("Notificações").heading().color(theme::BRIGHT));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if !list.is_empty() && ui_kit::button(ui, "Limpar", false, acc).on_hover_text("Apaga a lista").clicked() {
                notify::clear();
            }
            if unread > 0 && ui_kit::button(ui, "Marcar lidas", false, acc).clicked() {
                notify::mark_all_read();
            }
        });
    });
    ui.label(RichText::new(if unread > 0 { format!("{unread} por ler") } else { "Tudo lido.".to_owned() }).small().color(theme::MUTED));
    ui.add_space(8.0);
    if list.is_empty() {
        ui_kit::quiet(ui, "Sem notificações. As novidades do board, dos PRs e das reuniões aparecem aqui.", acc);
        return;
    }
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        for e in &list {
            let r = ui_kit::hud_panel(ui, acc, false, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    if !e.read {
                        ui.label(RichText::new("●").small().color(acc.main));
                    }
                    ui.label(RichText::new(&e.title).strong().color(if e.read { theme::MUTED } else { theme::BRIGHT }));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(RichText::new(ago(e.at)).small().color(theme::FAINT)));
                });
                if !e.body.is_empty() {
                    ui.add(egui::Label::new(RichText::new(&e.body).small().color(theme::MUTED)).wrap());
                }
            });
            if r.interact(Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                notify::mark_read(e.id);
                post(notify::event_of(&e.target));
            }
            ui.add_space(6.0);
        }
    });
}
