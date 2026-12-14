//! Board views: Hoje, Agora, Revisão e QA, Refined livre, Horas do sprint (same content as the Electron version).

use crate::{
    azdo::{Dashboard, Item, Task},
    theme::{self, Accent},
    ui_kit::*,
};
use eframe::egui::{self, vec2, Align, Color32, CornerRadius, Frame, Layout, Margin, RichText, Sense, Stroke, Ui};

pub fn task_flags(t: &Task) -> Vec<&'static str> {
    let mut f = Vec::new();
    if t.state == "Done" && t.work_done.unwrap_or(0.0) <= 0.0 {
        f.push("Done sem Work Done");
    }
    if t.estimate.unwrap_or(0.0) <= 0.0 {
        f.push("Sem estimativa");
    }
    if t.activity.as_deref().unwrap_or("").is_empty() {
        f.push("Sem Activity");
    }
    f
}

fn num(v: Option<f64>) -> String {
    // + 0.0 turns the -0.0 of an empty f64 sum into 0.
    v.map(|x| x + 0.0).map(|x| if x.fract() == 0.0 { format!("{x:.0}") } else { format!("{x:.1}") }).unwrap_or_else(|| "—".into())
}

/// List container: glass box with rows separated by hairlines.
/// How many rows of a long list to show: `base` until the person asks for all of them (see `more_button`).
fn visible(ui: &Ui, key: &str, total: usize, base: usize) -> usize {
    let all = ui.ctx().data(|d| d.get_temp::<bool>(egui::Id::new(("show-all", key)))).unwrap_or(false);
    if all || total <= base { total } else { base }
}

/// "Ver mais (N)" / "Ver menos" under a list that `visible` cut.
fn more_button(ui: &mut Ui, key: &str, total: usize, base: usize, acc: Accent) {
    if total <= base {
        return;
    }
    let id = egui::Id::new(("show-all", key));
    let all = ui.ctx().data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let label = if all { "Ver menos".to_owned() } else { format!("Ver mais ({})", total - base) };
    if button(ui, &label, false, acc).clicked() {
        ui.ctx().data_mut(|d| d.insert_temp(id, !all));
    }
}

fn list(ui: &mut Ui, acc: Accent, rows: Vec<Box<dyn FnOnce(&mut Ui) + '_>>) {
    let resp = Frame::new()
        .fill(theme::GLASS)
        .stroke(Stroke::new(1.0, theme::LINE))
        .corner_radius(CornerRadius::same(theme::R_SM))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            for (i, row) in rows.into_iter().enumerate() {
                if i > 0 {
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                    ui.painter().rect_filled(r, 0.0, theme::alpha(acc.main, 0.14));
                }
                Frame::new().inner_margin(Margin::symmetric(16, 10)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 4.0;
                    row(ui);
                });
            }
        })
        .response;
    brackets(ui, resp.rect, acc.main);
}

/// One item line: responsive layout (pills, title, sub-line, and action button).
fn item_line(ui: &mut Ui, it: &Item, acc: Accent, sub: &str, sub_color: Color32) {
    let narrow = ui.available_width() < 560.0;
    if narrow {
        ui.horizontal_wrapped(|ui| {
            type_pill(ui, &it.kind, acc);
            id_link(ui, it.id, &it.url, acc);
            if it.tags.iter().any(|t| t.eq_ignore_ascii_case("IMPEDITIVO")) {
                danger_pill(ui, "IMPEDITIVO");
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                start_button(ui, it.id, false, acc);
            });
        });
        ui.add(egui::Label::new(RichText::new(&it.title).strong().color(theme::BRIGHT)).wrap());
        if !sub.is_empty() {
            ui.add(egui::Label::new(RichText::new(sub).small().color(sub_color)).truncate());
        }
        return;
    }
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(vec2(190.0, 24.0), Layout::left_to_right(Align::Center), |ui| {
            type_pill(ui, &it.kind, acc);
            id_link(ui, it.id, &it.url, acc);
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            start_button(ui, it.id, false, acc);
            ui.add_space(8.0);
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                ui.horizontal_wrapped(|ui| {
                    if it.tags.iter().any(|t| t.eq_ignore_ascii_case("IMPEDITIVO")) {
                        danger_pill(ui, "IMPEDITIVO");
                    }
                    ui.add(egui::Label::new(RichText::new(&it.title).strong().color(theme::BRIGHT)).truncate());
                });
                if !sub.is_empty() {
                    ui.add(egui::Label::new(RichText::new(sub).small().color(sub_color)).truncate());
                }
            });
        });
    });
}

fn task_table(ui: &mut Ui, tasks: &[Task], acc: Accent) {
    if tasks.is_empty() {
        ui.label(RichText::new("Sem tarefas criadas.").color(theme::FAINT));
        return;
    }
    Frame::new().fill(theme::alpha(Color32::BLACK, 0.25)).stroke(Stroke::new(1.0, theme::LINE)).corner_radius(CornerRadius::same(2)).inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::Grid::new(ui.next_auto_id()).num_columns(4).spacing([16.0, 8.0]).show(ui, |ui| {
            for t in tasks {
                match &t.side {
                    Some(s) => side_pill(ui, s, acc),
                    None => {
                        ui.label("—");
                    }
                }
                ui.horizontal(|ui| {
                    id_link(ui, t.id, &t.url, acc);
                    ui.label(&t.title);
                });
                ui.label(RichText::new(t.state.to_string()).font(display(12.0)).color(if t.state == "Done" { theme::GREEN } else { theme::MUTED }));
                ui.label(RichText::new(format!("est {} · feito {}", num(t.estimate), num(t.work_done))).monospace().color(theme::MUTED));
                ui.end_row();
            }
        });
    });
}

/// The full card of each item being worked on (with the QA comments of those sent back and their tasks).
fn now_panels(ui: &mut Ui, d: &Dashboard, items: &[&Item], acc: Accent) {
    let back = items.iter().filter(|i| i.back.is_some()).count();
    if back > 0 {
        hint(ui, &format!("{back} {} pelo QA. Lê os comentários antes de pegar neles.", if back > 1 { "itens foram devolvidos" } else { "item foi devolvido" }), true, acc);
        ui.add_space(8.0);
    }
    for it in items.iter().copied() {
        hud_panel(ui, acc, it.back.is_some(), |ui| {
            ui.horizontal_wrapped(|ui| {
                type_pill(ui, &it.kind, acc);
                id_link(ui, it.id, &it.url, acc);
                column_pill(ui, &it.column, acc);
                for t in it.tags.iter().filter(|t| t.eq_ignore_ascii_case("FRONT") || t.eq_ignore_ascii_case("BACK")) {
                    side_pill(ui, t, acc);
                }
                if it.owner.is_none() {
                    warn_pill(ui, "Sem dono");
                }
                if !it.in_sprint {
                    warn_pill(ui, &format!("Fora do {}", d.sprint.name));
                }
                if let Some(e) = it.effort {
                    side_pill(ui, &format!("Effort {}", num(Some(e))), acc);
                }
                if let Some(p) = it.priority {
                    side_pill(ui, &format!("P{p}"), acc);
                }
            });
            ui.label(RichText::new(&it.title).size(theme::size::CARD).strong().color(theme::BRIGHT));
            ui.label(RichText::new(format!("{}Alterado {}", it.created_by.as_ref().map(|c| format!("Criado por {c}   ")).unwrap_or_default(), when(&it.changed_at))).small().color(theme::MUTED));
            if let Some(b) = &it.back {
                ui.add_space(6.0);
                Frame::new().fill(theme::alpha(theme::AMBER, 0.1)).stroke(Stroke::new(1.0, theme::alpha(theme::AMBER, 0.42))).corner_radius(CornerRadius::same(theme::R_SM)).inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Voltou para trás").font(display(13.0)).color(theme::AMBER));
                        ui.label(RichText::new(format!("{} → {}", b.from, b.to)).monospace());
                        ui.label(RichText::new(format!("{} · {}", b.by, when(&b.at))).color(theme::MUTED));
                    });
                    if b.comments.is_empty() {
                        ui.label(RichText::new("Sem comentários desde então: vê a descrição no Azure DevOps.").color(theme::MUTED));
                    }
                    for c in &b.comments {
                        ui.separator();
                        ui.label(RichText::new(format!("{} · {}", c.by, when(&c.at))).monospace().small().color(theme::MUTED));
                        if !c.text.is_empty() {
                            ui.label(&c.text);
                        }
                        if !c.images.is_empty() && button(ui, &format!("{} imagem{} no Azure DevOps", c.images.len(), if c.images.len() > 1 { "ns" } else { "" }), false, acc).clicked() {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(&it.url));
                        }
                    }
                });
            } else if let Some(c) = &it.last_comment {
                let text: String = c.text.chars().take(220).collect();
                ui.label(RichText::new(format!("Último comentário: {} ({}): {}", c.by, when(&c.at), if text.is_empty() { "(imagem)".into() } else { text })).color(theme::MUTED));
            }
            ui.add_space(6.0);
            task_table(ui, &it.tasks, acc);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                start_button(ui, it.id, true, acc);
                if let Some(cmd) = crate::profile::skill_command() {
                    if button(ui, "Copiar comando", false, acc).clicked() {
                        ui.ctx().copy_text(format!("{cmd} pega no {}", it.id));
                    }
                }
                if button(ui, "Abrir no Azure DevOps", false, acc).clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(&it.url));
                }
            });
        });
        ui.add_space(12.0);
    }
}

fn review(ui: &mut Ui, d: &Dashboard, acc: Accent) {
    if d.review.is_empty() {
        quiet(ui, "Nada à espera de revisão ou QA. Quando tiveres itens em Code Review ou To Test aparecem aqui.", acc);
        return;
    }
    for group in ["Code Review", "Testing", "To Test"] {
        let items: Vec<&Item> = d.review.iter().filter(|i| i.column == group).collect();
        if items.is_empty() {
            continue;
        }
        section_label(ui, &format!("{group} · {}", items.len()), column_color(group, acc), acc);
        list(
            ui,
            acc,
            items
                .iter()
                .map(|it| -> Box<dyn FnOnce(&mut Ui)> {
                    let sub = match &it.last_comment {
                        Some(c) => format!("{} ({}): {}", c.by, when(&c.at), if c.text.is_empty() { "(imagem)" } else { &c.text }),
                        None => format!("Alterado {}", when(&it.changed_at)),
                    };
                    Box::new(move |ui| item_line(ui, it, acc, &sub, theme::MUTED))
                })
                .collect(),
        );
        ui.add_space(8.0);
    }
}

/// "Effort 3 · P2 · Major · por Ana": the line under a Refined item.
fn refined_sub(it: &Item) -> String {
    let mut parts = vec![it.effort.map(|e| format!("Effort {}", num(Some(e)))).unwrap_or_else(|| "Sem effort".into())];
    if let Some(p) = it.priority {
        parts.push(format!("P{p}"));
    }
    if let Some(s) = &it.severity {
        parts.push(s.clone());
    }
    if let Some(c) = &it.created_by {
        parts.push(format!("por {c}"));
    }
    parts.join(" · ")
}

/// The sections of the "Tarefas" page (the board): what the chips at the top filter.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Section {
    #[default]
    All,
    Mine,
    Doing,
    Free,
    Review,
    Hours,
}

/// Sort order on the Tarefas page.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum WorkSort {
    #[default]
    Board,
    Priority,
    Severity,
    Effort,
    Changed,
    Id,
    Title,
}

impl WorkSort {
    fn label(self) -> &'static str {
        match self {
            Self::Board => "Ordem: Board",
            Self::Priority => "Ordem: Prioridade",
            Self::Severity => "Ordem: Severidade",
            Self::Effort => "Ordem: Effort",
            Self::Changed => "Ordem: Alterado",
            Self::Id => "Ordem: ID",
            Self::Title => "Ordem: Título",
        }
    }
    fn next(self) -> Self {
        match self {
            Self::Board => Self::Priority,
            Self::Priority => Self::Severity,
            Self::Severity => Self::Effort,
            Self::Effort => Self::Changed,
            Self::Changed => Self::Id,
            Self::Id => Self::Title,
            Self::Title => Self::Board,
        }
    }
}

fn sev_rank(s: Option<&str>) -> u8 {
    match s.and_then(|x| x.bytes().next()) {
        Some(b'1') => 1,
        Some(b'2') => 2,
        Some(b'3') => 3,
        Some(b'4') => 4,
        _ => 9,
    }
}

fn filter_sort_items<'a>(items: impl Iterator<Item = &'a Item>, st: &HoursUi) -> Vec<&'a Item> {
    let words: Vec<String> = st.search.to_lowercase().split_whitespace().map(|w| w.trim_start_matches('#').to_owned()).filter(|w| !w.is_empty()).collect();
    let mut out: Vec<&'a Item> = items
        .filter(|it| st.types.is_empty() || st.types.iter().any(|t| t == &it.kind))
        .filter(|it| {
            if words.is_empty() {
                return true;
            }
            let hay = format!(
                "{} {} {} {} {} {} {}",
                it.id,
                it.kind,
                it.title,
                it.column,
                it.owner.as_deref().unwrap_or(""),
                it.severity.as_deref().unwrap_or(""),
                it.tags.join(" ")
            )
            .to_lowercase();
            words.iter().all(|w| hay.contains(w))
        })
        .collect();
    if st.sort != WorkSort::Board {
        out.sort_by(|a, b| {
            let ord = match st.sort {
                WorkSort::Board => std::cmp::Ordering::Equal,
                WorkSort::Priority => a.priority.unwrap_or(99).cmp(&b.priority.unwrap_or(99)).then_with(|| sev_rank(a.severity.as_deref()).cmp(&sev_rank(b.severity.as_deref()))).then_with(|| a.id.cmp(&b.id)),
                WorkSort::Severity => sev_rank(a.severity.as_deref()).cmp(&sev_rank(b.severity.as_deref())).then_with(|| a.priority.unwrap_or(99).cmp(&b.priority.unwrap_or(99))).then_with(|| a.id.cmp(&b.id)),
                WorkSort::Effort => a.effort.unwrap_or(-1.0).total_cmp(&b.effort.unwrap_or(-1.0)).then_with(|| a.id.cmp(&b.id)),
                WorkSort::Changed => a.changed_at.cmp(&b.changed_at),
                WorkSort::Id => a.id.cmp(&b.id),
                WorkSort::Title => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
            };
            if st.sort_desc { ord.reverse() } else { ord }
        });
    }
    out
}

/// "Tarefas": everything on the board in one page, in sections: Refined assigned to me, what I am doing now, what is free
/// to pick up (Planned in the sprint, or Refined outside it), Revisão e QA and Horas do sprint.
pub fn work(ui: &mut Ui, d: &Dashboard, acc: Accent, st: &mut HoursUi, board: &crate::board::Board) {
    // The column of what I am doing is the first of the board's `working` (the pack decides the names).
    let doing_col = crate::profile::board().and_then(|b| b.working.first().cloned()).unwrap_or_else(|| "In Progress".into());
    let doing_all: Vec<&Item> = d.now.iter().filter(|i| i.owner.is_some() && (i.column == doing_col || i.back.is_some())).collect();
    let planned_mine_all: Vec<&Item> = d.now.iter().filter(|i| i.owner.is_some() && i.column != doing_col && i.back.is_none()).collect();
    let free_planned_all: Vec<&Item> = d.now.iter().filter(|i| i.owner.is_none()).collect();
    let free_n_all = free_planned_all.len() + d.refined.len();
    let flagged = d.tasks.iter().filter(|t| !task_flags(t).is_empty()).count();

    ui.set_max_width(ui.available_width() - 14.0);
    // The numbers on top are also the filter: click one to open that section alone, click it again to see the board.
    let est: f64 = d.tasks.iter().filter_map(|t| t.estimate).sum();
    let done: f64 = d.tasks.iter().filter_map(|t| t.work_done).sum();
    let back = d.now.iter().filter(|i| i.back.is_some()).count();
    let tiles = [
        (Section::Mine, "Refined meus", d.mine_refined.len().to_string(), String::new(), false),
        (Section::Doing, "A fazer", (doing_all.len() + planned_mine_all.len()).to_string(), if back > 0 { format!("{back} devolvido{} pelo QA", if back > 1 { "s" } else { "" }) } else { format!("{} em curso", doing_all.len()) }, back > 0),
        (Section::Free, "Livres", free_n_all.to_string(), format!("{} Planned · {} Refined", free_planned_all.len(), d.refined.len()), false),
        (Section::Review, "Revisão e QA", d.review.len().to_string(), String::new(), false),
        (Section::Hours, "Horas", if flagged > 0 { flagged.to_string() } else { "ok".into() }, format!("{} h de {} h", num(Some(done)), num(Some(est))), flagged > 0),
    ];
    let tile_cols = if ui.available_width() > 900.0 { 5 } else if ui.available_width() > 540.0 { 3 } else { 2 };
    for row in tiles.chunks(tile_cols) {
        ui.columns(row.len(), |cols| {
            for (col, (s, label, value, sub, warn)) in cols.iter_mut().zip(row) {
                if stat_tile(col, acc, label, value, sub, *warn, st.section == *s).clicked() {
                    st.section = if st.section == *s { Section::All } else { *s };
                }
            }
        });
        ui.add_space(6.0);
    }

    // Search + Type chips + Sort toolbar (Ctrl+K focuses search).
    if st.section != Section::Hours {
        let search_id = egui::Id::new("work-search");
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::K)) {
            ui.memory_mut(|m| m.request_focus(search_id));
        }
        let search_w = (ui.available_width() - 340.0).clamp(150.0, 380.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Pesquisar").small().color(theme::MUTED));
            ui.add(egui::TextEdit::singleline(&mut st.search).id(search_id).hint_text("Ctrl+K · #id, título, tag, dev…").desired_width(search_w));
            if !st.search.is_empty() && button(ui, "Limpar", false, acc).clicked() {
                st.search.clear();
            }
            if button(ui, st.sort.label(), st.sort != WorkSort::Board, acc).on_hover_text("Alternar critério de ordenação").clicked() {
                st.sort = st.sort.next();
                st.sort_desc = matches!(st.sort, WorkSort::Effort | WorkSort::Changed | WorkSort::Id);
            }
            if st.sort != WorkSort::Board && button(ui, if st.sort_desc { "↓" } else { "↑" }, false, acc).on_hover_text("Inverter ordem").clicked() {
                st.sort_desc = !st.sort_desc;
            }
        });
        ui.add_space(4.0);
        let mut all_kinds: Vec<String> = d
            .mine_refined
            .iter()
            .chain(d.now.iter())
            .chain(d.refined.iter())
            .chain(d.review.iter())
            .map(|i| i.kind.clone())
            .collect();
        all_kinds.sort();
        all_kinds.dedup();
        if all_kinds.len() > 1 {
            ui.horizontal_wrapped(|ui| {
                if button(ui, "Todos os tipos", st.types.is_empty(), acc).clicked() {
                    st.types.clear();
                }
                for k in &all_kinds {
                    let on = st.types.contains(k);
                    let short = match k.as_str() {
                        "Product Backlog Item" => "PBI",
                        "Change Request" => "CR",
                        other => other,
                    };
                    if button(ui, short, on, acc).clicked() {
                        match st.types.iter().position(|x| x == k) {
                            Some(i) => { st.types.remove(i); }
                            None => st.types.push(k.clone()),
                        }
                    }
                }
            });
            ui.add_space(6.0);
        }
    }

    let mine_refined = filter_sort_items(d.mine_refined.iter(), st);
    let doing = filter_sort_items(doing_all.iter().copied(), st);
    let planned_mine = filter_sort_items(planned_mine_all.iter().copied(), st);
    let free_planned = filter_sort_items(free_planned_all.iter().copied(), st);
    let refined_free = filter_sort_items(d.refined.iter(), st);
    let review_filtered = filter_sort_items(d.review.iter(), st);
    let free_n = free_planned.len() + refined_free.len();

    ui.add_space(8.0);
    if st.section == Section::All {
        let cols_n = if ui.available_width() > 1150.0 { 4 } else if ui.available_width() > 700.0 { 2 } else { 1 };
        let mine: Vec<(&Item, String, bool)> = mine_refined.iter().map(|it| (*it, refined_sub(it), false)).collect();
        let now_cards: Vec<(&Item, String, bool)> = doing
            .iter()
            .chain(planned_mine.iter())
            .map(|it| match &it.back {
                Some(b) => (*it, format!("Devolvido pelo QA ({}, {})", b.by, when(&b.at)), true),
                None => (*it, it.column.clone(), false),
            })
            .collect();
        let free: Vec<(&Item, String, bool)> = free_planned
            .iter()
            .map(|it| (*it, format!("{} · sem dono", it.column), false))
            .chain(refined_free.iter().map(|it| (*it, format!("{}{} · {}", it.column, if it.in_sprint { String::new() } else { " · fora do sprint".to_owned() }, refined_sub(it)), false)))
            .collect();
        let rev: Vec<(&Item, String, bool)> = review_filtered
            .iter()
            .map(|it| (*it, format!("{} · {}", it.column, it.last_comment.as_ref().map(|c| format!("{}: {}", c.by, if c.text.is_empty() { "(imagem)" } else { &c.text })).unwrap_or_else(|| format!("alterado {}", when(&it.changed_at)))), false))
            .collect();
        let groups: [(&str, &Vec<(&Item, String, bool)>); 4] = [("Refined meus", &mine), ("A fazer agora", &now_cards), ("Livres para pegar", &free), ("Revisão e QA", &rev)];
        for row in groups.chunks(cols_n) {
            ui.columns(cols_n, |cols| {
                for (col, (title, cards)) in cols.iter_mut().zip(row) {
                    board_column(col, acc, title, cards);
                }
            });
            ui.add_space(14.0);
        }
        return;
    }
    let show = |s: Section| st.section == s;

    if show(Section::Mine) {
        section_label(ui, &format!("Atribuídas a mim em Refined · {}", mine_refined.len()), acc.main, acc);
        if mine_refined.is_empty() {
            quiet(ui, "Nenhum item refinado com estes filtros.", acc);
        } else {
            list(ui, acc, mine_refined.iter().map(|it| -> Box<dyn FnOnce(&mut Ui)> { let sub = refined_sub(it); Box::new(move |ui| item_line(ui, it, acc, &sub, theme::MUTED)) }).collect());
        }
        ui.add_space(14.0);
    }
    if show(Section::Doing) {
        section_label(ui, &format!("A fazer agora · {}", doing.len()), acc.main, acc);
        if doing.is_empty() {
            quiet(ui, "Nada em In Progress com estes filtros.", acc);
        } else {
            now_panels(ui, d, &doing, acc);
        }
        if !planned_mine.is_empty() {
            section_label(ui, &format!("Planeadas para mim · {}", planned_mine.len()), acc.main, acc);
            list(ui, acc, planned_mine.iter().map(|it| -> Box<dyn FnOnce(&mut Ui)> { Box::new(move |ui| item_line(ui, it, acc, &it.column, theme::MUTED)) }).collect());
        }
        ui.add_space(14.0);
    }
    if show(Section::Free) {
        section_label(ui, &format!("Livres para pegar · {free_n}"), acc.main, acc);
        if !doing.is_empty() || !planned_mine.is_empty() {
            hint(ui, &format!("Ainda tens {} {} em curso ou planeados; o resto só entra depois.", doing.len() + planned_mine.len(), if doing.len() + planned_mine.len() > 1 { "itens" } else { "item" }), false, acc);
            ui.add_space(8.0);
        }
        if free_n == 0 {
            quiet(ui, "Nada livre com estes filtros.", acc);
        } else {
            let rows: Vec<Box<dyn FnOnce(&mut Ui) + '_>> = free_planned
                .iter()
                .map(|it| -> Box<dyn FnOnce(&mut Ui)> { Box::new(move |ui| item_line(ui, it, acc, &format!("{} · {} · sem dono", it.column, d.sprint.name), theme::MUTED)) })
                .chain(refined_free.iter().map(|it| -> Box<dyn FnOnce(&mut Ui)> {
                    let sub = format!("{}{} · {}", it.column, if it.in_sprint { String::new() } else { format!(" · fora do {}", d.sprint.name) }, refined_sub(it));
                    Box::new(move |ui| item_line(ui, it, acc, &sub, theme::MUTED))
                }))
                .collect();
            list(ui, acc, rows);
        }
        ui.add_space(14.0);
    }
    if show(Section::Review) {
        section_label(ui, &format!("Revisão e QA · {}", review_filtered.len()), acc.main, acc);
        if review_filtered.is_empty() {
            quiet(ui, "Nada à espera de revisão ou QA com estes filtros.", acc);
        } else {
            for group in ["Code Review", "Testing", "To Test"] {
                let items: Vec<&Item> = review_filtered.iter().copied().filter(|i| i.column == group).collect();
                if items.is_empty() {
                    continue;
                }
                section_label(ui, &format!("{group} · {}", items.len()), column_color(group, acc), acc);
                list(
                    ui,
                    acc,
                    items
                        .iter()
                        .map(|it| -> Box<dyn FnOnce(&mut Ui)> {
                            let sub = match &it.last_comment {
                                Some(c) => format!("{} ({}): {}", c.by, when(&c.at), if c.text.is_empty() { "(imagem)" } else { &c.text }),
                                None => format!("Alterado {}", when(&it.changed_at)),
                            };
                            Box::new(move |ui| item_line(ui, it, acc, &sub, theme::MUTED))
                        })
                        .collect(),
                );
                ui.add_space(8.0);
            }
        }
        ui.add_space(14.0);
    }
    if show(Section::Hours) {
        section_label(ui, "Horas do sprint", acc.main, acc);
        hours(ui, d, acc, st, board);
    }
}

/// Inline form to fill a task's missing fields (Work Done, Estimate, Activity) straight in Azure DevOps.
#[derive(Default)]
pub struct HoursUi {
    /// The section chip chosen on the Tarefas page.
    pub section: Section,
    pub search: String,
    pub types: Vec<String>,
    pub sort: WorkSort,
    pub sort_desc: bool,
    inputs: std::collections::HashMap<i64, (String, String, bool)>,
    status: std::sync::Arc<std::sync::Mutex<std::collections::HashMap<i64, (bool, String)>>>,
}

fn fix_row(ui: &mut Ui, t: &Task, fix: &mut HoursUi, board: &crate::board::Board, acc: Accent) {
    let flags = task_flags(t);
    let needs_done = flags.contains(&"Done sem Work Done");
    let needs_est = flags.contains(&"Sem estimativa");
    let needs_act = flags.contains(&"Sem Activity");
    let (est, wd, dev) = fix.inputs.entry(t.id).or_insert_with(|| (String::new(), String::new(), true));
    hud_panel(ui, acc, true, |ui| {
        ui.horizontal_wrapped(|ui| {
            id_link(ui, t.id, &t.url, acc);
            ui.add(egui::Label::new(RichText::new(&t.title).strong()).truncate());
            warn_pill(ui, &flags.join(" · "));
        });
        ui.horizontal(|ui| {
            if needs_est {
                ui.label("Estimativa (h)");
                ui.add(egui::TextEdit::singleline(est).desired_width(56.0));
            }
            if needs_done {
                ui.label("Work Done (h)");
                ui.add(egui::TextEdit::singleline(wd).desired_width(56.0));
            }
            if needs_act {
                ui.checkbox(dev, "Activity = Development");
            }
            let status = fix.status.lock().unwrap().get(&t.id).cloned();
            if button(ui, "Guardar no Azure DevOps", true, acc).clicked() {
                let parse = |s: &str, need: bool| -> Result<Option<f64>, ()> {
                    if !need || s.trim().is_empty() {
                        return Ok(None);
                    }
                    match s.trim().replace(',', ".").parse::<f64>() {
                        Ok(v) if v > 0.0 && v <= 80.0 => Ok(Some(v)),
                        _ => Err(()),
                    }
                };
                match (parse(est, needs_est), parse(wd, needs_done)) {
                    (Ok(e), Ok(w)) => {
                        let mut fields: Vec<(&'static str, serde_json::Value)> = Vec::new();
                        if let Some(e) = e {
                            fields.push(("Custom.Estimate", e.into()));
                        }
                        if let Some(w) = w {
                            fields.push(("Custom.WorkDone", w.into()));
                        }
                        if needs_act && *dev {
                            fields.push(("Microsoft.VSTS.Common.Activity", "Development".into()));
                        }
                        if fields.is_empty() {
                            fix.status.lock().unwrap().insert(t.id, (false, "Preenche pelo menos um campo.".into()));
                        } else {
                            let (id, st, b) = (t.id, fix.status.clone(), board.clone());
                            std::thread::spawn(move || {
                                let r = crate::azdo::set_fields(id, &fields);
                                st.lock().unwrap().insert(id, match r {
                                    Ok(()) => (true, "Guardado.".into()),
                                    Err(e) => (false, format!("O Azure DevOps recusou: {}", e.lines().next().unwrap_or_default())),
                                });
                                b.refresh();
                            });
                        }
                    }
                    _ => {
                        fix.status.lock().unwrap().insert(t.id, (false, "Horas inválidas (entre 0 e 80).".into()));
                    }
                }
            }
            if let Some((ok, msg)) = status {
                ui.label(RichText::new(msg).color(if ok { theme::GREEN } else { theme::RED }));
            }
        });
    });
    ui.add_space(6.0);
}

fn hours(ui: &mut Ui, d: &Dashboard, acc: Accent, fix: &mut HoursUi, board: &crate::board::Board) {
    let tasks = &d.tasks;
    if tasks.is_empty() {
        quiet(ui, "Sem tarefas neste sprint. As tarefas que criares aparecem aqui com as horas.", acc);
        return;
    }
    let est: f64 = tasks.iter().filter_map(|t| t.estimate).sum();
    let done: f64 = tasks.iter().filter_map(|t| t.work_done).sum();
    let open = tasks.iter().filter(|t| t.state != "Done").count();
    let flagged: Vec<&Task> = tasks.iter().filter(|t| !task_flags(t).is_empty()).collect();
    let h_cols = if ui.available_width() > 740.0 { 4 } else { 2 };
    let h_tiles = [
        ("Estimado", num(Some(est)), " h".to_owned(), false),
        ("Work Done", num(Some(done)), " h".to_owned(), false),
        ("Tarefas abertas", open.to_string(), format!(" de {}", tasks.len()), false),
        ("Por corrigir", flagged.len().to_string(), String::new(), !flagged.is_empty()),
    ];
    for row in h_tiles.chunks(h_cols) {
        ui.columns(row.len(), |cols| {
            for (col, (label, value, small, warn)) in cols.iter_mut().zip(row) {
                let c = if *warn { theme::AMBER } else { acc.light };
                hud_panel(col, acc, *warn, |ui| {
                    ui.label(RichText::new(*label).font(display(11.5)).color(theme::MUTED));
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(counted(ui, label, value)).monospace().size(theme::size::STAT).strong().color(c));
                        ui.label(RichText::new(small.as_str()).monospace().color(theme::MUTED));
                    });
                });
            }
        });
        ui.add_space(6.0);
    }
    ui.add_space(10.0);
    if !flagged.is_empty() {
        section_label(ui, &format!("{} {} campos em falta", flagged.len(), if flagged.len() > 1 { "tarefas têm" } else { "tarefa tem" }), theme::AMBER, acc);
        for t in &flagged {
            fix_row(ui, t, fix, board, acc);
        }
        ui.add_space(10.0);
    }
    let mut groups: Vec<(Option<i64>, Vec<&Task>)> = Vec::new();
    for t in tasks {
        match groups.iter_mut().find(|(p, _)| *p == t.parent_id) {
            Some((_, v)) => v.push(t),
            None => groups.push((t.parent_id, vec![t])),
        }
    }
    let resp = Frame::new().fill(theme::GLASS).stroke(Stroke::new(1.0, theme::LINE)).corner_radius(CornerRadius::same(theme::R_SM)).inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        // Grid cells give truncating labels no width of their own: size the title column explicitly.
        let title_w = (ui.available_width() - 520.0).max(220.0);
        egui::ScrollArea::horizontal().id_salt("hours-grid-scroll").show(ui, |ui| {
        egui::Grid::new("hours").num_columns(5).spacing([18.0, 9.0]).striped(false).show(ui, |ui| {
            for h in ["LADO", "TAREFA", "ESTADO", "ESTIMATIVA", "WORK DONE"] {
                ui.label(RichText::new(h).font(display(11.5)).color(theme::MUTED));
            }
            ui.end_row();
            for (_, ts) in &groups {
                let parent = ts[0].parent.as_ref();
                let pe: f64 = ts.iter().filter_map(|t| t.estimate).sum();
                let pd: f64 = ts.iter().filter_map(|t| t.work_done).sum();
                ui.label("");
                ui.allocate_ui_with_layout(vec2(title_w, 22.0), Layout::left_to_right(Align::Center), |ui| match parent {
                    Some(p) => {
                        ui.set_width(title_w);
                        id_link(ui, p.id, &p.url, acc);
                        ui.add(egui::Label::new(RichText::new(&p.title).strong()).truncate());
                    }
                    None => {
                        ui.label(RichText::new("Sem item pai").strong());
                    }
                });
                let col = parent.map(|p| p.column.as_str()).unwrap_or("");
                ui.label(RichText::new(col).font(display(12.0)).color(column_color(col, acc)));
                ui.label(RichText::new(num(Some(pe))).monospace().strong());
                ui.label(RichText::new(num(Some(pd))).monospace().strong());
                ui.end_row();
                for t in ts {
                    match &t.side {
                        Some(s) => side_pill(ui, s, acc),
                        None => {
                            ui.label("—");
                        }
                    }
                    ui.allocate_ui_with_layout(vec2(title_w, 22.0), Layout::left_to_right(Align::Center), |ui| {
                        ui.set_width(title_w);
                        id_link(ui, t.id, &t.url, acc);
                        ui.add(egui::Label::new(&t.title).truncate());
                        let f = task_flags(t);
                        if !f.is_empty() {
                            ui.label(RichText::new(f.join(" · ")).small().color(theme::AMBER));
                        }
                    });
                    ui.label(RichText::new(t.state.to_string()).font(display(12.0)).color(if t.state == "Done" { theme::GREEN } else { theme::MUTED }));
                    ui.label(RichText::new(num(t.estimate)).monospace());
                    ui.label(RichText::new(num(t.work_done)).monospace());
                    ui.end_row();
                }
            }
        });
        });
    });
    brackets(ui, resp.response.rect, acc.main);
    let _ = short_date;
}

/// "114 h", "18", "ok": the number counts up when it first shows (and glides when it changes); the rest stays.
fn counted(ui: &Ui, salt: &str, value: &str) -> String {
    let digits: String = value.chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == ',').collect();
    let Ok(n) = digits.replace(',', ".").parse::<f64>() else { return value.to_owned() };
    let shown = crate::motion::count(ui, salt, n);
    let whole = !digits.contains(['.', ',']);
    let text = if whole { format!("{}", shown.round() as i64) } else { format!("{shown:.1}").replace('.', ",") };
    format!("{text}{}", &value[digits.len()..])
}

/// A number with its label, clickable: the tiles at the top of Tarefas.
fn stat_tile(ui: &mut Ui, acc: Accent, label: &str, value: &str, sub: &str, warn: bool, selected: bool) -> egui::Response {
    let c = if warn { theme::AMBER } else { acc.light };
    let edge = if warn { theme::alpha(theme::AMBER, 0.42) } else if selected { theme::alpha(acc.main, 0.8) } else { theme::alpha(acc.main, 0.18) };
    Frame::new()
        .fill(if selected { theme::alpha(acc.main, 0.13) } else { theme::GLASS })
        .stroke(Stroke::new(if selected { 1.5 } else { 1.0 }, edge))
        .corner_radius(CornerRadius::same(theme::R_SM))
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(66.0);
            ui.label(RichText::new(label).font(display(11.0)).color(theme::MUTED));
            ui.label(RichText::new(counted(ui, label, value)).monospace().size(theme::size::STAT).strong().color(c));
            ui.add(egui::Label::new(RichText::new(sub).small().color(theme::MUTED)).truncate());
        })
        .response
        .interact(Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// One column of the board on Tarefas: a title with its count and a compact card per item.
fn board_column(ui: &mut Ui, acc: Accent, title: &str, cards: &[(&Item, String, bool)]) {
    section_label(ui, &format!("{title} · {}", cards.len()), acc.main, acc);
    if cards.is_empty() {
        quiet(ui, "Nada aqui.", acc);
        return;
    }
    let shown = visible(ui, title, cards.len(), 8);
    for (it, sub, warn) in cards.iter().take(shown) {
        Frame::new()
            .fill(theme::GLASS)
            .stroke(Stroke::new(1.0, if *warn { theme::alpha(theme::AMBER, 0.42) } else { theme::alpha(acc.main, 0.14) }))
            .corner_radius(CornerRadius::same(theme::R_SM))
            .inner_margin(Margin::symmetric(12, 9))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    type_pill(ui, &it.kind, acc);
                    id_link(ui, it.id, &it.url, acc);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| start_button(ui, it.id, false, acc));
                });
                ui.add(egui::Label::new(RichText::new(&it.title).strong().color(theme::BRIGHT)).wrap());
                ui.add(egui::Label::new(RichText::new(sub).small().color(if *warn { theme::AMBER } else { theme::MUTED })).truncate());
                if !it.tasks.is_empty() {
                    let done = it.tasks.iter().filter(|t| t.state == "Done").count();
                    ui.add(egui::ProgressBar::new(done as f32 / it.tasks.len() as f32).desired_height(4.0).fill(acc.main));
                }
            });
        ui.add_space(6.0);
    }
    more_button(ui, title, cards.len(), 8, acc);
}
