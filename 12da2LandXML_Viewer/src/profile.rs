use crate::landxml::{sample_section_profile, TinMesh};
use eframe::egui;
use glam::{DVec3, Vec2};

pub struct ProfilePanelState {
    pub show: bool,
    pub start: Vec2,
    pub end: Vec2,
    pub all_surfaces: bool,
    pub vertical_exag: f32,
    pub click_step: u8,
    pub zoom_ch: Option<(f32, f32)>,
    pub zoom_rl: Option<(f32, f32)>,
    pub rect_drag_start: Option<egui::Pos2>,
    pub rect_drag_curr: Option<egui::Pos2>,
    pub hover_t: Option<f32>,
}

impl ProfilePanelState {
    pub fn new(start: Vec2, end: Vec2) -> Self {
        Self {
            show: true,
            start,
            end,
            all_surfaces: true,
            vertical_exag: 5.0,
            click_step: 0,
            zoom_ch: None,
            zoom_rl: None,
            rect_drag_start: None,
            rect_drag_curr: None,
            hover_t: None,
        }
    }

    pub fn reset_zoom(&mut self) {
        self.zoom_ch = None;
        self.zoom_rl = None;
    }

    pub fn draw(
        &mut self,
        ctx: &egui::Context,
        surfaces: &[TinMesh],
        active_surface_idx: usize,
        origin_offset: DVec3,
    ) {
        if !self.show {
            return;
        }

        egui::TopBottomPanel::bottom("cross_section_panel")
            .resizable(true)
            .default_height(210.0)
            .min_height(140.0)
            .show(ctx, |ui| {
                let sampled_surfs: Vec<TinMesh> = if self.all_surfaces {
                    surfaces.to_vec()
                } else {
                    vec![surfaces[active_surface_idx].clone()]
                };

                let (total_len, profiles) =
                    sample_section_profile(&sampled_surfs, self.start, self.end, 260);

                let mut data_min_rl = f32::MAX;
                let mut data_max_rl = f32::MIN;
                for prof in &profiles {
                    for (_, rl_opt) in &prof.points {
                        if let Some(rl) = rl_opt {
                            data_min_rl = data_min_rl.min(*rl);
                            data_max_rl = data_max_rl.max(*rl);
                        }
                    }
                }
                if data_min_rl > data_max_rl {
                    data_min_rl = 0.0;
                    data_max_rl = 10.0;
                }
                let data_rl_span = (data_max_rl - data_min_rl).max(0.5);
                let base_min_rl = data_min_rl - data_rl_span * 0.1;
                let base_max_rl = data_max_rl + data_rl_span * 0.1;

                ui.horizontal(|ui| {
                    ui.strong("Cross-Section Profile");
                    let a_e = self.start.x as f64 + origin_offset.x;
                    let a_n = self.start.y as f64 + origin_offset.y;
                    let b_e = self.end.x as f64 + origin_offset.x;
                    let b_n = self.end.y as f64 + origin_offset.y;
                    ui.label(
                        egui::RichText::new(format!(
                            "Length: {:.2} m | A: ({:.1}, {:.1}) -> B: ({:.1}, {:.1})",
                            total_len, a_e, a_n, b_e, b_n
                        ))
                        .small()
                        .color(egui::Color32::LIGHT_GRAY),
                    );

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Reset Zoom").clicked() {
                            self.reset_zoom();
                        }
                        if ui
                            .add(
                                egui::DragValue::new(&mut self.vertical_exag)
                                    .speed(0.2)
                                    .range(0.5..=50.0)
                                    .suffix("x"),
                            )
                            .changed()
                        {
                            self.zoom_rl = None;
                        }
                        ui.label("V.Exag:");
                        ui.label(
                            egui::RichText::new("Wheel: Zoom | Shift+Drag: Zoom Box")
                                .small()
                                .color(egui::Color32::GRAY),
                        );
                    });
                });
                let (plot_rect, response) =
                    ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());

                let (vis_ch_min, vis_ch_max) = self.zoom_ch.unwrap_or((0.0, total_len.max(0.1)));
                let vis_ch_span = (vis_ch_max - vis_ch_min).max(0.05);

                let (vis_rl_min, vis_rl_max) = if let Some(custom_rl) = self.zoom_rl {
                    custom_rl
                } else {
                    let aspect_hv = plot_rect.height().max(1.0) / plot_rect.width().max(1.0);
                    let true_1to1_rl_span = vis_ch_span * aspect_hv;
                    let exag = self.vertical_exag.max(0.1);
                    let exag_rl_span = (true_1to1_rl_span / exag).max(0.05);
                    let mid_rl = (base_min_rl + base_max_rl) * 0.5;
                    let half_span = (exag_rl_span * 0.5)
                        .max((base_max_rl - base_min_rl) * 0.5 / exag);
                    (mid_rl - half_span, mid_rl + half_span)
                };
                let vis_rl_span = (vis_rl_max - vis_rl_min).max(0.01);

                // Mouse Wheel Zoom
                if response.hovered() {
                    let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                    if scroll != 0.0 {
                        let factor = (1.0 - scroll * 0.0015).clamp(0.5, 1.5);
                        let hover_pos = response.hover_pos().unwrap_or(plot_rect.center());
                        let u = ((hover_pos.x - plot_rect.left()) / plot_rect.width().max(1.0))
                            .clamp(0.0, 1.0);
                        let v = (1.0
                            - (hover_pos.y - plot_rect.top()) / plot_rect.height().max(1.0))
                        .clamp(0.0, 1.0);

                        let pivot_ch = vis_ch_min + u * vis_ch_span;
                        let pivot_rl = vis_rl_min + v * vis_rl_span;
                        let new_ch_span = (vis_ch_span * factor).clamp(0.2, total_len.max(0.2));
                        let new_rl_span = (vis_rl_span * factor).clamp(0.05, 5000.0);

                        let mut new_ch_min = pivot_ch - u * new_ch_span;
                        let mut new_ch_max = new_ch_min + new_ch_span;
                        if new_ch_min < 0.0 {
                            new_ch_max -= new_ch_min;
                            new_ch_min = 0.0;
                        }
                        if new_ch_max > total_len {
                            new_ch_min = (new_ch_min - (new_ch_max - total_len)).max(0.0);
                            new_ch_max = total_len;
                        }

                        self.zoom_ch = Some((new_ch_min, new_ch_max));
                        let new_rl_min = pivot_rl - v * new_rl_span;
                        self.zoom_rl = Some((new_rl_min, new_rl_min + new_rl_span));
                    }
                }

                // Shift+Drag Zoom Rectangle or Left-Drag Pan
                let shift_held = ui.input(|i| i.modifiers.shift);
                if response.drag_started_by(egui::PointerButton::Primary) && shift_held {
                    self.rect_drag_start = response.interact_pointer_pos();
                    self.rect_drag_curr = self.rect_drag_start;
                }
                if response.dragged_by(egui::PointerButton::Primary) {
                    if self.rect_drag_start.is_some() {
                        self.rect_drag_curr = response.interact_pointer_pos();
                    } else {
                        let delta = response.drag_delta();
                        let d_ch = -(delta.x / plot_rect.width().max(1.0)) * vis_ch_span;
                        let d_rl = (delta.y / plot_rect.height().max(1.0)) * vis_rl_span;

                        let mut new_ch_min = vis_ch_min + d_ch;
                        let mut new_ch_max = vis_ch_max + d_ch;
                        if new_ch_min < 0.0 {
                            new_ch_max -= new_ch_min;
                            new_ch_min = 0.0;
                        }
                        if new_ch_max > total_len {
                            new_ch_min = (new_ch_min - (new_ch_max - total_len)).max(0.0);
                            new_ch_max = total_len;
                        }
                        self.zoom_ch = Some((new_ch_min, new_ch_max));
                        self.zoom_rl = Some((vis_rl_min + d_rl, vis_rl_max + d_rl));
                    }
                }
                if response.drag_stopped() {
                    if let (Some(p0), Some(p1)) =
                        (self.rect_drag_start.take(), self.rect_drag_curr.take())
                    {
                        let r = egui::Rect::from_two_pos(p0, p1);
                        if r.width() > 6.0 && r.height() > 6.0 {
                            let u0 = ((r.left() - plot_rect.left()) / plot_rect.width().max(1.0)).clamp(0.0, 1.0);
                            let u1 = ((r.right() - plot_rect.left()) / plot_rect.width().max(1.0)).clamp(0.0, 1.0);
                            let v0 = (1.0 - (r.bottom() - plot_rect.top()) / plot_rect.height().max(1.0)).clamp(0.0, 1.0);
                            let v1 = (1.0 - (r.top() - plot_rect.top()) / plot_rect.height().max(1.0)).clamp(0.0, 1.0);

                            let ch0 = vis_ch_min + u0 * vis_ch_span;
                            let ch1 = vis_ch_min + u1 * vis_ch_span;
                            let rl0 = vis_rl_min + v0 * vis_rl_span;
                            let rl1 = vis_rl_min + v1 * vis_rl_span;

                            if ch1 > ch0 + 0.05 && rl1 > rl0 + 0.01 {
                                self.zoom_ch = Some((ch0, ch1));
                                self.zoom_rl = Some((rl0, rl1));
                            }
                        }
                    }
                }
                // Render plot
                let painter = ui.painter_at(plot_rect);
                painter.rect_filled(plot_rect, 4.0, egui::Color32::from_rgb(18, 20, 24));

                let palette = [
                    egui::Color32::from_rgb(245, 75, 75),
                    egui::Color32::from_rgb(70, 225, 110),
                    egui::Color32::from_rgb(80, 175, 255),
                    egui::Color32::from_rgb(255, 205, 70),
                    egui::Color32::from_rgb(215, 115, 255),
                ];

                let to_screen = |ch: f32, rl: f32| -> egui::Pos2 {
                    let u = (ch - vis_ch_min) / vis_ch_span;
                    let v = (rl - vis_rl_min) / vis_rl_span;
                    egui::pos2(
                        plot_rect.left() + u * plot_rect.width(),
                        plot_rect.bottom() - v * plot_rect.height(),
                    )
                };

                for i in 0..=4 {
                    let f = i as f32 / 4.0;
                    let rl = vis_rl_min + f * vis_rl_span;
                    let y = plot_rect.bottom() - f * plot_rect.height();
                    painter.line_segment(
                        [egui::pos2(plot_rect.left(), y), egui::pos2(plot_rect.right(), y)],
                        egui::Stroke::new(1.0, egui::Color32::from_white_alpha(18)),
                    );
                    painter.text(
                        egui::pos2(plot_rect.left() + 4.0, y - 2.0),
                        egui::Align2::LEFT_BOTTOM,
                        format!("{:.2}", rl),
                        egui::FontId::monospace(10.0),
                        egui::Color32::GRAY,
                    );

                    let ch = vis_ch_min + f * vis_ch_span;
                    let x = plot_rect.left() + f * plot_rect.width();
                    painter.text(
                        egui::pos2(x, plot_rect.bottom() - 2.0),
                        egui::Align2::CENTER_BOTTOM,
                        format!("{:.1}m", ch),
                        egui::FontId::monospace(10.0),
                        egui::Color32::GRAY,
                    );
                }

                let mut legend_x = plot_rect.left() + 52.0;
                for (s_idx, prof) in profiles.iter().enumerate() {
                    let color = palette[s_idx % palette.len()];
                    let mut segment: Vec<egui::Pos2> = Vec::new();
                    for &(ch, rl_opt) in &prof.points {
                        if let Some(rl) = rl_opt {
                            segment.push(to_screen(ch, rl));
                        } else if segment.len() >= 2 {
                            painter.add(egui::Shape::line(
                                std::mem::take(&mut segment),
                                egui::Stroke::new(2.0, color),
                            ));
                        } else {
                            segment.clear();
                        }
                    }
                    if segment.len() >= 2 {
                        painter.add(egui::Shape::line(segment, egui::Stroke::new(2.0, color)));
                    }

                    painter.rect_filled(
                        egui::Rect::from_min_size(
                            egui::pos2(legend_x, plot_rect.top() + 5.0),
                            egui::vec2(10.0, 10.0),
                        ),
                        2.0,
                        color,
                    );
                    let galley = painter.layout_no_wrap(
                        prof.name.clone(),
                        egui::FontId::proportional(11.0),
                        color,
                    );
                    let w = galley.size().x;
                    painter.galley(egui::pos2(legend_x + 14.0, plot_rect.top() + 3.0), galley, color);
                    legend_x += w + 26.0;
                }

                if let (Some(p0), Some(p1)) = (self.rect_drag_start, self.rect_drag_curr) {
                    let r = egui::Rect::from_two_pos(p0, p1);
                    painter.rect_stroke(r, 0.0, egui::Stroke::new(1.5, egui::Color32::from_rgb(70, 235, 110)));
                    painter.rect_filled(r, 0.0, egui::Color32::from_rgba_unmultiplied(70, 235, 110, 28));
                }

                if let Some(hover_pos) = response.hover_pos() {
                    let u = ((hover_pos.x - plot_rect.left()) / plot_rect.width().max(1.0)).clamp(0.0, 1.0);
                    let hover_ch = vis_ch_min + u * vis_ch_span;
                    self.hover_t = if total_len > 1e-4 {
                        Some((hover_ch / total_len).clamp(0.0, 1.0))
                    } else {
                        Some(0.0)
                    };

                    painter.line_segment(
                        [egui::pos2(hover_pos.x, plot_rect.top()), egui::pos2(hover_pos.x, plot_rect.bottom())],
                        egui::Stroke::new(1.0, egui::Color32::from_white_alpha(120)),
                    );

                    let mut readout = format!("Ch: {:.2}m", hover_ch);
                    let mut sampled_rls: Vec<f32> = Vec::new();
                    for (s_idx, prof) in profiles.iter().enumerate() {
                        let color = palette[s_idx % palette.len()];
                        if let Some((_, Some(rl))) = prof.points.iter().min_by(|a, b| {
                            (a.0 - hover_ch)
                                .abs()
                                .partial_cmp(&(b.0 - hover_ch).abs())
                                .unwrap_or(std::cmp::Ordering::Equal)
                        }) {
                            sampled_rls.push(*rl);
                            painter.circle_filled(to_screen(hover_ch, *rl), 3.5, color);
                            readout.push_str(&format!(" | {}: {:.3}", prof.name, rl));
                        }
                    }
                    if sampled_rls.len() >= 2 {
                        readout.push_str(&format!(" | ΔZ: {:+.3}m", sampled_rls[0] - sampled_rls[1]));
                    }

                    painter.text(
                        egui::pos2(plot_rect.right() - 8.0, plot_rect.top() + 4.0),
                        egui::Align2::RIGHT_TOP,
                        readout,
                        egui::FontId::monospace(11.0),
                        egui::Color32::WHITE,
                    );
                } else {
                    self.hover_t = None;
                }
            });
    }
}
