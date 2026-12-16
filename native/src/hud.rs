//! Início: the full-screen HUD that replaces the side menu. A luminous ribbon orb (the voice: click it to talk), the
//! greeting, and a grid of glass cards, one per place in the app. A card opens its page; the top bar brings you back.

use crate::{motion, sysmon::Snapshot, theme};
use eframe::egui::{self, pos2, vec2, Align2, Color32, CornerRadius, FontFamily, FontId, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui};

/// What a card on the home shows: a small tag, the place's name, one line about it, a count and an alert dot.
pub struct NavCard {
    pub tag: String,
    pub title: String,
    pub detail: String,
    pub badge: Option<usize>,
    pub alert: bool,
}

/// What the person did on the home this frame.
#[derive(Default)]
pub struct Home {
    pub clicked: Option<usize>,
    pub talk: bool,
    /// Some(card) brings a live card to the front, Some(None) puts it back.
    pub front: Option<Option<usize>>,
    /// (live card, button) clicked on a card at the front.
    pub button: Option<(usize, usize)>,
    /// (live card, line) clicked on a card at the front.
    pub line: Option<(usize, usize)>,
}

/// A closed ribbon of the orb: radius wobbles with two travelling waves, each ribbon with its own phase and speed.
fn ribbon(p: &Painter, c: Pos2, r: f32, t: f32, k: usize, energy: f32, color: Color32) {
    let kf = k as f32;
    let n = 160;
    let a1 = (0.045 + 0.012 * kf) * (0.45 + 0.55 * energy);
    let a2 = (0.025 + 0.008 * ((k * 7) % 5) as f32) * (0.45 + 0.55 * energy);
    let a3 = 0.012 * (0.4 + energy);
    let w1 = 0.9 + 0.17 * kf;
    let w2 = 0.6 + 0.11 * ((k * 3) % 7) as f32;
    let m1 = 2.0 + (k % 3) as f32;
    let m2 = 4.0 + (k % 4) as f32;
    let tilt = 0.82 + 0.05 * ((k % 4) as f32);
    let rot = t * (0.07 + 0.015 * kf) * if k % 2 == 0 { 1.0 } else { -1.0 } + kf * 0.7;
    let pts: Vec<Pos2> = (0..n)
        .map(|i| {
            let th = i as f32 / n as f32 * std::f32::consts::TAU;
            let rr = r * (1.0 + a1 * (m1 * th + t * w1 + kf).sin() + a2 * (m2 * th - t * w2 + kf * 1.9).sin() + a3 * (9.0 * th + t * 1.7).sin());
            let (x, y) = (rr * (th + rot).cos(), rr * (th + rot).sin() * tilt);
            pos2(c.x + x, c.y + y)
        })
        .collect();
    p.add(Shape::closed_line(pts.clone(), Stroke::new(5.0, theme::alpha(color, 0.05))));
    p.add(Shape::closed_line(pts, Stroke::new(1.15, theme::alpha(color, 0.55 + 0.04 * kf))));
}

/// The orb: a soft halo, a dozen interlaced ribbons and a faint inner glow. `energy` 0..1 (calm → speaking).
fn orb(p: &Painter, c: Pos2, r: f32, t: f32, energy: f32, acc: theme::Accent) {
    for (k, a) in [(1.55, 0.025), (1.3, 0.035), (1.1, 0.05), (0.9, 0.06)] {
        p.circle_filled(c, r * k, theme::alpha(acc.main, a * (0.7 + 0.6 * energy)));
    }
    for k in 0..12 {
        let col = theme::mix(acc.main, acc.light, (k % 4) as f32 / 5.0);
        ribbon(p, c, r * (0.74 + 0.045 * (k % 6) as f32), t, k, energy, col);
    }
    p.circle_stroke(c, r * 1.12, Stroke::new(1.0, theme::alpha(acc.light, 0.12)));
    p.circle_filled(c, r * 0.18, theme::alpha(acc.light, 0.05 + 0.05 * energy));
}

/// Blueprint grid with a slow glow from the middle and a vignette.
fn backdrop(p: &Painter, rect: Rect, acc: theme::Accent, orb_c: Pos2) {
    p.rect_filled(rect, 0.0, theme::BG);
    let diag = rect.size().length();
    for (k, a) in [(0.62, 0.025), (0.5, 0.03), (0.38, 0.04), (0.26, 0.05), (0.15, 0.06)] {
        p.circle_filled(orb_c, diag * k * 0.55, theme::alpha(acc.main, a));
    }
    let step = 34.0;
    let line = Stroke::new(1.0, theme::alpha(acc.main, 0.07));
    let mut x = rect.left() + (rect.width() % step) / 2.0;
    while x <= rect.right() {
        p.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], line);
        x += step;
    }
    let mut y = rect.top() + (rect.height() % step) / 2.0;
    while y <= rect.bottom() {
        p.line_segment([pos2(rect.left(), y), pos2(rect.right(), y)], line);
        y += step;
    }
    // Edge vignette: dark bands that fade in towards the borders.
    let edge = rect.width().min(rect.height()) * 0.22;
    for i in 0..12 {
        let f = i as f32 / 12.0;
        let a = ((1.0 - f) * (1.0 - f) * 0.55 * 255.0) as u8;
        let col = Color32::from_rgba_unmultiplied(0, 0, 0, a);
        let d = edge / 12.0;
        let o = d * i as f32;
        p.rect_filled(Rect::from_min_max(pos2(rect.left(), rect.top() + o), pos2(rect.left() + o + d, rect.bottom() - o)), 0.0, col);
        p.rect_filled(Rect::from_min_max(pos2(rect.right() - o - d, rect.top() + o), pos2(rect.right(), rect.bottom() - o)), 0.0, col);
        p.rect_filled(Rect::from_min_max(pos2(rect.left() + o, rect.top()), pos2(rect.right() - o, rect.top() + o + d)), 0.0, col);
        p.rect_filled(Rect::from_min_max(pos2(rect.left() + o, rect.bottom() - o - d), pos2(rect.right() - o, rect.bottom())), 0.0, col);
    }
}

/// The quiet version of the backdrop behind every page: the blueprint grid and a cool glow from the top.
pub fn page_backdrop(p: &Painter, rect: Rect, acc: theme::Accent) {
    for (k, a) in [(0.9, 0.018), (0.6, 0.022), (0.35, 0.03)] {
        p.circle_filled(pos2(rect.center().x, rect.top() - rect.height() * 0.1), rect.width().max(rect.height()) * k * 0.6, theme::alpha(acc.main, a));
    }
    let step = 38.0;
    let line = Stroke::new(1.0, theme::alpha(acc.main, 0.045));
    let mut x = rect.left();
    while x <= rect.right() {
        p.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], line);
        x += step;
    }
    let mut y = rect.top();
    while y <= rect.bottom() {
        p.line_segment([pos2(rect.left(), y), pos2(rect.right(), y)], line);
        y += step;
    }
}

fn spaced(s: &str) -> String {
    s.chars().map(|c| c.to_string()).collect::<Vec<_>>().join("\u{200A}\u{200A}")
}

/// Corner brackets, the HUD signature of a card.
fn brackets(p: &Painter, r: Rect, len: f32, stroke: Stroke) {
    for (corner, dx, dy) in [(r.left_top(), 1.0, 1.0), (r.right_top(), -1.0, 1.0), (r.left_bottom(), 1.0, -1.0), (r.right_bottom(), -1.0, -1.0)] {
        p.line_segment([corner, corner + vec2(len * dx, 0.0)], stroke);
        p.line_segment([corner, corner + vec2(0.0, len * dy)], stroke);
    }
}

/// One glass card. `h` 0..1 is the hover, `a` 0..1 the arrival (fade and rise); `compact` is the small docked form.
fn nav_card(ui: &Ui, rect: Rect, c: &NavCard, acc: theme::Accent, h: f32, a: f32, compact: bool) {
    let p = ui.painter();
    let col = if c.alert { theme::AMBER } else { acc.main };
    let rad = CornerRadius::same(12);
    for (grow, al) in [(10.0, 0.03), (5.0, 0.06)] {
        p.rect_filled(rect.expand(grow * (0.35 + h)), CornerRadius::same(18), theme::alpha(col, al * a * (0.4 + h)));
    }
    p.rect_filled(rect, rad, Color32::from_rgba_unmultiplied(14, 13, 8, (232.0 * a) as u8));
    p.rect_filled(Rect::from_min_size(rect.min, vec2(rect.width(), rect.height() * 0.42)), rad, Color32::from_rgba_unmultiplied(255, 200, 30, ((16.0 + 14.0 * h) * a) as u8));
    p.rect_stroke(rect, rad, Stroke::new(1.0, theme::alpha(col, (0.35 + 0.5 * h) * a)), StrokeKind::Inside);
    brackets(p, rect.shrink(2.0), if compact { 8.0 } else { 13.0 }, Stroke::new(1.4, theme::alpha(theme::mix(col, Color32::WHITE, 0.4), (0.7 + 0.3 * h) * a)));
    let q = p.with_clip_rect(rect);
    let pad = if compact { 12.0 } else { 18.0 };
    let isz = if compact { 14.0 } else { 20.0 };
    let ic = Rect::from_min_size(pos2(rect.left() + pad, rect.top() + if compact { 10.0 } else { 14.0 }), vec2(isz, isz));
    q.rect_stroke(ic, CornerRadius::same(4), Stroke::new(1.0, theme::alpha(col, 0.7 * a)), StrokeKind::Inside);
    q.circle_filled(ic.center(), isz * 0.15, theme::alpha(col, a));
    if !compact {
        q.text(pos2(ic.right() + 8.0, ic.center().y), Align2::LEFT_CENTER, &c.tag, FontId::new(if compact { 8.5 } else { 10.0 }, FontFamily::Monospace), theme::alpha(theme::mix(col, Color32::WHITE, 0.35), 0.85 * a));
    }
    let mut right = rect.right() - pad;
    if let Some(n) = c.badge {
        let text = n.to_string();
        let w = 18.0 + 7.0 * text.len() as f32;
        let b = Rect::from_min_size(pos2(right - w, ic.center().y - 10.0), vec2(w, 20.0));
        q.rect_filled(b, CornerRadius::same(theme::R_PILL), theme::alpha(col, 0.22 * a));
        q.rect_stroke(b, CornerRadius::same(theme::R_PILL), Stroke::new(1.0, theme::alpha(col, 0.6 * a)), StrokeKind::Inside);
        q.text(b.center(), Align2::CENTER_CENTER, text, FontId::new(11.5, FontFamily::Proportional), theme::alpha(Color32::WHITE, a));
        right = b.left() - 8.0;
    }
    if c.alert {
        q.circle_filled(pos2(right - 4.0, ic.center().y), 3.6, theme::alpha(theme::AMBER, a));
    }
    let r = q.text(pos2(rect.left() + pad, ic.bottom() + if compact { 6.0 } else { 12.0 }), Align2::LEFT_TOP, &c.title, FontId::new(if compact { 14.5 } else { 21.0 }, theme::display()), theme::alpha(Color32::WHITE, a));
    if !compact {
        let g = q.layout(c.detail.clone(), FontId::new(12.5, FontFamily::Proportional), theme::alpha(theme::MUTED, a), rect.width() - pad * 2.0);
        q.galley(pos2(rect.left() + pad, r.bottom() + 6.0), g, Color32::WHITE);
    }
}

/// A telemetry panel on the side: a title, then rows of label / bar / value.
fn side_panel(p: &Painter, rect: Rect, acc: theme::Accent, title: &str, rows: &[(&str, f32, String)], alpha: f32) {
    p.rect_filled(rect, CornerRadius::same(9), Color32::from_rgba_unmultiplied(14, 13, 8, (200.0 * alpha) as u8));
    p.rect_stroke(rect, CornerRadius::same(9), Stroke::new(1.0, theme::alpha(acc.main, 0.45 * alpha)), StrokeKind::Inside);
    brackets(p, rect.shrink(2.0), 9.0, Stroke::new(1.2, theme::alpha(acc.light, 0.8 * alpha)));
    p.text(rect.left_top() + vec2(14.0, 12.0), Align2::LEFT_TOP, title, FontId::new(9.5, FontFamily::Monospace), theme::alpha(acc.light, 0.9 * alpha));
    let mut y = rect.top() + 36.0;
    for (label, v, val) in rows {
        p.text(pos2(rect.left() + 14.0, y), Align2::LEFT_TOP, *label, FontId::new(9.5, FontFamily::Monospace), theme::alpha(theme::MUTED, alpha));
        p.text(pos2(rect.right() - 14.0, y), Align2::RIGHT_TOP, val, FontId::new(9.5, FontFamily::Monospace), theme::alpha(theme::TEXT, alpha));
        let bar = Rect::from_min_size(pos2(rect.left() + 14.0, y + 15.0), vec2(rect.width() - 28.0, 4.0));
        p.rect_filled(bar, CornerRadius::same(2), theme::alpha(acc.main, 0.14 * alpha));
        p.rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * v.clamp(0.0, 1.0), 4.0)), CornerRadius::same(2), theme::alpha(acc.light, 0.9 * alpha));
        y += 32.0;
    }
}

/// The first level, as in the video: the orb takes the screen, the few main cards sit in a row underneath and the
/// telemetry panels flank the orb. The cards arrive one after the other; "Ver mais" is the last one.
#[allow(clippy::too_many_arguments)]
pub fn row_home(ui: &mut Ui, acc: theme::Accent, t: f32, since: f32, energy: f32, status: &str, greeting: &str, sub: &str, items: &[NavCard], live: &[LiveCard], front: Option<usize>, sys: &Snapshot, caption: Option<&str>) -> Home {
    let mut out = Home::default();
    let full = ui.max_rect();
    let w = full.width();
    let ch = 118.0;
    let row_top = full.bottom() - ch - 78.0;
    let area_h = (row_top - full.top() - 10.0).max(160.0);
    let orb_r = (area_h * 0.40).min(w * 0.26);
    let orb_c = pos2(full.center().x, full.top() + area_h * 0.46 + 8.0);
    let clip = ui.painter().with_clip_rect(full);
    backdrop(&clip, full, acc, orb_c);
    let pulse = motion::ease_out(since / 1.1);
    let energy = energy.max(1.0 - pulse);
    let lc = if energy > 0.3 { acc.light } else { theme::mix(acc.main, theme::MUTED, 0.3) };
    let top = full.top() + 16.0;
    clip.text(pos2(full.center().x, top), Align2::CENTER_CENTER, "J.A.R.V.I.S", FontId::new(9.5, FontFamily::Monospace), theme::alpha(acc.light, 0.45));
    let r = clip.text(pos2(full.center().x, top + 20.0), Align2::CENTER_TOP, spaced(status), FontId::new(15.0, theme::display()), lc);
    let mut x = r.left() - 14.0;
    while x < r.right() + 14.0 {
        clip.circle_filled(pos2(x, r.bottom() + 8.0), 0.9, theme::alpha(acc.main, 0.55));
        x += 5.0;
    }
    orb(&clip, orb_c, orb_r, t, energy, acc);
    if pulse < 1.0 {
        clip.circle_stroke(orb_c, orb_r * (1.05 + 1.3 * pulse), Stroke::new(2.0, theme::alpha(acc.light, 0.55 * (1.0 - pulse))));
    }
    let hit = ui.interact(Rect::from_center_size(orb_c, vec2(orb_r * 2.0, orb_r * 2.0)), egui::Id::unique("home-orb"), Sense::click());
    if hit.clicked() {
        out.talk = true;
    }
    hit.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Falar com o Jarvis (Ctrl+Alt+J)");
    if caption.is_none() {
    clip.text(pos2(full.center().x, row_top - 30.0), Align2::CENTER_BOTTOM, greeting, FontId::new(24.0, theme::display()), theme::alpha(Color32::WHITE, 0.95));
    clip.text(pos2(full.center().x, row_top - 10.0), Align2::CENTER_BOTTOM, sub, FontId::new(12.0, FontFamily::Monospace), theme::alpha(theme::MUTED, 0.95));
    }

    // Live cards around the orb (two on each side); one can be brought to the front, in front of the orb.
    let live_w = (w / 2.0 - orb_r - 48.0).clamp(0.0, 270.0);
    if live_w >= 190.0 && !live.is_empty() {
        let (lh, gap_y) = (158.0, 14.0);
        let rows = (((area_h - 16.0) / (lh + gap_y)).floor() as usize).clamp(1, 4);
        let y0 = full.top() + 56.0 + ((area_h - 56.0 - rows as f32 * (lh + gap_y) + gap_y) / 2.0).max(0.0);
        let big = Rect::from_center_size(orb_c + vec2(0.0, if caption.is_some() { -24.0 } else { 6.0 }), vec2((w * 0.56).clamp(360.0, 680.0), (area_h * 0.97 - if caption.is_some() { 60.0 } else { 0.0 }).clamp(240.0, 560.0)));
        let slot = |i: usize| {
            let (side, row) = (i % 2, i / 2);
            let x = if side == 0 { full.left() + 24.0 } else { full.right() - 24.0 - live_w };
            Rect::from_min_size(pos2(x, y0 + row as f32 * (lh + gap_y)), vec2(live_w, lh))
        };
        let shown: Vec<usize> = (0..live.len().min(rows * 2)).collect();
        // Clicking anywhere else puts the front card back.
        if front.is_some_and(|f| shown.contains(&f)) {
            let bg = ui.interact(full, egui::Id::unique("live-bg"), Sense::click());
            if bg.clicked() {
                out.front = Some(None);
            }
        }
        let amount = |i: usize| ui.ctx().animate_bool_with_time_and_easing(egui::Id::unique(("live-front", i)), front == Some(i), 0.38, egui::emath::easing::cubic_out);
        let mut order = shown.clone();
        order.sort_by(|a, b| amount(*a).partial_cmp(&amount(*b)).unwrap_or(std::cmp::Ordering::Equal));
        for i in order {
            let f = amount(i);
            let a = match live[i].at {
                Some(t) => motion::ease_out(t / 0.6),
                None => motion::ease_out((since - 0.2 - 0.12 * i as f32) / 0.5),
            };
            // A card at the front is as tall as its list needs (not a big empty box).
            let bh = (150.0 + live[i].lines.len().max(1) as f32 * 36.0).clamp(250.0, big.height());
            let (s, b) = (slot(i), Rect::from_center_size(big.center(), vec2(big.width(), bh)));
            let r = Rect::from_min_max(s.min + (b.min - s.min) * f, s.max + (b.max - s.max) * f).translate(vec2((1.0 - a) * if i % 2 == 0 { -30.0 } else { 30.0 }, 0.0));
            let resp = ui.interact(r, egui::Id::unique(("live-card", i)), Sense::click());
            let line_rects = live_card(ui, r, &live[i], acc, f, a);
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                out.front = Some(if front == Some(i) { None } else { Some(i) });
            }
            // At the front, each line of a list is a button of its own (a task to start, a PR to review).
            if f > 0.6 && live[i].clickable {
                for (li, lr) in line_rects.iter().enumerate() {
                    let lresp = ui.interact(*lr, egui::Id::unique(("live-line", i, li)), Sense::click());
                    let h = motion::hover(ui, &lresp);
                    if h > 0.01 {
                        ui.painter().rect_filled(*lr, CornerRadius::same(6), theme::alpha(acc.main, 0.14 * h));
                        ui.painter().rect_stroke(*lr, CornerRadius::same(6), Stroke::new(1.0, theme::alpha(acc.light, 0.5 * h)), StrokeKind::Inside);
                    }
                    if lresp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        out.line = Some((i, li));
                        out.front = Some(None);
                    }
                }
            }
            if f > 0.6 {
                if let Some(bi) = live_buttons(ui, r, &live[i], acc, i) {
                    out.button = Some((i, bi));
                    out.front = None;
                }
            }
        }
    } else if w > 1000.0 && area_h > 260.0 {
        let pw = 188.0;
        let cpu = sys.cpu / 100.0;
        let mem = if sys.mem_total > 0 { sys.mem_used as f32 / sys.mem_total as f32 } else { 0.0 };
        let fade = motion::ease_out((since - 0.3) / 0.8);
        let y = full.top() + area_h * 0.30;
        side_panel(&clip, Rect::from_min_size(pos2(full.left() + 28.0, y), vec2(pw, 100.0)), acc, "PROCESSAMENTO", &[("CPU", cpu, format!("{:.0} %", sys.cpu)), ("MEMÓRIA", mem, format!("{:.0} %", mem * 100.0))], fade);
    }

    // The row of cards.
    let n = items.len().max(1) as f32;
    let m = (w * 0.04).clamp(16.0, 56.0);
    let gap = 14.0;
    let cw = ((w - 2.0 * m - gap * (n - 1.0)) / n).clamp(190.0, 250.0);
    let row_w = cw * n + gap * (n - 1.0);
    let strip = Rect::from_min_max(pos2(full.left() + m, row_top - 8.0), pos2(full.right() - m, full.bottom() - 6.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(strip), |ui| {
        egui::ScrollArea::horizontal().auto_shrink([false, false]).show(ui, |ui| {
            let (_, area) = ui.allocate_space(vec2(row_w.max(strip.width()), ch + 16.0));
            let x0 = area.left() + ((area.width() - row_w) / 2.0).max(0.0);
            for (i, c) in items.iter().enumerate() {
                let a = motion::ease_out((since - 0.3 - 0.18 * i as f32) / 0.5);
                let base = Rect::from_min_size(pos2(x0 + i as f32 * (cw + gap), area.top() + 8.0), vec2(cw, ch));
                let resp = ui.interact(base, egui::Id::unique(("row-card", i)), Sense::click());
                let h = motion::hover(ui, &resp);
                // Each card rises into the row from below the orb.
                let off = vec2(0.0, (1.0 - a) * 40.0 - 3.0 * h);
                nav_card(ui, base.translate(off), c, acc, h, a, false);
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    out.clicked = Some(i);
                }
            }
        });
    });
    // The narrated line, as a subtitle over the row of cards (the video's captions).
    if let Some(text) = caption {
        let width = (w * 0.62).clamp(320.0, 820.0);
        let mut job = egui::text::LayoutJob::simple(text.to_owned(), FontId::new(17.0, theme::display()), Color32::WHITE, width);
        job.halign = egui::Align::Center;
        let g = ui.painter().layout_job(job);
        let top = row_top - 16.0 - g.size().y;
        let origin = pos2(full.center().x, top);
        let box_r = g.rect.translate(origin.to_vec2()).expand2(vec2(18.0, 7.0));
        let p = ui.painter();
        p.rect_filled(box_r, CornerRadius::same(10), Color32::from_rgba_unmultiplied(8, 7, 4, 215));
        p.rect_stroke(box_r, CornerRadius::same(10), Stroke::new(1.0, theme::alpha(acc.main, 0.35)), StrokeKind::Inside);
        p.galley(origin, g, Color32::WHITE);
    }
    // The round voice button at the very bottom, glowing, as in the video.
    {
        let bc = pos2(full.center().x, full.bottom() - 40.0);
        let pulse = 0.5 + 0.5 * (t * 2.2).sin();
        let hit = ui.interact(Rect::from_center_size(bc, vec2(56.0, 56.0)), egui::Id::unique("home-voice"), Sense::click());
        let h = motion::hover(ui, &hit);
        let p = ui.painter();
        p.circle_filled(bc, 27.0 + 4.0 * pulse * energy + 2.0 * h, theme::alpha(acc.main, 0.10 + 0.08 * energy + 0.06 * h));
        p.circle_filled(bc, 18.0, Color32::from_rgb(0x12, 0x10, 0x06));
        p.circle_stroke(bc, 18.0, Stroke::new(1.6, theme::alpha(acc.light, 0.9)));
        p.circle_filled(bc, 4.8, acc.light);
        if hit.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Falar com o Jarvis").clicked() {
            out.talk = true;
        }
    }
    if since < 3.0 {
        ui.ctx().request_repaint();
    }
    ui.ctx().request_repaint();
    out
}

/// A card around the orb with a short live list (tasks, PRs, music, agenda). Click it and it comes to the front, in
/// front of the orb, with more rows and its buttons; click again (or outside, or Esc) and it goes back.
pub struct LiveCard {
    pub tag: String,
    pub title: String,
    /// (line, needs attention)
    pub lines: Vec<(String, bool)>,
    pub badge: Option<usize>,
    pub buttons: Vec<String>,
    /// The lines are buttons when the card is at the front.
    pub clickable: bool,
    /// Seconds since it arrived (a briefing brings the cards in one by one); None = the usual entrance.
    pub at: Option<f32>,
}

fn live_card(ui: &Ui, rect: Rect, c: &LiveCard, acc: theme::Accent, f: f32, a: f32) -> Vec<Rect> {
    let mut rects = Vec::new();
    let p = ui.painter();
    let alert = c.lines.iter().any(|l| l.1);
    let col = if alert { theme::AMBER } else { acc.main };
    let rad = CornerRadius::same(12);
    for (grow, al) in [(12.0, 0.04), (6.0, 0.07)] {
        p.rect_filled(rect.expand(grow * (0.4 + f)), CornerRadius::same(18), theme::alpha(col, al * a * (0.5 + f)));
    }
    p.rect_filled(rect, rad, Color32::from_rgba_unmultiplied(14, 13, 8, ((222.0 + 20.0 * f) * a) as u8));
    p.rect_filled(Rect::from_min_size(rect.min, vec2(rect.width(), 46.0)), rad, Color32::from_rgba_unmultiplied(255, 200, 30, (22.0 * a) as u8));
    p.rect_stroke(rect, rad, Stroke::new(1.0, theme::alpha(col, (0.45 + 0.4 * f) * a)), StrokeKind::Inside);
    brackets(p, rect.shrink(2.0), 12.0, Stroke::new(1.4, theme::alpha(theme::mix(col, Color32::WHITE, 0.4), a)));
    let q = p.with_clip_rect(rect);
    let pad = 16.0;
    let ic = Rect::from_min_size(pos2(rect.left() + pad, rect.top() + 13.0), vec2(18.0, 18.0));
    q.rect_stroke(ic, CornerRadius::same(4), Stroke::new(1.0, theme::alpha(col, 0.7 * a)), StrokeKind::Inside);
    q.circle_filled(ic.center(), 2.8, theme::alpha(col, a));
    q.text(pos2(ic.right() + 8.0, ic.center().y), Align2::LEFT_CENTER, &c.tag, FontId::new(9.5, FontFamily::Monospace), theme::alpha(theme::mix(col, Color32::WHITE, 0.35), 0.85 * a));
    if let Some(n) = c.badge {
        let text = n.to_string();
        let w = 18.0 + 7.0 * text.len() as f32;
        let b = Rect::from_min_size(pos2(rect.right() - pad - w, ic.center().y - 10.0), vec2(w, 20.0));
        q.rect_filled(b, CornerRadius::same(theme::R_PILL), theme::alpha(col, 0.22 * a));
        q.rect_stroke(b, CornerRadius::same(theme::R_PILL), Stroke::new(1.0, theme::alpha(col, 0.6 * a)), StrokeKind::Inside);
        q.text(b.center(), Align2::CENTER_CENTER, text, FontId::new(11.5, FontFamily::Proportional), theme::alpha(Color32::WHITE, a));
    }
    let mut y = ic.bottom() + 8.0;
    let t = q.text(pos2(rect.left() + pad, y), Align2::LEFT_TOP, &c.title, FontId::new(17.0, theme::display()), theme::alpha(Color32::WHITE, a));
    y = t.bottom() + 8.0;
    let btn_h = if f > 0.6 && !c.buttons.is_empty() { 40.0 } else { 0.0 };
    let rh = 21.0 + 15.0 * f;
    let max_rows = (((rect.bottom() - btn_h - 8.0 - y) / rh).floor().max(0.0)) as usize;
    if c.lines.is_empty() {
        q.text(pos2(rect.left() + pad, y), Align2::LEFT_TOP, "Nada por agora.", FontId::new(12.5, FontFamily::Proportional), theme::alpha(theme::MUTED, a));
    }
    for (n, (line, hot_line)) in c.lines.iter().take(max_rows).enumerate() {
        let row = Rect::from_min_size(pos2(rect.left() + 8.0, y - 2.0), vec2(rect.width() - 16.0, rh));
        rects.push(row);
        // "Corrigir · !12 título" and "#12 título" split into a tag and the title, so lists read as tables.
        let (tag, title) = match line.split_once(" · ") {
            Some((t, r)) if matches!(t, "Corrigir" | "Rever") => (Some(t.to_owned()), r.to_owned()),
            _ if line.starts_with('#') => match line.split_once(' ') {
                Some((t, r)) => (Some(t.to_owned()), r.to_owned()),
                None => (None, line.clone()),
            },
            _ => (None, line.clone()),
        };
        if f > 0.3 && n % 2 == 0 {
            q.rect_filled(row, CornerRadius::same(6), theme::alpha(col, 0.05 * f * a));
        }
        let cy = y + (rh - 4.0) / 2.0;
        let mut x = rect.left() + pad;
        if *hot_line {
            q.circle_filled(pos2(x + 2.0, cy), 2.8, theme::alpha(theme::AMBER, a));
        }
        x += 12.0;
        if let Some(tag) = tag {
            let tc = if tag == "Corrigir" { theme::AMBER } else { acc.light };
            let g = q.layout_no_wrap(tag, FontId::new(10.5 + 0.5 * f, FontFamily::Monospace), theme::alpha(tc, a));
            let pill = Rect::from_min_size(pos2(x, cy - g.size().y / 2.0 - 2.0), g.size() + vec2(12.0, 4.0));
            q.rect_filled(pill, CornerRadius::same(theme::R_PILL), theme::alpha(tc, 0.16 * a));
            q.galley(pill.min + vec2(6.0, 2.0), g, Color32::WHITE);
            x = pill.right() + 8.0;
        }
        let mut job = egui::text::LayoutJob::simple_singleline(title, FontId::new(12.5 + 1.5 * f, FontFamily::Proportional), theme::alpha(if *hot_line || f > 0.5 { theme::TEXT } else { theme::MUTED }, a));
        job.wrap = egui::text::TextWrapping { max_width: (rect.right() - pad - x).max(40.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
        let g = q.layout_job(job);
        q.galley(pos2(x, cy - g.size().y / 2.0), g, Color32::WHITE);
        y += rh;
    }
    if c.lines.len() > max_rows && max_rows > 0 {
        q.text(pos2(rect.left() + pad + 12.0, rect.bottom() - btn_h - 8.0 - 2.0), Align2::LEFT_BOTTOM, format!("+{} mais", c.lines.len() - max_rows), FontId::new(10.5, FontFamily::Monospace), theme::alpha(theme::FAINT, a));
    }
    rects
}

/// One live card: draws it, and when it is at the front its buttons (returns the index of the one clicked).
fn live_buttons(ui: &Ui, rect: Rect, c: &LiveCard, acc: theme::Accent, id: usize) -> Option<usize> {
    let mut clicked = None;
    let n = c.buttons.len() as f32;
    let gap = 8.0;
    let bw = ((rect.width() - 32.0 - gap * (n - 1.0)) / n).min(160.0);
    let total = bw * n + gap * (n - 1.0);
    let x0 = rect.center().x - total / 2.0;
    for (i, b) in c.buttons.iter().enumerate() {
        let r = Rect::from_min_size(pos2(x0 + i as f32 * (bw + gap), rect.bottom() - 40.0), vec2(bw, 28.0));
        let resp = ui.interact(r, egui::Id::unique(("live-btn", id, i)), Sense::click());
        let h = motion::hover(ui, &resp);
        let p = ui.painter();
        p.rect_filled(r, CornerRadius::same(theme::R_SM), theme::alpha(acc.main, 0.14 + 0.2 * h));
        p.rect_stroke(r, CornerRadius::same(theme::R_SM), Stroke::new(1.0, theme::alpha(acc.light, 0.5 + 0.4 * h)), StrokeKind::Inside);
        p.text(r.center(), Align2::CENTER_CENTER, b, FontId::new(12.5, FontFamily::Proportional), Color32::WHITE);
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            clicked = Some(i);
        }
    }
    clicked
}
