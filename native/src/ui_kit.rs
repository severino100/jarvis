//! Shared pieces: tags, cards, section labels, buttons, relative dates.

use crate::theme::{self, Accent};
use chrono::{DateTime, Datelike, Local, Timelike};
use eframe::egui::{self, pos2, vec2, Color32, CornerRadius, FontId, Frame, Margin, Response, RichText, Sense, Stroke, Ui};

pub const MONTHS: [&str; 12] = ["jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez"];
pub const WEEKDAYS: [&str; 7] = ["segunda-feira", "terça-feira", "quarta-feira", "quinta-feira", "sexta-feira", "sábado", "domingo"];

pub fn parse(iso: &str) -> Option<DateTime<Local>> {
    DateTime::parse_from_rfc3339(iso).ok().map(|d| d.with_timezone(&Local))
}

/// "agora mesmo", "há 12 min", "hoje 09:40", "ontem 17:02", "17 nov".
pub fn when(iso: &str) -> String {
    let Some(d) = parse(iso) else { return String::new() };
    let now = Local::now();
    let mins = (now - d).num_minutes();
    if mins < 1 {
        return "agora mesmo".into();
    }
    if mins < 60 {
        return format!("há {mins} min");
    }
    let days = (now.date_naive() - d.date_naive()).num_days();
    let hm = format!("{:02}:{:02}", d.hour(), d.minute());
    match days {
        0 => format!("hoje {hm}"),
        1 => format!("ontem {hm}"),
        _ => format!("{} {}", d.day(), MONTHS[d.month0() as usize]),
    }
}

pub fn short_date(iso: &str) -> String {
    parse(iso).map(|d| format!("{:02}/{:02}", d.day(), d.month())).unwrap_or_default()
}

pub fn display(size: f32) -> FontId {
    FontId::new(size, theme::display())
}

/// Small rounded tag (type, column, side, warnings).
pub fn pill(ui: &mut Ui, text: &str, fg: Color32, fill: Color32, border: Color32) -> Response {
    Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(theme::R_PILL))
        .inner_margin(Margin::symmetric(9, 2))
        .show(ui, |ui| ui.label(RichText::new(text).size(12.0).strong().color(fg)))
        .response
}

pub fn type_pill(ui: &mut Ui, kind: &str, acc: Accent) {
    let (label, c) = match kind {
        "Bug" => ("Bug", theme::RED),
        "Improvement" => ("Improvement", Color32::from_rgb(0x4f, 0xf0, 0xe0)),
        "Product Backlog Item" => ("PBI", acc.main),
        "Change Request" => ("CR", Color32::from_rgb(0xb4, 0x9c, 0xff)),
        "Task" => ("Task", Color32::from_rgb(0x60, 0xa5, 0xfa)),
        "Test QA" => ("Test QA", theme::GREEN),
        other => (other, theme::MUTED),
    };
    pill(ui, label, c, theme::alpha(c, 0.1), theme::alpha(c, 0.35));
}

pub fn column_color(column: &str, acc: Accent) -> Color32 {
    match column {
        "In Progress" => acc.main,
        "Planned" => Color32::from_rgb(0xb4, 0x9c, 0xff),
        "Blocked" => theme::RED,
        "Code Review" => Color32::from_rgb(0x4f, 0xf0, 0xe0),
        "To Test" | "Testing" | "Done" => theme::GREEN,
        _ => theme::MUTED,
    }
}

/// Column as a status dot plus the name, no box.
pub fn column_pill(ui: &mut Ui, column: &str, acc: Accent) {
    let c = column_color(column, acc);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        diamond(ui, true, c, 3.5);
        ui.label(RichText::new(column).size(12.5).strong().color(c));
    });
}

pub fn side_pill(ui: &mut Ui, side: &str, acc: Accent) {
    pill(ui, side, theme::TEXT, theme::alpha(acc.main, 0.04), theme::alpha(acc.main, 0.14));
}

pub fn warn_pill(ui: &mut Ui, text: &str) {
    pill(ui, text, theme::AMBER, theme::alpha(theme::AMBER, 0.1), theme::alpha(theme::AMBER, 0.42));
}

pub fn danger_pill(ui: &mut Ui, text: &str) {
    pill(ui, text, theme::RED, theme::alpha(theme::RED, 0.12), theme::alpha(theme::RED, 0.45));
}

pub fn ok_pill(ui: &mut Ui, text: &str) {
    pill(ui, text, theme::GREEN, theme::alpha(theme::GREEN, 0.1), theme::alpha(theme::GREEN, 0.4));
}

/// "#8125" in the accent colour; clicking opens the item in Azure DevOps.
pub fn id_link(ui: &mut Ui, id: i64, url: &str, acc: Accent) {
    let r = ui.add(egui::Label::new(RichText::new(format!("#{id}")).monospace().strong().color(acc.main)).sense(Sense::click()));
    if r.clicked() {
        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
    }
    r.on_hover_text("Abrir no Azure DevOps");
}

/// A status dot (kept under the old name: it is called from many places). Filled, or a ring when `filled` is false.
pub fn diamond(ui: &mut Ui, filled: bool, color: Color32, d: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(d * 2.0 + 2.0, d * 2.0 + 2.0), Sense::hover());
    let c = rect.center();
    if filled {
        ui.painter().circle_filled(c, d * 0.85, color);
    } else {
        ui.painter().circle_stroke(c, d * 0.85, Stroke::new(1.4, color));
    }
}

/// A card: raised surface, neutral hairline, soft corners; `warn` tints the edge amber. It lifts a little on hover.
pub fn hud_panel(ui: &mut Ui, acc: Accent, warn: bool, add: impl FnOnce(&mut Ui)) -> Response {
    hud_panel_tone(ui, acc, if warn { "warn" } else { "" }, add)
}

/// A card with a semantic tone: `"danger"` (red), `"warn"` (amber), `"ok"` (green), or neutral.
pub fn hud_panel_tone(ui: &mut Ui, acc: Accent, tone: &str, add: impl FnOnce(&mut Ui)) -> Response {
    let (border, hover_c) = match tone {
        "danger" => (theme::alpha(theme::RED, 0.55), theme::RED),
        "warn" => (theme::alpha(theme::AMBER, 0.45), theme::AMBER),
        "ok" => (theme::alpha(theme::GREEN, 0.35), theme::GREEN),
        _ => (theme::alpha(acc.main, 0.30), acc.main),
    };
    let resp = Frame::new()
        .fill(theme::GLASS)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(theme::R))
        .inner_margin(Margin::symmetric(20, 16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // Panels inside columns inherit a justified layout, which stretches text: keep it left-aligned.
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), add);
        })
        .response;
    let over = ui.rect_contains_pointer(resp.rect);
    let h = ui.ctx().animate_bool_with_time_and_easing(resp.id.with("panel-hover"), over, 0.18, egui::emath::easing::cubic_out);
    // Glass sheen along the top edge and the HUD brackets, brighter under the pointer.
    let sheen = egui::Rect::from_min_size(resp.rect.min + vec2(1.0, 1.0), vec2(resp.rect.width() - 2.0, (resp.rect.height() * 0.4).min(46.0)));
    ui.painter().rect_filled(sheen, CornerRadius { nw: theme::R, ne: theme::R, sw: 0, se: 0 }, Color32::from_rgba_unmultiplied(255, 200, 30, 10));
    if h > 0.01 {
        ui.painter().rect_stroke(resp.rect, CornerRadius::same(theme::R), Stroke::new(1.0, theme::alpha(hover_c, 0.45 * h)), egui::StrokeKind::Inside);
    }
    brackets_len(ui, resp.rect, theme::alpha(theme::mix(hover_c, Color32::WHITE, 0.35), 0.55 + 0.4 * h), 12.0);
    resp
}

pub fn brackets(ui: &Ui, r: egui::Rect, color: Color32) {
    brackets_len(ui, r, color, 14.0);
}

/// The HUD corner brackets: four short L-shaped marks on the corners of a card.
fn brackets_len(ui: &Ui, r: egui::Rect, color: Color32, k: f32) {
    let r = r.shrink(1.5);
    let s = Stroke::new(1.3, color);
    let p = ui.painter();
    for (c, dx, dy) in [(r.left_top(), 1.0, 1.0), (r.right_top(), -1.0, 1.0), (r.left_bottom(), 1.0, -1.0), (r.right_bottom(), -1.0, -1.0)] {
        p.line_segment([c, c + vec2(k * dx, 0.0)], s);
        p.line_segment([c, c + vec2(0.0, k * dy)], s);
    }
}

/// Section header: a quiet title and a hairline to the right.
pub fn section_label(ui: &mut Ui, text: &str, color: Color32, _acc: Accent) {
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(text).size(13.5).strong().color(theme::alpha(color, 0.95)));
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 12.0), Sense::hover());
        ui.painter().line_segment([pos2(rect.left() + 6.0, rect.center().y), pos2(rect.right(), rect.center().y)], Stroke::new(1.0, theme::LINE));
    });
    ui.add_space(2.0);
}

/// Hint bar (info in accent, warning in amber).
pub fn hint(ui: &mut Ui, text: &str, warn: bool, acc: Accent) {
    let c = if warn { theme::AMBER } else { acc.main };
    Frame::new()
        .fill(theme::alpha(c, 0.09))
        .stroke(Stroke::new(1.0, theme::alpha(c, 0.30)))
        .corner_radius(CornerRadius::same(theme::R_SM))
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                diamond(ui, true, c, 4.0);
                ui.label(RichText::new(text).color(theme::TEXT));
            });
        });
}

/// Primary (filled accent) or secondary (quiet surface) button.
pub fn button(ui: &mut Ui, text: &str, primary: bool, acc: Accent) -> Response {
    let label = RichText::new(text).size(theme::size::BUTTON).strong().color(if primary { Color32::from_rgb(0x07, 0x0b, 0x12) } else { theme::TEXT });
    let b = egui::Button::new(label).corner_radius(CornerRadius::same(theme::R_SM));
    let b = if primary { b.fill(acc.main).stroke(Stroke::NONE) } else { b.fill(theme::RAISED).stroke(Stroke::new(1.0, theme::LINE)) };
    // Inside columns or full-width panels the layout stretches widgets: a button keeps its own size there.
    let r = if ui.layout().horizontal_justify() { ui.horizontal(|ui| ui.add(b)).inner } else { ui.add(b) };
    let h = crate::motion::hover(ui, &r);
    if h > 0.01 {
        // A thin ring in the accent, no glow: the hover reads as "this one", not as an effect.
        ui.painter().rect_stroke(r.rect, CornerRadius::same(theme::R_SM), Stroke::new(1.0, theme::alpha(if primary { acc.light } else { acc.main }, 0.7 * h)), egui::StrokeKind::Inside);
    }
    r
}

pub fn quiet(ui: &mut Ui, text: &str, _acc: Accent) {
    Frame::new()
        .stroke(Stroke::new(1.0, theme::LINE))
        .corner_radius(CornerRadius::same(theme::R))
        .inner_margin(Margin::symmetric(16, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(text).color(theme::MUTED));
        });
}

/// "Começar" on an item anywhere in the views: the app picks it up after the frame (see `take_start`).
pub fn start_button(ui: &mut Ui, id: i64, primary: bool, acc: Accent) {
    if button(ui, "Começar", primary, acc).on_hover_text("Abre a conversa do item, atribui-to e põe-no no sprint").clicked() {
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("jarvis-start"), id));
    }
}

pub fn take_start(ctx: &egui::Context) -> Option<i64> {
    ctx.data_mut(|d| d.remove_temp::<i64>(egui::Id::unique("jarvis-start")))
}

/// Same as `start_button`, with the wording that fits the place ("Continuar", "Pegar"…).
pub fn start_button_as(ui: &mut Ui, id: i64, label: &str, hint: &str, primary: bool, acc: Accent) {
    if button(ui, label, primary, acc).on_hover_text(hint).clicked() {
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("jarvis-start"), id));
    }
}
