use crate::gpu::{GpuUpdateCommand, ShadingMode, TinPaintCallback, TinRenderResources, Uniforms};
use crate::landxml::{
    calculate_volumes, export_surface, parse_landxml_bundle, ClipRules, ExportFormat,
    ExportOptions, LandXmlBundle, TinMesh, TinVertex,
};
use crate::parser_12da::parse_12da_bundle;
use crate::profile::ProfilePanelState;
use eframe::{egui, egui_wgpu};
use glam::{Mat4, Vec2, Vec3, Vec3Swizzles};
use std::num::NonZeroU64;
use wgpu::util::DeviceExt;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ActiveTool {
    Navigate,
    ZoomWindow,
    DrawPolygon,
    EditSectionLine,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DraggingSectionHandle {
    None,
    Start,
    End,
}

pub struct LandXmlViewerApp {
    pub bundle: LandXmlBundle,
    pub active_surface_idx: usize,
    pub reference_surface_idx: Option<usize>,
    pub status_message: String,

    pub yaw: f32,
    pub pitch: f32,
    pub zoom: f32,
    pub pan: Vec3,
    pub is_plan_view: bool,

    pub active_tool: ActiveTool,
    pub drag_start_screen: Option<egui::Pos2>,
    pub drag_current_screen: Option<egui::Pos2>,

    pub clip_min_x: f32,
    pub clip_max_x: f32,
    pub clip_min_y: f32,
    pub clip_max_y: f32,
    pub plane_clip_enabled: bool,
    pub plane_angle_deg: f32,
    pub plane_offset: f32,

    pub selected_boundary_idx: Option<usize>,
    pub custom_polygon: Vec<Vec2>,
    pub poly_clip_enabled: bool,

    pub profile: ProfilePanelState,
    pub dragging_section_handle: DraggingSectionHandle,

    pub export_format: ExportFormat,
    pub export_clipped_only: bool,
    pub export_include_contours: bool,
    pub export_include_isopachs: bool,

    pub shading_mode: ShadingMode,
    pub contour_interval: f32,
    pub wireframe_alpha: f32,
    pub band_step: f32,
    pub cut_fill_range: f32,

    pub pending_gpu_cmds: Vec<GpuUpdateCommand>,
}

impl LandXmlViewerApp {
    pub fn new(cc: &eframe::CreationContext<'_>, bundle: LandXmlBundle) -> Self {
        let wgpu_state = cc.wgpu_render_state.as_ref().expect("WGPU backend required");
        let device = &wgpu_state.device;
        let shader = device.create_shader_module(wgpu::include_wgsl!("shader.wgsl"));

        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("TIN Uniforms"),
            size: std::mem::size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let poly_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Clip Poly Storage"),
            contents: bytemuck::cast_slice(&[[0.0_f32, 0.0_f32]]),
            usage: wgpu::BufferUsages::STORAGE,
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("TIN BindGroupLayout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: NonZeroU64::new(std::mem::size_of::<Uniforms>() as u64),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("TIN BindGroup"),
            layout: &bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniform_buffer.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: poly_buffer.as_entire_binding() },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("TIN PipelineLayout"),
            bind_group_layouts: &[&bind_group_layout],
            push_constant_ranges: &[],
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("TIN RenderPipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: "vs_main",
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<TinVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x3, 1 => Float32x3, 2 => Float32, 3 => Float32x3, 4 => Float32
                    ],
                }],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: "fs_main",
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu_state.target_format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth24Plus,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::Less,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("TIN Vertex Buffer"),
            contents: bytemuck::cast_slice(&bundle.surfaces[0].vertices),
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        });
        let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("TIN Index Buffer"),
            contents: bytemuck::cast_slice(&bundle.surfaces[0].indices),
            usage: wgpu::BufferUsages::INDEX,
        });

        wgpu_state.renderer.write().callback_resources.insert(TinRenderResources {
            pipeline,
            vertex_buffer,
            index_buffer,
            num_indices: bundle.surfaces[0].indices.len() as u32,
            uniform_buffer,
            poly_buffer,
            bind_group_layout,
            bind_group,
        });

        let min_b = bundle.surfaces[0].min_bounds;
        let max_b = bundle.surfaces[0].max_bounds;
        let center = (min_b + max_b) * 0.5;
        let extent = (max_b - min_b).xy().length().max(20.0);
        let sec_start = Vec2::new(min_b.x, center.y);
        let sec_end = Vec2::new(max_b.x, center.y);

        let mut app = Self {
            bundle,
            active_surface_idx: 0,
            reference_surface_idx: None,
            status_message: "Loaded sample 12da TIN surfaces".into(),
            yaw: 0.0,
            pitch: 1.0,
            zoom: extent * 1.1,
            pan: center,
            is_plan_view: true,
            active_tool: ActiveTool::Navigate,
            drag_start_screen: None,
            drag_current_screen: None,
            clip_min_x: min_b.x,
            clip_max_x: max_b.x,
            clip_min_y: min_b.y,
            clip_max_y: max_b.y,
            plane_clip_enabled: false,
            plane_angle_deg: 0.0,
            plane_offset: 0.0,
            selected_boundary_idx: None,
            custom_polygon: Vec::new(),
            poly_clip_enabled: false,
            profile: ProfilePanelState::new(sec_start, sec_end),
            dragging_section_handle: DraggingSectionHandle::None,
            export_format: ExportFormat::Dxf3dFace,
            export_clipped_only: false,
            export_include_contours: true,
            export_include_isopachs: true,
            shading_mode: ShadingMode::Elevation,
            contour_interval: 0.5,
            wireframe_alpha: 0.25,
            band_step: 1.0,
            cut_fill_range: 2.0,
            pending_gpu_cmds: Vec::new(),
        };

        if !app.bundle.boundaries.is_empty() {
            app.selected_boundary_idx = Some(0);
            app.poly_clip_enabled = true;
            app.sync_polygon_buffer();
        }
        app
    }

    pub fn active_surface(&self) -> &TinMesh {
        &self.bundle.surfaces[self.active_surface_idx]
    }

    pub fn active_polygon(&self) -> Option<&[Vec2]> {
        if !self.poly_clip_enabled {
            return None;
        }
        if let Some(idx) = self.selected_boundary_idx {
            self.bundle.boundaries.get(idx).map(|b| b.points.as_slice())
        } else if self.custom_polygon.len() >= 3 {
            Some(self.custom_polygon.as_slice())
        } else {
            None
        }
    }

    pub fn current_clip_rules(&self) -> ClipRules<'_> {
        let rad = self.plane_angle_deg.to_radians();
        ClipRules {
            clip_box: [self.clip_min_x, self.clip_min_y, self.clip_max_x, self.clip_max_y],
            clip_plane: [
                rad.cos(),
                rad.sin(),
                self.plane_offset,
                if self.plane_clip_enabled { 1.0 } else { 0.0 },
            ],
            polygon: self.active_polygon(),
        }
    }

    pub fn sync_polygon_buffer(&mut self) {
        let pts: Vec<[f32; 2]> = self
            .active_polygon()
            .map(|slice| slice.iter().map(|p| [p.x, p.y]).collect())
            .unwrap_or_default();
        self.pending_gpu_cmds.push(GpuUpdateCommand::UpdatePolygon { points: pts });
    }

    pub fn recompute_cut_fill_and_upload(&mut self, replace_indices: bool) {
        let act_idx = self.active_surface_idx;
        if let Some(ref_idx) = self.reference_surface_idx {
            if ref_idx != act_idx && ref_idx < self.bundle.surfaces.len() {
                let (min_d, max_d) = {
                    let (left, right) = if act_idx < ref_idx {
                        let (a, b) = self.bundle.surfaces.split_at_mut(ref_idx);
                        (&mut a[act_idx], &b[0])
                    } else {
                        let (a, b) = self.bundle.surfaces.split_at_mut(act_idx);
                        (&mut b[0], &a[ref_idx])
                    };
                    left.compute_cut_fill_against(right)
                };
                self.cut_fill_range = min_d.abs().max(max_d.abs()).max(0.25);
            } else {
                self.bundle.surfaces[act_idx].clear_cut_fill();
            }
        } else {
            self.bundle.surfaces[act_idx].clear_cut_fill();
        }

        let surf = &self.bundle.surfaces[act_idx];
        if replace_indices {
            self.pending_gpu_cmds.push(GpuUpdateCommand::ReplaceMesh {
                vertices: surf.vertices.clone(),
                indices: surf.indices.clone(),
            });
        } else {
            self.pending_gpu_cmds.push(GpuUpdateCommand::UpdateVertices {
                vertices: surf.vertices.clone(),
            });
        }
    }

    pub fn switch_active_surface(&mut self, new_idx: usize) {
        if new_idx >= self.bundle.surfaces.len() {
            return;
        }
        self.active_surface_idx = new_idx;
        if self.reference_surface_idx == Some(new_idx) {
            self.reference_surface_idx = None;
            if self.shading_mode == ShadingMode::CutFill {
                self.shading_mode = ShadingMode::Elevation;
            }
        }
        self.recompute_cut_fill_and_upload(true);
    }

    pub fn zoom_extents(&mut self) {
        let surf = self.active_surface();
        let center = (surf.min_bounds + surf.max_bounds) * 0.5;
        let span = surf.max_bounds - surf.min_bounds;
        self.pan = center;
        self.zoom = span.x.max(span.y).max(10.0) * 1.1;
    }

    pub fn build_view_proj(&self, aspect: f32) -> Mat4 {
        if self.is_plan_view {
            let half_h = self.zoom * 0.5;
            let half_w = half_h * aspect;
            Mat4::orthographic_rh(
                self.pan.x - half_w,
                self.pan.x + half_w,
                self.pan.y - half_h,
                self.pan.y + half_h,
                -20_000.0,
                20_000.0,
            )
        } else {
            let eye = self.pan
                + Vec3::new(
                    self.zoom * self.pitch.cos() * self.yaw.sin(),
                    -self.zoom * self.pitch.cos() * self.yaw.cos(),
                    self.zoom * self.pitch.sin(),
                );
            let view = Mat4::look_at_rh(eye, self.pan, Vec3::Z);
            let proj = Mat4::perspective_rh(45.0_f32.to_radians(), aspect, 0.5, 100_000.0);
            proj * view
        }
    }

    pub fn screen_to_world_xy(&self, screen_pos: egui::Pos2, rect: egui::Rect) -> Option<Vec2> {
        let ndc_x = ((screen_pos.x - rect.left()) / rect.width().max(1.0)) * 2.0 - 1.0;
        let ndc_y = 1.0 - ((screen_pos.y - rect.top()) / rect.height().max(1.0)) * 2.0;
        let aspect = rect.width() / rect.height().max(1.0);

        if self.is_plan_view {
            let half_h = self.zoom * 0.5;
            let half_w = half_h * aspect;
            Some(Vec2::new(self.pan.x + ndc_x * half_w, self.pan.y + ndc_y * half_h))
        } else {
            let inv_vp = self.build_view_proj(aspect).inverse();
            let near = inv_vp.project_point3(Vec3::new(ndc_x, ndc_y, 0.0));
            let far = inv_vp.project_point3(Vec3::new(ndc_x, ndc_y, 1.0));
            let dir = far - near;
            if dir.z.abs() < 1e-6 {
                return None;
            }
            let t = (self.pan.z - near.z) / dir.z;
            if t < 0.0 {
                return None;
            }
            let hit = near + dir * t;
            Some(Vec2::new(hit.x, hit.y))
        }
    }

    pub fn world_xy_to_screen(&self, world_xy: Vec2, rect: egui::Rect) -> Option<egui::Pos2> {
        let aspect = rect.width() / rect.height().max(1.0);
        let z = self
            .active_surface()
            .spatial
            .sample_at(world_xy)
            .map(|s| s.rl - self.bundle.origin_offset.z as f32)
            .unwrap_or(self.pan.z);
        let clip = self
            .build_view_proj(aspect)
            .project_point3(Vec3::new(world_xy.x, world_xy.y, z));
        if clip.z < 0.0 || clip.z > 1.0 {
            return None;
        }
        let sx = rect.left() + (clip.x + 1.0) * 0.5 * rect.width();
        let sy = rect.top() + (1.0 - clip.y) * 0.5 * rect.height();
        Some(egui::pos2(sx, sy))
    }
}
impl eframe::App for LandXmlViewerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::SidePanel::left("controls").default_width(305.0).show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.heading("12da LandXML TIN Viewer");

                if ui.button("📂 Open LandXML / 12da...").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("12da & LandXML", &["xml", "12da"])
                        .pick_file()
                    {
                        let is_12da = path
                            .extension()
                            .and_then(|e| e.to_str())
                            .map(|e| e.eq_ignore_ascii_case("12da"))
                            .unwrap_or(false);

                        match std::fs::read_to_string(&path)
                            .map_err(|e| e.to_string())
                            .and_then(|txt| {
                                if is_12da {
                                    parse_12da_bundle(&txt).map_err(|e| e.to_string())
                                } else {
                                    parse_landxml_bundle(&txt).map_err(|e| e.to_string())
                                }
                            }) {
                            Ok(bundle) => {
                                let first = &bundle.surfaces[0];
                                self.clip_min_x = first.min_bounds.x;
                                self.clip_max_x = first.max_bounds.x;
                                self.clip_min_y = first.min_bounds.y;
                                self.clip_max_y = first.max_bounds.y;
                                let c = (first.min_bounds + first.max_bounds) * 0.5;
                                self.profile.start = Vec2::new(first.min_bounds.x, c.y);
                                self.profile.end = Vec2::new(first.max_bounds.x, c.y);
                                self.active_surface_idx = 0;
                                self.reference_surface_idx = None;
                                self.custom_polygon.clear();
                                self.selected_boundary_idx = if bundle.boundaries.is_empty() { None } else { Some(0) };
                                self.poly_clip_enabled = self.selected_boundary_idx.is_some();
                                self.bundle = bundle;
                                self.profile.reset_zoom();
                                self.zoom_extents();
                                self.sync_polygon_buffer();
                                self.recompute_cut_fill_and_upload(true);
                                self.status_message = format!("Loaded {} surface(s)", self.bundle.surfaces.len());
                            }
                            Err(err) => self.status_message = format!("Load error: {}", err),
                        }
                    }
				}
				if ui.button("➕ Add Surface File (.xml / .12da)...").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("12da & LandXML", &["xml", "12da"])
                        .pick_file()
                    {
                        let is_12da = path
                            .extension()
                            .and_then(|e| e.to_str())
                            .map(|e| e.eq_ignore_ascii_case("12da"))
                            .unwrap_or(false);

                        match std::fs::read_to_string(&path)
                            .map_err(|e| e.to_string())
                            .and_then(|txt| {
                                if is_12da {
                                    parse_12da_bundle(&txt).map_err(|e| e.to_string())
                                } else {
                                    parse_landxml_bundle(&txt).map_err(|e| e.to_string())
                                }
                            }) {
                            Ok(incoming) => {
                                let prev_len = self.bundle.surfaces.len();
                                self.bundle.append_bundle(incoming);
                                self.clip_min_x = self.bundle.global_min.x;
                                self.clip_max_x = self.bundle.global_max.x;
                                self.clip_min_y = self.bundle.global_min.y;
                                self.clip_max_y = self.bundle.global_max.y;

                                if self.reference_surface_idx.is_none()
                                    && self.bundle.surfaces.len() > prev_len
                                {
                                    self.reference_surface_idx = Some(prev_len);
                                    self.shading_mode = ShadingMode::CutFill;
                                }
                                self.recompute_cut_fill_and_upload(false);
                                self.status_message = format!(
                                    "Total {} surface(s) loaded",
                                    self.bundle.surfaces.len()
                                );
                            }
                            Err(err) => self.status_message = format!("Add error: {}", err),
                        }
                    }
                }


                ui.label(egui::RichText::new(&self.status_message).small().weak());

                ui.separator();
                ui.strong("Surfaces");
                let mut chosen_active = self.active_surface_idx;
                egui::ComboBox::from_label("Active Surface")
                    .selected_text(&self.bundle.surfaces[chosen_active].name)
                    .show_ui(ui, |ui| {
                        for (i, surf) in self.bundle.surfaces.iter().enumerate() {
                            ui.selectable_value(&mut chosen_active, i, &surf.name);
                        }
                    });
                if chosen_active != self.active_surface_idx {
                    self.switch_active_surface(chosen_active);
                }

                let mut chosen_ref = self.reference_surface_idx;
                let ref_label = chosen_ref
                    .and_then(|i| self.bundle.surfaces.get(i))
                    .map(|s| s.name.as_str())
                    .unwrap_or("None (Single Surface)");
                egui::ComboBox::from_label("Reference (Cut/Fill)")
                    .selected_text(ref_label)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut chosen_ref, None, "None (Single Surface)");
                        for (i, surf) in self.bundle.surfaces.iter().enumerate() {
                            if i != self.active_surface_idx {
                                ui.selectable_value(&mut chosen_ref, Some(i), &surf.name);
                            }
                        }
                    });
                if chosen_ref != self.reference_surface_idx {
                    self.reference_surface_idx = chosen_ref;
                    if chosen_ref.is_some() {
                        self.shading_mode = ShadingMode::CutFill;
                    } else if self.shading_mode == ShadingMode::CutFill {
                        self.shading_mode = ShadingMode::Elevation;
                    }
                    self.recompute_cut_fill_and_upload(false);
                }

                if let Some(ref_idx) = self.reference_surface_idx {
                    if let Some(ref_surf) = self.bundle.surfaces.get(ref_idx) {
                        let clip = self.current_clip_rules();
                        let vols = calculate_volumes(self.active_surface(), ref_surf, &clip);
                        ui.group(|ui| {
                            ui.strong("Clipped Volume Summary");
                            egui::Grid::new("vol_grid").num_columns(2).show(ui, |ui| {
                                ui.label("Cut Volume:");
                                ui.colored_label(egui::Color32::from_rgb(245, 95, 95), format!("{:.2} m³", vols.cut_m3));
                                ui.end_row();
                                ui.label("Fill Volume:");
                                ui.colored_label(egui::Color32::from_rgb(95, 175, 250), format!("{:.2} m³", vols.fill_m3));
                                ui.end_row();
                                ui.label("Net (Fill - Cut):");
                                ui.strong(format!("{:+.2} m³", vols.net_m3));
                                ui.end_row();
                                ui.label("Clipped Area:");
                                ui.label(format!("{:.1} m²", vols.area_m2));
                                ui.end_row();
                            });
                        });
                    }
                }

                ui.separator();
                ui.strong("Navigation & Tools");
                ui.horizontal(|ui| {
                    if ui.button("Zoom Extents").clicked() {
                        self.zoom_extents();
                    }
                    ui.selectable_value(&mut self.active_tool, ActiveTool::Navigate, "Pan/Orbit");
                    ui.selectable_value(&mut self.active_tool, ActiveTool::ZoomWindow, "Zoom Box");
                });
                ui.checkbox(&mut self.is_plan_view, "Top-Down Plan View (Ortho)");

                ui.separator();
                ui.strong("Cross-Section Profile");
                ui.checkbox(&mut self.profile.show, "Show Cross-Section Profile");
                if self.profile.show {
                    ui.checkbox(&mut self.profile.all_surfaces, "Plot All Loaded Surfaces");
                    let editing = self.active_tool == ActiveTool::EditSectionLine;
                    if ui.selectable_label(editing, "✏ Edit Line (Click A -> B)").clicked() {
                        self.active_tool = if editing {
                            ActiveTool::Navigate
                        } else {
                            self.profile.click_step = 0;
                            ActiveTool::EditSectionLine
                        };
                    }
                }
                ui.separator();
                ui.strong("Shading & Contours");
                egui::ComboBox::from_label("Color Ramp")
                    .selected_text(self.shading_mode.label())
                    .show_ui(ui, |ui| {
                        for mode in [
                            ShadingMode::Elevation,
                            ShadingMode::CutFill,
                            ShadingMode::SlopeAngle,
                            ShadingMode::Aspect,
                            ShadingMode::ElevationBands,
                        ] {
                            ui.selectable_value(&mut self.shading_mode, mode, mode.label());
                        }
                    });
                ui.add(egui::Slider::new(&mut self.contour_interval, 0.0..=5.0).text("Contour / Isopach (m)"));
                ui.add(egui::Slider::new(&mut self.wireframe_alpha, 0.0..=1.0).text("TIN Wireframe"));
                if self.shading_mode == ShadingMode::ElevationBands {
                    ui.add(egui::Slider::new(&mut self.band_step, 0.25..=10.0).text("Band Step (m)"));
                }
                if self.shading_mode == ShadingMode::CutFill {
                    ui.add(egui::Slider::new(&mut self.cut_fill_range, 0.25..=20.0).text("Cut/Fill Max ±(m)"));
                }

                ui.separator();
                ui.strong("Plan-View Polygon Clipping");
                if ui.checkbox(&mut self.poly_clip_enabled, "Enable Polygon Clip").changed() {
                    self.sync_polygon_buffer();
                }
                if !self.bundle.boundaries.is_empty() {
                    let mut sel = self.selected_boundary_idx;
                    let b_name = sel
                        .and_then(|i| self.bundle.boundaries.get(i))
                        .map(|b| b.name.as_str())
                        .unwrap_or("Custom Drawn Polygon");
                    egui::ComboBox::from_label("12da String")
                        .selected_text(b_name)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut sel, None, "Custom Drawn Polygon");
                            for (i, b) in self.bundle.boundaries.iter().enumerate() {
                                ui.selectable_value(&mut sel, Some(i), &b.name);
                            }
                        });
                    if sel != self.selected_boundary_idx {
                        self.selected_boundary_idx = sel;
                        self.poly_clip_enabled = true;
                        self.sync_polygon_buffer();
                    }
                }
                ui.horizontal(|ui| {
                    let drawing = self.active_tool == ActiveTool::DrawPolygon;
                    if ui.selectable_label(drawing, "Draw Clip Poly").clicked() {
                        self.active_tool = if drawing {
                            ActiveTool::Navigate
                        } else {
                            self.selected_boundary_idx = None;
                            self.poly_clip_enabled = true;
                            ActiveTool::DrawPolygon
                        };
                    }
                    if ui.button("Clear Poly").clicked() {
                        self.custom_polygon.clear();
                        self.selected_boundary_idx = None;
                        self.sync_polygon_buffer();
                    }
                });

                ui.separator();
                ui.strong("Export TIN / Contours / Isopachs");
                egui::ComboBox::from_label("Format")
                    .selected_text(self.export_format.label())
                    .show_ui(ui, |ui| {
                        for fmt in [ExportFormat::Dxf3dFace, ExportFormat::Ascii12da, ExportFormat::LandXml] {
                            ui.selectable_value(&mut self.export_format, fmt, fmt.label());
                        }
                    });
                ui.horizontal(|ui| {
                    ui.radio_value(&mut self.export_clipped_only, false, "Full Surface");
                    ui.radio_value(&mut self.export_clipped_only, true, "Clipped Only");
                });
                if self.export_format == ExportFormat::Dxf3dFace {
                    ui.checkbox(&mut self.export_include_contours, "Include Elevation Contours");
                    if self.reference_surface_idx.is_some() {
                        ui.checkbox(&mut self.export_include_isopachs, "Include Cut/Fill Isopachs");
                    }
                }
                if ui.button("💾 Export Surface...").clicked() {
                    let default_name = format!(
                        "{}_{}.{}",
                        self.active_surface().name.replace(' ', "_"),
                        if self.export_clipped_only { "clip" } else { "full" },
                        self.export_format.extension()
                    );
                    if let Some(path) = rfd::FileDialog::new()
                        .set_file_name(&default_name)
                        .add_filter(self.export_format.label(), &[self.export_format.extension()])
                        .save_file()
                    {
                        let clip = self.current_clip_rules();
                        let ref_surf = self.reference_surface_idx.and_then(|i| self.bundle.surfaces.get(i));
                        let opts = ExportOptions {
                            format: self.export_format,
                            clipped_only: self.export_clipped_only,
                            include_contours: self.export_include_contours,
                            include_isopachs: self.export_include_isopachs && ref_surf.is_some(),
                            contour_interval: self.contour_interval,
                        };
                        match export_surface(&path, self.active_surface(), ref_surf, self.bundle.origin_offset, &clip, &opts) {
                            Ok(n) => self.status_message = format!("Exported {} triangles", n),
                            Err(e) => self.status_message = format!("Export failed: {}", e),
                        }
                    }
                }

                ui.separator();
                ui.collapsing("XY Clip Box & Section Plane", |ui| {
                    let (g_min, g_max) = (self.bundle.global_min, self.bundle.global_max);
                    ui.add(egui::Slider::new(&mut self.clip_min_x, g_min.x..=self.clip_max_x).text("Min E"));
                    ui.add(egui::Slider::new(&mut self.clip_max_x, self.clip_min_x..=g_max.x).text("Max E"));
                    ui.add(egui::Slider::new(&mut self.clip_min_y, g_min.y..=self.clip_max_y).text("Min N"));
                    ui.add(egui::Slider::new(&mut self.clip_max_y, self.clip_min_y..=g_max.y).text("Max N"));
                    ui.checkbox(&mut self.plane_clip_enabled, "Enable Section Plane Clip");
                    if self.plane_clip_enabled {
                        ui.add(egui::Slider::new(&mut self.plane_angle_deg, 0.0..=360.0).text("Azimuth"));
                        let r = (g_max - g_min).length() * 0.5;
                        ui.add(egui::Slider::new(&mut self.plane_offset, -r..=r).text("Offset (m)"));
                    }
                });
            });
        });
        // Bottom Cross-Section Profile Panel
        self.profile.draw(ctx, &self.bundle.surfaces, self.active_surface_idx, self.bundle.origin_offset);

        // Main 3D / Plan Viewport
        egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |ui| {
            let (rect, response) = ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());

            if response.hovered() {
                let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                if scroll != 0.0 {
                    self.zoom = (self.zoom * (1.0 - scroll * 0.0012)).clamp(2.0, 100_000.0);
                }
            }

            if response.clicked_by(egui::PointerButton::Primary) {
                if let Some(pos) = response.interact_pointer_pos() {
                    if let Some(w_xy) = self.screen_to_world_xy(pos, rect) {
                        match self.active_tool {
                            ActiveTool::DrawPolygon => {
                                self.custom_polygon.push(w_xy);
                                self.sync_polygon_buffer();
                            }
                            ActiveTool::EditSectionLine => {
                                if self.profile.click_step == 0 {
                                    self.profile.start = w_xy;
                                    self.profile.end = w_xy;
                                    self.profile.click_step = 1;
                                } else {
                                    self.profile.end = w_xy;
                                    self.profile.click_step = 0;
                                    self.active_tool = ActiveTool::Navigate;
                                    self.profile.reset_zoom();
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }

            if response.drag_started_by(egui::PointerButton::Primary) {
                if let Some(pos) = response.interact_pointer_pos() {
                    if self.profile.show {
                        let s_a = self.world_xy_to_screen(self.profile.start, rect);
                        let s_b = self.world_xy_to_screen(self.profile.end, rect);
                        if s_a.map(|p| p.distance(pos) < 12.0).unwrap_or(false) {
                            self.dragging_section_handle = DraggingSectionHandle::Start;
                        } else if s_b.map(|p| p.distance(pos) < 12.0).unwrap_or(false) {
                            self.dragging_section_handle = DraggingSectionHandle::End;
                        }
                    }
                    if self.dragging_section_handle == DraggingSectionHandle::None
                        && self.active_tool == ActiveTool::ZoomWindow
                    {
                        self.drag_start_screen = Some(pos);
                        self.drag_current_screen = Some(pos);
                    }
                }
            }

            if response.dragged_by(egui::PointerButton::Primary) {
                match self.dragging_section_handle {
                    DraggingSectionHandle::Start => {
                        if let Some(w_xy) = response.interact_pointer_pos().and_then(|p| self.screen_to_world_xy(p, rect)) {
                            self.profile.start = w_xy;
                            self.profile.reset_zoom();
                        }
                    }
                    DraggingSectionHandle::End => {
                        if let Some(w_xy) = response.interact_pointer_pos().and_then(|p| self.screen_to_world_xy(p, rect)) {
                            self.profile.end = w_xy;
                            self.profile.reset_zoom();
                        }
                    }
                    DraggingSectionHandle::None => {
                        if self.active_tool == ActiveTool::ZoomWindow {
                            self.drag_current_screen = response.interact_pointer_pos();
                        } else if self.active_tool == ActiveTool::Navigate {
                            let delta = response.drag_delta();
                            if self.is_plan_view {
                                let scale = self.zoom / rect.height().max(1.0);
                                self.pan.x -= delta.x * scale;
                                self.pan.y += delta.y * scale;
                            } else {
                                self.yaw -= delta.x * 0.008;
                                self.pitch = (self.pitch + delta.y * 0.008).clamp(0.05, 1.55);
                            }
                        }
                    }
                }
            }

            if response.drag_stopped() {
                self.dragging_section_handle = DraggingSectionHandle::None;
                if let (Some(p0), Some(p1)) = (self.drag_start_screen.take(), self.drag_current_screen.take()) {
                    if let (Some(w0), Some(w1)) = (self.screen_to_world_xy(p0, rect), self.screen_to_world_xy(p1, rect)) {
                        let center_xy = (w0 + w1) * 0.5;
                        let span_xy = (w1 - w0).abs();
                        if span_xy.x > 0.5 && span_xy.y > 0.5 {
                            self.pan.x = center_xy.x;
                            self.pan.y = center_xy.y;
                            let aspect = rect.width() / rect.height().max(1.0);
                            self.zoom = span_xy.y.max(span_xy.x / aspect).max(2.0);
                        }
                    }
                    self.active_tool = ActiveTool::Navigate;
                }
            }

            if self.active_tool == ActiveTool::EditSectionLine && self.profile.click_step == 1 {
                if let Some(w_xy) = response.hover_pos().and_then(|p| self.screen_to_world_xy(p, rect)) {
                    self.profile.end = w_xy;
                }
            }

            let aspect = rect.width() / rect.height().max(1.0);
            let rad = self.plane_angle_deg.to_radians();
            let active_surf = self.active_surface();
            let poly_count = self.active_polygon().map(|p| p.len() as f32).unwrap_or(0.0);

            let uniforms = Uniforms {
                view_proj: self.build_view_proj(aspect).to_cols_array_2d(),
                clip_box: [self.clip_min_x, self.clip_min_y, self.clip_max_x, self.clip_max_y],
                clip_plane: [rad.cos(), rad.sin(), self.plane_offset, if self.plane_clip_enabled { 1.0 } else { 0.0 }],
                shading_params: [
                    active_surf.min_bounds.z + self.bundle.origin_offset.z as f32,
                    active_surf.max_bounds.z + self.bundle.origin_offset.z as f32,
                    self.contour_interval,
                    self.wireframe_alpha,
                ],
                sun_dir: [-0.45, 0.55, 0.75, 0.0],
                mode_params: [self.shading_mode as u32 as f32, poly_count, self.band_step, self.cut_fill_range],
            };

            let commands = std::mem::take(&mut self.pending_gpu_cmds);
            ui.painter().add(egui_wgpu::Callback::new_paint_callback(rect, TinPaintCallback { uniforms, commands }));

            self.draw_viewport_overlays(&ui.painter_at(rect), rect, response.hover_pos());
        });
    }
}
impl LandXmlViewerApp {
    fn draw_viewport_overlays(&self, painter: &egui::Painter, rect: egui::Rect, hover_pos: Option<egui::Pos2>) {
        // 1. Active Clip Polygon
        if let Some(poly) = self.active_polygon() {
            let pts: Vec<egui::Pos2> = poly.iter().filter_map(|&pt| self.world_xy_to_screen(pt, rect)).collect();
            if pts.len() >= 2 {
			for pair in pts.windows(2) {
				painter.line_segment([pair[0], pair[1]], egui::Stroke::new(1.5, egui::Color32::from_rgb(255, 195, 50)));
			}
			if pts.len() >= 3 {
				painter.line_segment([*pts.last().unwrap(), pts[0]], egui::Stroke::new(1.5, egui::Color32::from_rgb(255, 195, 50)));
			}

            }
        }

        // 2. Cross-Section Line (A -> B) + Live Profile Cursor Reference Marker
        if self.profile.show {
            if let (Some(sa), Some(sb)) = (
                self.world_xy_to_screen(self.profile.start, rect),
                self.world_xy_to_screen(self.profile.end, rect),
            ) {
                painter.line_segment([sa, sb], egui::Stroke::new(2.0, egui::Color32::WHITE));
                painter.circle_stroke(sa, 6.0, egui::Stroke::new(2.0, egui::Color32::WHITE));
                painter.circle_stroke(sb, 6.0, egui::Stroke::new(2.0, egui::Color32::WHITE));
                painter.text(sa + egui::vec2(8.0, -8.0), egui::Align2::LEFT_BOTTOM, "A", egui::FontId::monospace(12.0), egui::Color32::WHITE);
                painter.text(sb + egui::vec2(8.0, -8.0), egui::Align2::LEFT_BOTTOM, "B", egui::FontId::monospace(12.0), egui::Color32::WHITE);

                if let Some(t) = self.profile.hover_t {
                    let ref_world_xy = self.profile.start.lerp(self.profile.end, t);
                    if let Some(s_ref) = self.world_xy_to_screen(ref_world_xy, rect) {
                        let marker_col = egui::Color32::from_rgb(60, 245, 100);
                        let dir = (sb - sa).normalized();
                        let perp = egui::vec2(-dir.y, dir.x);
                        painter.line_segment([s_ref - perp * 9.0, s_ref + perp * 9.0], egui::Stroke::new(2.5, marker_col));
                        painter.circle_filled(s_ref, 4.5, marker_col);
                        painter.text(
                            s_ref + perp * 12.0,
                            egui::Align2::LEFT_CENTER,
                            format!("Ch {:.1}m", self.profile.start.distance(ref_world_xy)),
                            egui::FontId::monospace(11.0),
                            marker_col,
                        );
                    }
                }
            }
        }

        // 3. Zoom Window Box
        if let (Some(p0), Some(p1)) = (self.drag_start_screen, self.drag_current_screen) {
            painter.rect_stroke(egui::Rect::from_two_pos(p0, p1), 0.0, egui::Stroke::new(1.5, egui::Color32::from_rgb(80, 200, 255)));
        }

        // 4. Cursor Readout HUD
        if let Some(pos) = hover_pos {
            if let Some(w_xy) = self.screen_to_world_xy(pos, rect) {
                let easting = w_xy.x as f64 + self.bundle.origin_offset.x;
                let northing = w_xy.y as f64 + self.bundle.origin_offset.y;
                let mut hud_lines = vec![format!("E: {:.3}   N: {:.3}", easting, northing)];

                if let Some(sample) = self.active_surface().spatial.sample_at(w_xy) {
                    if let Some(ref_surf) = self.reference_surface_idx.and_then(|i| self.bundle.surfaces.get(i)) {
                        if let Some(ref_s) = ref_surf.spatial.sample_at(w_xy) {
                            let dz = sample.rl - ref_s.rl;
                            let tag = if dz > 0.001 { "FILL" } else if dz < -0.001 { "CUT" } else { "ON GRADE" };
                            hud_lines.push(format!("{}: {:.3}m | {}: {:.3}m | ΔZ: {:+.3}m ({})", self.active_surface().name, sample.rl, ref_surf.name, ref_s.rl, dz, tag));
                        } else {
                            hud_lines.push(format!("RL: {:.3}m | Ref Surface: Outside TIN", sample.rl));
                        }
                    } else {
                        let ratio_str = match sample.one_in_x {
                            Some(x) if x < 9999.0 => format!("1 in {:.1}", x),
                            _ => "Flat".to_string(),
                        };
                        hud_lines.push(format!("RL: {:.3} m | Slope: {:.2}% ({:.2}° / {})", sample.rl, sample.slope_pct, sample.slope_deg, ratio_str));
                    }
                } else {
                    hud_lines.push("RL: --- (Outside TIN)".to_string());
                }

                let hud_pos = egui::pos2(rect.left() + 10.0, rect.bottom() - 48.0);
                painter.rect_filled(egui::Rect::from_min_size(hud_pos, egui::vec2(450.0, 40.0)), 4.0, egui::Color32::from_rgba_unmultiplied(15, 18, 22, 215));
                painter.text(hud_pos + egui::vec2(8.0, 5.0), egui::Align2::LEFT_TOP, hud_lines.join("\n"), egui::FontId::monospace(11.5), egui::Color32::WHITE);
            }
        }
    }
}

