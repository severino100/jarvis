//! A table in a pack tab (`[tab.table]` in the pack's jarvis.toml): a command of the pack prints JSON, the pack says which
//! list is the rows and which path fills each column, and Jarvis draws the table. Columns marked `sum` get a total row.
//! Nothing about any tool or team is known here.

use crate::{
    profile::{ColCfg, TabCfg},
    theme::{self, Accent},
    ui_kit,
};
use eframe::egui::{self, Align, Layout, RichText, Ui};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Instant,
};

/// One cell: what to show, and the number behind it when it is one (for the total).
type Cell = (String, Option<f64>);

#[derive(Default)]
struct State {
    loading: bool,
    rows: Vec<Vec<Cell>>,
    error: Option<String>,
    at: Option<Instant>,
}

type Shared = Arc<Mutex<State>>;

/// The tables of every tab, by "<pack>/<tab>".
#[derive(Default)]
pub struct Tables {
    tabs: HashMap<String, Shared>,
    /// Active sort column and descending flag, by "<pack>/<tab>".
    sort: HashMap<String, (usize, bool)>,
}

fn at<'a>(v: &'a serde_json::Value, path: &str) -> Option<&'a serde_json::Value> {
    path.split('.').filter(|p| !p.is_empty()).try_fold(v, |v, k| match k.parse::<usize>() {
        Ok(i) if v.is_array() => v.get(i),
        _ => v.get(k),
    })
}

fn number(v: f64) -> String {
    if (v - v.round()).abs() < 0.05 { format!("{v:.0}") } else { format!("{v:.1}").replace('.', ",") }
}

/// Numbers sit on the right, text on the left, unless the pack says `align`.
fn right(c: &ColCfg) -> bool {
    match c.align.as_str() {
        "right" => true,
        "left" => false,
        _ => c.sum,
    }
}

fn read(tab: &TabCfg, dir: Option<std::path::PathBuf>) -> Result<Vec<Vec<Cell>>, String> {
    use std::os::windows::process::CommandExt;
    let cfg = tab.table.as_ref().ok_or("Sem tabela.")?;
    let dir = dir.ok_or("O pacote deste separador já não está ligado.")?;
    let mut words = cfg.run.split_whitespace();
    let prog = words.next().ok_or("A tabela não diz que comando corre (run).")?;
    let local = dir.join(prog.replace('/', "\\"));
    let mut cmd = std::process::Command::new(if local.is_file() { local } else { std::path::PathBuf::from(prog) });
    cmd.args(words).current_dir(&dir).creation_flags(0x0800_0000).stdin(std::process::Stdio::null());
    crate::profile::child_env(&mut cmd);
    let out = cmd.output().map_err(|e| format!("Não consegui correr {prog}: {e}. Se for a ferramenta do pacote, falta compilá-la."))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("{prog} falhou: {}", err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("sem mensagem")));
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| format!("A resposta de {prog} não é JSON: {e}"))?;
    let list = at(&v, &cfg.items).and_then(|l| l.as_array()).ok_or_else(|| format!("Não encontrei a lista \"{}\" na resposta.", cfg.items))?;
    Ok(list
        .iter()
        .map(|row| {
            cfg.columns
                .iter()
                .map(|c| match at(row, &c.path) {
                    Some(x) if x.is_number() => (number(x.as_f64().unwrap_or(0.0)), x.as_f64()),
                    Some(x) if x.is_string() => (x.as_str().unwrap_or_default().to_owned(), None),
                    _ => (String::new(), None),
                })
                .collect()
        })
        .collect())
}

fn load(tab: &TabCfg, state: &Shared, ctx: &egui::Context) {
    {
        let mut s = state.lock().unwrap();
        if s.loading {
            return;
        }
        s.loading = true;
    }
    let dir = crate::profile::packs_active().into_iter().find(|p| p.dir.file_name().is_some_and(|n| n.to_string_lossy() == tab.pack)).map(|p| p.dir);
    let (state, ctx, tab) = (state.clone(), ctx.clone(), tab.clone());
    std::thread::spawn(move || {
        let result = read(&tab, dir);
        let mut s = state.lock().unwrap();
        match result {
            Ok(rows) => {
                s.rows = rows;
                s.error = None;
            }
            Err(e) => s.error = Some(e),
        }
        s.at = Some(Instant::now());
        s.loading = false;
        drop(s);
        ctx.request_repaint();
    });
}

fn put(ui: &mut Ui, c: &ColCfg, t: RichText) {
    if right(c) {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(t));
    } else {
        ui.label(t);
    }
}

pub fn view(ui: &mut Ui, tab: &TabCfg, st: &mut Tables, acc: Accent) {
    let Some(cfg) = tab.table.as_ref() else { return };
    let state = st.tabs.entry(format!("{}/{}", tab.pack, tab.title)).or_default().clone();
    if state.lock().unwrap().at.is_none_or(|at| cfg.refresh_minutes > 0 && at.elapsed().as_secs() > cfg.refresh_minutes * 60) {
        load(tab, &state, ui.ctx());
    }
    let s = state.lock().unwrap();
    if !cfg.title.is_empty() {
        ui_kit::section_label(ui, &cfg.title, acc.main, acc);
    }
    if let Some(e) = &s.error {
        ui_kit::hint(ui, e, true, acc);
        return;
    }
    if s.rows.is_empty() {
        if s.loading {
            ui.horizontal(|ui| {
                crate::motion::spinner(ui, 16.0, acc.main);
                ui.label(RichText::new("A ler…").small().color(theme::MUTED));
            });
        } else {
            ui_kit::quiet(ui, "Sem linhas.", acc);
        }
        return;
    }
    let key = format!("{}/{}", tab.pack, tab.title);
    let mut sort = st.sort.get(&key).copied();
    let mut rows = s.rows.clone();
    if let Some((col, desc)) = sort {
        if col < cfg.columns.len() {
            rows.sort_by(|a, b| {
                let ord = match (a[col].1, b[col].1) {
                    (Some(x), Some(y)) => x.total_cmp(&y),
                    _ => a[col].0.to_lowercase().cmp(&b[col].0.to_lowercase()),
                };
                if desc { ord.reverse() } else { ord }
            });
        }
    }
    let n = cfg.columns.len().max(1) as f32;
    let col_w = ((ui.available_width() - 70.0 - 22.0 * (n - 1.0)) / n).max(96.0);
    ui_kit::hud_panel(ui, acc, false, |ui| {
        ui.set_width(ui.available_width());
        egui::ScrollArea::horizontal().id_salt(format!("pack-table-scroll-{}", key)).show(ui, |ui| {
            egui::Grid::new(format!("pack-table-{}-{}", tab.pack, tab.title)).striped(true).num_columns(cfg.columns.len()).min_col_width(col_w).spacing([22.0, 8.0]).show(ui, |ui| {
                for (i, c) in cfg.columns.iter().enumerate() {
                    let arrow = match sort {
                        Some((col, false)) if col == i => " ▲",
                        Some((col, true)) if col == i => " ▼",
                        _ => "",
                    };
                    let lbl = RichText::new(format!("{}{}", c.title, arrow)).small().strong().color(if sort.is_some_and(|(col, _)| col == i) { acc.main } else { theme::MUTED });
                    let clicked = if right(c) {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.add(egui::Label::new(lbl).sense(egui::Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).clicked()).inner
                    } else {
                        ui.add(egui::Label::new(lbl).sense(egui::Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
                    };
                    if clicked {
                        sort = match sort {
                            Some((col, false)) if col == i => Some((i, true)),
                            Some((col, true)) if col == i => None,
                            _ => Some((i, false)),
                        };
                    }
                }
                ui.end_row();
                for row in &rows {
                    for (i, c) in cfg.columns.iter().enumerate() {
                        let (text, n) = &row[i];
                        let t = if n.is_some_and(|n| n == 0.0) {
                            RichText::new("·").color(theme::MUTED)
                        } else if i == 0 {
                            RichText::new(text).strong().color(theme::BRIGHT)
                        } else {
                            RichText::new(text).monospace()
                        };
                        put(ui, c, t);
                    }
                    ui.end_row();
                }
                if cfg.columns.iter().any(|c| c.sum) {
                    for (i, c) in cfg.columns.iter().enumerate() {
                        let t = if c.sum {
                            RichText::new(number(rows.iter().filter_map(|r| r[i].1).sum())).monospace().strong().color(acc.light)
                        } else if i == 0 {
                            RichText::new("Total").small().strong().color(theme::MUTED)
                        } else {
                            RichText::new("")
                        };
                        put(ui, c, t);
                    }
                    ui.end_row();
                }
            });
        });
    });
    match sort {
        Some(v) => { st.sort.insert(key, v); }
        None => { st.sort.remove(&key); }
    }
    ui.add_space(8.0);
}
