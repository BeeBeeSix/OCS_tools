mod landxml;

use eframe::{egui, egui_wgpu};
use glam::{Mat4, Vec2, Vec3};
use landxml::{
    build_sample_landxml, calculate_volumes, parse_landxml_bundle, sample_section_profile,
    ClipRules, LandXmlBundle, TinVertex, VolumeSummary,
};
use wgpu::util::DeviceExt;

#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    view_proj: [[f32; 4]; 4],
    clip_box: [f32; 4],       // [min_x, min_y, max_x, max_y]
    clip_plane: [f32; 4],     // [nx, ny, dist, enabled]
    shading_params: [f32; 4], // [min_val, max_val, contour_interval, wireframe_alpha]
    sun_dir: [f32; 4],        // [dx, dy, dz, poly_len as u32 bits]
    mode_params: [u32; 4],    // [ramp_mode, has_ref_surface, band_count, 0]
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum ColorRampMode {
    Elevation = 0,
    CutFill = 1,
    SlopeAngle = 2,
    AspectDirection = 3,
    ElevationBands = 4,
}

impl ColorRampMode {
    fn label(&self) -> &'static str {
        match self {
            Self::Elevation => "Elevation (Hypsometric)",
            Self::CutFill => "Cut / Fill Isopach (ΔZ)",
            Self::SlopeAngle => "Slope Angle (0°–45°)",
            Self::AspectDirection => "Aspect Direction (N/E/S/W)",
            Self::ElevationBands => "Discrete Elevation Bands",
        }
    }
}

struct TinRenderResources {
    pipeline: wgpu::RenderPipeline,
    vertex_buffer: wgpu::Buffer,
    index_buffer: wgpu::Buffer,
    num_indices: u32,
    uniform_buffer: wgpu::Buffer,
    poly_buffer: wgpu::Buffer,
    bind_group_layout: wgpu::BindGroupLayout,
    bind_group: wgpu::BindGroup,
}

struct TinPaintCallback {
    uniforms: Uniforms,
}

impl egui_wgpu::CallbackTrait for TinPaintCallback {
    fn prepare(
        &self,
        _device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen_descriptor: &egui_wgpu::ScreenDescriptor,
        _egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(res) = callback_resources.get::<TinRenderResources>() {
            queue.write_buffer(&res.uniform_buffer, 0, bytemuck::bytes_of(&self.uniforms));
        }
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        callback_resources: &egui_wgpu::CallbackResources,
    ) {
        if let Some(res) = callback_resources.get::<TinRenderResources>() {
            if res.num_indices == 0 {
                return;
            }
            render_pass.set_pipeline(&res.pipeline);
            render_pass.set_bind_group(0, &res.bind_group, &[]);
            render_pass.set_vertex_buffer(0, res.vertex_buffer.slice(..));
            render_pass.set_index_buffer(res.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
            render_pass.draw_indexed(0..res.num_indices, 0, 0..1);
        }
    }
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum InteractionTool {
    Navigate,
    ZoomWindow,
    DrawClipPoly,
    EditSectionLine,
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum DragHandle {
    None,
    SectionA,
    SectionB,
}

pub struct LandXmlViewerApp {
    bundle: LandXmlBundle,
    active_surface_idx: usize,
    ref_surface_idx: Option<usize>,
    delta_range: (f32, f32),
    volume_summary: Option<VolumeSummary>,

    // Camera state
    yaw: f32,
    pitch: f32,
    zoom: f32,
    pan: Vec3,
    is_plan_view: bool,

    // Tools
    tool: InteractionTool,
    drag_start_screen: Option<egui::Pos2>,
    drag_current_screen: Option<egui::Pos2>,

    // Plan-view clipping
    clip_min_x: f32,
    clip_max_x: f32,
    clip_min_y: f32,
    clip_max_y: f32,
    plane_clip_enabled: bool,
    plane_angle_deg: f32,
    plane_offset: f32,

    // Arbitrary polygon clip
    selected_boundary_idx: Option<usize>,
    custom_poly: Vec<Vec2>,
    poly_dirty: bool,

    // Cross-section profile state
    show_section_panel: bool,
    section_start: Vec2,
    section_end: Vec2,
    section_pending_a: Option<Vec2>,
    dragging_handle: DragHandle,
    section_exaggeration: f32,

    // Shading state
    ramp_mode: ColorRampMode,
    contour_interval: f32,
    wireframe_alpha: f32,
    band_count: u32,
    cut_fill_sym_limit: f32,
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

        let initial_poly = [0.0f32; 4];
        let poly_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("TIN Clip Poly Storage"),
            contents: bytemuck::cast_slice(&initial_poly),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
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
                        min_binding_size: None,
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

        let bind_group = Self::create_bind_group(device, &bind_group_layout, &uniform_buffer, &poly_buffer);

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
                        0 => Float32x3,
                        1 => Float32x3,
                        2 => Float32,
                        3 => Float32x3,
                        4 => Float32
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

        let surf = &bundle.surfaces[0];
        let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("TIN Vertex Buffer"),
            contents: bytemuck::cast_slice(&surf.vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });

        let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("TIN Index Buffer"),
            contents: bytemuck::cast_slice(&surf.indices),
            usage: wgpu::BufferUsages::INDEX,
        });

        wgpu_state.renderer.write().callback_resources.insert(TinRenderResources {
            pipeline,
            vertex_buffer,
            index_buffer,
            num_indices: surf.indices.len() as u32,
            uniform_buffer,
            poly_buffer,
            bind_group_layout,
            bind_group,
        });

        let center = (bundle.global_min + bundle.global_max) * 0.5;
        let span = bundle.global_max - bundle.global_min;
        let extent = span.x.max(span.y).max(20.0) * 1.15;

        let section_start = Vec2::new(bundle.global_min.x + span.x * 0.1, center.y);
        let section_end = Vec2::new(bundle.global_max.x - span.x * 0.1, center.y);

        let mut app = Self {
            bundle,
            active_surface_idx: 0,
            ref_surface_idx: None,
            delta_range: (-2.0, 2.0),
            volume_summary: None,
            yaw: 0.0,
            pitch: 1.55,
            zoom: extent,
            pan: center,
            is_plan_view: true,
            tool: InteractionTool::Navigate,
            drag_start_screen: None,
            drag_current_screen: None,
            clip_min_x: 0.0,
            clip_max_x: 0.0,
            clip_min_y: 0.0,
            clip_max_y: 0.0,
            plane_clip_enabled: false,
            plane_angle_deg: 0.0,
            plane_offset: 0.0,
            selected_boundary_idx: None,
            custom_poly: Vec::new(),
            poly_dirty: false,
            show_section_panel: true,
            section_start,
            section_end,
            section_pending_a: None,
            dragging_handle: DragHandle::None,
            section_exaggeration: 2.0,
            ramp_mode: ColorRampMode::Elevation,
            contour_interval: 0.5,
            wireframe_alpha: 0.25,
            band_count: 10,
            cut_fill_sym_limit: 2.0,
        };

        app.reset_clip_bounds();
        if app.bundle.surfaces.len() >= 2 {
            app.active_surface_idx = 1;
            app.ref_surface_idx = Some(0);
            app.ramp_mode = ColorRampMode::CutFill;
            app.recompute_comparison();
        }
        app
    }

    fn create_bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniform_buffer: &wgpu::Buffer,
        poly_buffer: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("TIN BindGroup"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: poly_buffer.as_entire_binding(),
                },
            ],
        })
    }

    fn reset_clip_bounds(&mut self) {
        self.clip_min_x = self.bundle.global_min.x;
        self.clip_max_x = self.bundle.global_max.x;
        self.clip_min_y = self.bundle.global_min.y;
        self.clip_max_y = self.bundle.global_max.y;
    }

    fn active_poly(&self) -> &[Vec2] {
        if !self.custom_poly.is_empty() {
            &self.custom_poly
        } else if let Some(idx) = self.selected_boundary_idx {
            self.bundle
                .boundaries
                .get(idx)
                .map(|b| b.points.as_slice())
                .unwrap_or(&[])
        } else {
            &[]
        }
    }

    fn recompute_comparison(&mut self) {
        let act_idx = self.active_surface_idx;
        if let Some(ref_idx) = self.ref_surface_idx {
            if ref_idx != act_idx && ref_idx < self.bundle.surfaces.len() {
                let (left, right) = if act_idx < ref_idx {
                    let (a, b) = self.bundle.surfaces.split_at_mut(ref_idx);
                    (&mut a[act_idx], &b[0])
                } else {
                    let (a, b) = self.bundle.surfaces.split_at_mut(act_idx);
                    (&mut b[0], &a[ref_idx])
                };
                let (min_d, max_d) = left.compute_cut_fill_against(right);
                self.delta_range = (min_d, max_d);
                let lim = min_d.abs().max(max_d.abs()).max(0.25);
                self.cut_fill_sym_limit = (lim * 10.0).ceil() / 10.0;
                self.recompute_volumes();
                return;
            }
        }
        if let Some(surf) = self.bundle.surfaces.get_mut(act_idx) {
            surf.clear_cut_fill();
        }
        self.volume_summary = None;
    }

    fn recompute_volumes(&mut self) {
        let act_idx = self.active_surface_idx;
        let Some(ref_idx) = self.ref_surface_idx else {
            self.volume_summary = None;
            return;
        };
        if ref_idx == act_idx || ref_idx >= self.bundle.surfaces.len() {
            self.volume_summary = None;
            return;
        }
        let rad = self.plane_angle_deg.to_radians();
        let poly = self.active_poly();
        let clip = ClipRules {
            clip_box: [self.clip_min_x, self.clip_min_y, self.clip_max_x, self.clip_max_y],
            clip_plane: [
                rad.cos(),
                rad.sin(),
                self.plane_offset,
                if self.plane_clip_enabled { 1.0 } else { 0.0 },
            ],
            polygon: if poly.len() >= 3 { Some(poly) } else { None },
        };
        let summary = calculate_volumes(
            &self.bundle.surfaces[act_idx],
            &self.bundle.surfaces[ref_idx],
            &clip,
        );
        self.volume_summary = Some(summary);
    }

    fn upload_active_mesh(&self, frame: &eframe::Frame) {
        let Some(wgpu_state) = frame.wgpu_render_state() else {
            return;
        };
        let surf = &self.bundle.surfaces[self.active_surface_idx];
        let device = &wgpu_state.device;

        let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("TIN Vertex Buffer"),
            contents: bytemuck::cast_slice(&surf.vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("TIN Index Buffer"),
            contents: bytemuck::cast_slice(&surf.indices),
            usage: wgpu::BufferUsages::INDEX,
        });

        let mut renderer = wgpu_state.renderer.write();
        if let Some(res) = renderer.callback_resources.get_mut::<TinRenderResources>() {
            res.vertex_buffer = vertex_buffer;
            res.index_buffer = index_buffer;
            res.num_indices = surf.indices.len() as u32;
        }
    }

    fn upload_clip_poly(&mut self, frame: &eframe::Frame) {
        if !self.poly_dirty {
            return;
        }
        self.poly_dirty = false;
        let Some(wgpu_state) = frame.wgpu_render_state() else {
            return;
        };
        let device = &wgpu_state.device;
        let poly = self.active_poly();
        let mut flat: Vec<f32> = Vec::with_capacity((poly.len().max(1)) * 2);
        if poly.is_empty() {
            flat.extend_from_slice(&[0.0, 0.0, 0.0, 0.0]);
        } else {
            for p in poly {
                flat.push(p.x);
                flat.push(p.y);
            }
        }

        let poly_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("TIN Clip Poly Storage"),
            contents: bytemuck::cast_slice(&flat),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        });

        let mut renderer = wgpu_state.renderer.write();
        if let Some(res) = renderer.callback_resources.get_mut::<TinRenderResources>() {
            res.bind_group = Self::create_bind_group(
                device,
                &res.bind_group_layout,
                &res.uniform_buffer,
                &poly_buffer,
            );
            res.poly_buffer = poly_buffer;
        }
    }

    fn zoom_extents(&mut self) {
        let surf = &self.bundle.surfaces[self.active_surface_idx];
        let center = (surf.min_bounds + surf.max_bounds) * 0.5;
        let span = surf.max_bounds - surf.min_bounds;
        self.pan = center;
        self.zoom = span.x.max(span.y).max(10.0) * 1.15;
    }

    fn build_view_proj(&self, aspect: f32) -> Mat4 {
        if self.is_plan_view {
            let half_h = self.zoom * 0.5;
            let half_w = half_h * aspect;
            Mat4::orthographic_rh(
                self.pan.x - half_w,
                self.pan.x + half_w,
                self.pan.y - half_h,
                self.pan.y + half_h,
                -10_000.0,
                10_000.0,
            )
        } else {
            let eye = self.pan
                + Vec3::new(
                    self.zoom * self.pitch.cos() * self.yaw.sin(),
                    -self.zoom * self.pitch.cos() * self.yaw.cos(),
                    self.zoom * self.pitch.sin(),
                );
            let view = Mat4::look_at_rh(eye, self.pan, Vec3::Z);
            let proj = Mat4::perspective_rh(45.0_f32.to_radians(), aspect, 0.5, 50_000.0);
            proj * view
        }
    }

    fn screen_to_world_xy(&self, pos: egui::Pos2, rect: egui::Rect) -> Option<Vec2> {
        let aspect = rect.width() / rect.height().max(1.0);
        let ndc_x = ((pos.x - rect.left()) / rect.width().max(1.0)) * 2.0 - 1.0;
        let ndc_y = 1.0 - ((pos.y - rect.top()) / rect.height().max(1.0)) * 2.0;

        if self.is_plan_view {
            let half_h = self.zoom * 0.5;
            let half_w = half_h * aspect;
            Some(Vec2::new(
                self.pan.x + ndc_x * half_w,
                self.pan.y + ndc_y * half_h,
            ))
        } else {
            let inv_vp = self.build_view_proj(aspect).inverse();
            let near = inv_vp.project_point3(Vec3::new(ndc_x, ndc_y, 0.0));
            let far = inv_vp.project_point3(Vec3::new(ndc_x, ndc_y, 1.0));
            let dir = far - near;
            if dir.z.abs() < 1e-6 {
                return None;
            }
            let z_plane = self.pan.z;
            let t = (z_plane - near.z) / dir.z;
            if t < 0.0 {
                return None;
            }
            let hit = near + dir * t;
            Some(Vec2::new(hit.x, hit.y))
        }
    }

    fn world_xy_to_screen(&self, p: Vec2, rect: egui::Rect) -> Option<egui::Pos2> {
        let aspect = rect.width() / rect.height().max(1.0);
        let vp = self.build_view_proj(aspect);
        let clip = vp * Vec3::new(p.x, p.y, self.pan.z).extend(1.0);
        if clip.w <= 1e-5 {
            return None;
        }
        let ndc = clip.truncate() / clip.w;
        let sx = rect.left() + (ndc.x * 0.5 + 0.5) * rect.width();
        let sy = rect.top() + (0.5 - ndc.y * 0.5) * rect.height();
        Some(egui::pos2(sx, sy))
    }

    fn draw_cross_section_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.strong("Cross-Section Profile");
            let len = self.section_start.distance(self.section_end);
            let e_a = self.section_start.x as f64 + self.bundle.origin_offset.x;
            let n_a = self.section_start.y as f64 + self.bundle.origin_offset.y;
            let e_b = self.section_end.x as f64 + self.bundle.origin_offset.x;
            let n_b = self.section_end.y as f64 + self.bundle.origin_offset.y;
            ui.label(format!(
                "Length: {:.2} m | A: ({:.1}, {:.1}) → B: ({:.1}, {:.1})",
                len, e_a, n_a, e_b, n_b
            ));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("✕").clicked() {
                    self.show_section_panel = false;
                }
                ui.add(
                    egui::Slider::new(&mut self.section_exaggeration, 0.5..=20.0)
                        .logarithmic(true)
                        .text("V.Exag"),
                );
            });
        });

        let avail = ui.available_size();
        let (plot_rect, response) = ui.allocate_exact_size(
            egui::vec2(avail.x, avail.y.max(80.0)),
            egui::Sense::hover(),
        );
        let painter = ui.painter_at(plot_rect);
        painter.rect_filled(plot_rect, 2.0, egui::Color32::from_rgb(20, 22, 26));
        painter.rect_stroke(
            plot_rect,
            2.0,
            egui::Stroke::new(1.0, egui::Color32::from_gray(65)),
        );

        let num_samples = (plot_rect.width() as usize).clamp(64, 512);
        let (total_len, profiles) = sample_section_profile(
            &self.bundle.surfaces,
            self.section_start,
            self.section_end,
            num_samples,
        );

        let mut min_z = f32::MAX;
        let mut max_z = f32::MIN;
        for prof in &profiles {
            for &(_, rl_opt) in &prof.points {
                if let Some(rl) = rl_opt {
                    min_z = min_z.min(rl);
                    max_z = max_z.max(rl);
                }
            }
        }

        if min_z > max_z || total_len < 1e-3 {
            painter.text(
                plot_rect.center(),
                egui::Align2::CENTER_CENTER,
                "Section line does not intersect loaded surfaces",
                egui::FontId::proportional(13.0),
                egui::Color32::GRAY,
            );
            return;
        }

        let z_pad = ((max_z - min_z) * 0.12).max(0.25);
        min_z -= z_pad;
        max_z += z_pad;
        let z_span = (max_z - min_z).max(0.1);

        let margin_l = 52.0;
        let margin_r = 16.0;
        let margin_t = 14.0;
        let margin_b = 24.0;
        let inner = egui::Rect::from_min_max(
            egui::pos2(plot_rect.left() + margin_l, plot_rect.top() + margin_t),
            egui::pos2(plot_rect.right() - margin_r, plot_rect.bottom() - margin_b),
        );

        if inner.width() < 20.0 || inner.height() < 20.0 {
            return;
        }

        // Grid & elevation ticks
        let grid_steps = 4;
        for i in 0..=grid_steps {
            let t = i as f32 / grid_steps as f32;
            let y = inner.bottom() - t * inner.height();
            let z_val = min_z + t * z_span;
            painter.line_segment(
                [egui::pos2(inner.left(), y), egui::pos2(inner.right(), y)],
                egui::Stroke::new(1.0, egui::Color32::from_gray(40)),
            );
            painter.text(
                egui::pos2(inner.left() - 6.0, y),
                egui::Align2::RIGHT_CENTER,
                format!("{:.2}", z_val),
                egui::FontId::monospace(10.0),
                egui::Color32::from_gray(170),
            );
        }

        // Chainage ticks
        for i in 0..=grid_steps {
            let t = i as f32 / grid_steps as f32;
            let x = inner.left() + t * inner.width();
            let ch_val = t * total_len;
            painter.line_segment(
                [egui::pos2(x, inner.top()), egui::pos2(x, inner.bottom())],
                egui::Stroke::new(1.0, egui::Color32::from_gray(35)),
            );
            painter.text(
                egui::pos2(x, inner.bottom() + 4.0),
                egui::Align2::CENTER_TOP,
                format!("{:.1}m", ch_val),
                egui::FontId::monospace(10.0),
                egui::Color32::from_gray(170),
            );
        }

        // Distinct palette for 1 or more surfaces
        let palette = [
            egui::Color32::from_rgb(235, 80, 75),   // Red (e.g., Natural Ground)
            egui::Color32::from_rgb(70, 225, 110),  // Green (e.g., Design Surface)
            egui::Color32::from_rgb(80, 175, 255),  // Cyan/Blue
            egui::Color32::from_rgb(245, 195, 65),  // Amber
            egui::Color32::from_rgb(210, 110, 245), // Violet
        ];

        // Plot each surface polyline
        let mut legend_x = inner.left() + 8.0;
        for (s_idx, prof) in profiles.iter().enumerate() {
            let color = palette[s_idx % palette.len()];
            let stroke_w = if s_idx == self.active_surface_idx { 2.4 } else { 1.7 };
            let mut segment: Vec<egui::Pos2> = Vec::new();

            for &(ch, rl_opt) in &prof.points {
                if let Some(rl) = rl_opt {
                    let sx = inner.left() + (ch / total_len) * inner.width();
                    let sy = inner.bottom() - ((rl - min_z) / z_span) * inner.height();
                    segment.push(egui::pos2(sx, sy));
                } else if segment.len() >= 2 {
                    painter.add(egui::Shape::line(
                        std::mem::take(&mut segment),
                        egui::Stroke::new(stroke_w, color),
                    ));
                } else {
                    segment.clear();
                }
            }
            if segment.len() >= 2 {
                painter.add(egui::Shape::line(segment, egui::Stroke::new(stroke_w, color)));
            }

            // Legend entry
            let label = format!("■ {}", prof.name);
            painter.text(
                egui::pos2(legend_x, inner.top() + 4.0),
                egui::Align2::LEFT_TOP,
                &label,
                egui::FontId::proportional(11.5),
                color,
            );
            legend_x += (label.len() as f32) * 6.8 + 16.0;
        }

        // Hover crosshair & multi-surface elevation readout
        if let Some(hover_pos) = response.hover_pos() {
            if inner.contains(hover_pos) {
                let t = ((hover_pos.x - inner.left()) / inner.width()).clamp(0.0, 1.0);
                let ch = t * total_len;
                let sample_idx = ((t * (num_samples - 1) as f32).round() as usize)
                    .min(num_samples - 1);

                painter.line_segment(
                    [
                        egui::pos2(hover_pos.x, inner.top()),
                        egui::pos2(hover_pos.x, inner.bottom()),
                    ],
                    egui::Stroke::new(1.0, egui::Color32::from_white_alpha(130)),
                );

                let mut readout = format!("Ch: {:.2}m", ch);
                let mut act_rl = None;
                let mut ref_rl = None;

                for (s_idx, prof) in profiles.iter().enumerate() {
                    if let Some((_, Some(rl))) = prof.points.get(sample_idx) {
                        readout.push_str(&format!(" | {}: {:.3}", prof.name, rl));
                        if s_idx == self.active_surface_idx {
                            act_rl = Some(*rl);
                        }
                        if Some(s_idx) == self.ref_surface_idx {
                            ref_rl = Some(*rl);
                        }
                        let sy = inner.bottom() - ((*rl - min_z) / z_span) * inner.height();
                        painter.circle_filled(
                            egui::pos2(hover_pos.x, sy),
                            3.5,
                            palette[s_idx % palette.len()],
                        );
                    }
                }
                if let (Some(a), Some(r)) = (act_rl, ref_rl) {
                    let dz = a - r;
                    readout.push_str(&format!(" | ΔZ: {:+.3}m", dz));
                }

                painter.text(
                    egui::pos2(inner.right() - 6.0, inner.top() + 4.0),
                    egui::Align2::RIGHT_TOP,
                    readout,
                    egui::FontId::monospace(11.0),
                    egui::Color32::WHITE,
                );
            }
        }
    }
}

impl eframe::App for LandXmlViewerApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.upload_clip_poly(frame);

        let mut clip_changed = false;

        egui::SidePanel::left("controls")
            .default_width(290.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.heading("12da TIN Viewer");

                    if ui.button("📂 Open LandXML (.xml)...").clicked() {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("LandXML", &["xml"])
                            .pick_file()
                        {
                            if let Ok(content) = std::fs::read_to_string(&path) {
                                if let Ok(new_bundle) = parse_landxml_bundle(&content) {
                                    self.bundle = new_bundle;
                                    self.active_surface_idx = 0;
                                    self.ref_surface_idx = None;
                                    self.selected_boundary_idx = None;
                                    self.custom_poly.clear();
                                    self.poly_dirty = true;
                                    let center = (self.bundle.global_min + self.bundle.global_max) * 0.5;
                                    let span = self.bundle.global_max - self.bundle.global_min;
                                    self.section_start = Vec2::new(self.bundle.global_min.x + span.x * 0.1, center.y);
                                    self.section_end = Vec2::new(self.bundle.global_max.x - span.x * 0.1, center.y);
                                    self.reset_clip_bounds();
                                    self.zoom_extents();
                                    self.recompute_comparison();
                                    self.upload_active_mesh(frame);
                                }
                            }
                        }
                    }

                    ui.separator();
                    ui.strong("Surfaces");
                    let mut surface_changed = false;
                    let active_name = self.bundle.surfaces[self.active_surface_idx].name.clone();
                    egui::ComboBox::from_label("Active TIN")
                        .selected_text(active_name)
                        .show_ui(ui, |ui| {
                            for (i, s) in self.bundle.surfaces.iter().enumerate() {
                                if ui
                                    .selectable_value(&mut self.active_surface_idx, i, &s.name)
                                    .clicked()
                                {
                                    surface_changed = true;
                                }
                            }
                        });

                    let ref_label = self
                        .ref_surface_idx
                        .and_then(|i| self.bundle.surfaces.get(i))
                        .map(|s| s.name.as_str())
                        .unwrap_or("None (Single Surface)");
                    egui::ComboBox::from_label("Reference TIN")
                        .selected_text(ref_label)
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_value(&mut self.ref_surface_idx, None, "None (Single Surface)")
                                .clicked()
                            {
                                surface_changed = true;
                            }
                            for (i, s) in self.bundle.surfaces.iter().enumerate() {
                                if i != self.active_surface_idx {
                                    if ui
                                        .selectable_value(&mut self.ref_surface_idx, Some(i), &s.name)
                                        .clicked()
                                    {
                                        surface_changed = true;
                                    }
                                }
                            }
                        });

                    if surface_changed {
                        if self.ref_surface_idx.is_some() {
                            self.ramp_mode = ColorRampMode::CutFill;
                        } else if self.ramp_mode == ColorRampMode::CutFill {
                            self.ramp_mode = ColorRampMode::Elevation;
                        }
                        self.recompute_comparison();
                        self.upload_active_mesh(frame);
                    }

                    // Volume Calculation Summary Box
                    if let Some(vol) = &self.volume_summary {
                        ui.add_space(4.0);
                        egui::Frame::group(ui.style()).show(ui, |ui| {
                            ui.strong("Clipped Volume Summary");
                            ui.monospace(format!("Cut Volume : {:>11.2} m³", vol.cut_m3));
                            ui.monospace(format!("Fill Volume: {:>11.2} m³", vol.fill_m3));
                            let net_tag = if vol.net_m3 >= 0.0 { "FILL" } else { "CUT" };
                            ui.monospace(format!(
                                "Net Volume : {:>+11.2} m³ ({})",
                                vol.net_m3, net_tag
                            ));
                            ui.monospace(format!("Plan Area  : {:>11.2} m²", vol.area_m2));
                        });
                    }

                    ui.separator();
                    ui.strong("Navigation & Tools");
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut self.tool, InteractionTool::Navigate, "Orbit/Pan");
                        ui.selectable_value(&mut self.tool, InteractionTool::ZoomWindow, "Zoom Win");
                        if ui.button("Extents").clicked() {
                            self.zoom_extents();
                        }
                    });
                    ui.checkbox(&mut self.is_plan_view, "Top-Down Plan View (Ortho)");

                    ui.separator();
                    ui.strong("Cross-Section Profile");
                    ui.checkbox(&mut self.show_section_panel, "Show Cross-Section Panel");
                    if self.show_section_panel {
                        ui.horizontal(|ui| {
                            let is_editing = self.tool == InteractionTool::EditSectionLine;
                            if ui
                                .selectable_label(is_editing, "✏ Edit Line (Click A → B)")
                                .clicked()
                            {
                                self.tool = if is_editing {
                                    InteractionTool::Navigate
                                } else {
                                    self.section_pending_a = None;
                                    InteractionTool::EditSectionLine
                                };
                            }
                            if ui.button("Center").clicked() {
                                let center = (self.bundle.global_min + self.bundle.global_max) * 0.5;
                                let span = self.bundle.global_max - self.bundle.global_min;
                                self.section_start = Vec2::new(self.bundle.global_min.x + span.x * 0.1, center.y);
                                self.section_end = Vec2::new(self.bundle.global_max.x - span.x * 0.1, center.y);
                            }
                        });
                        ui.label("Tip: Drag A or B handles directly in Plan View.");
                    }

                    ui.separator();
                    ui.strong("Shading & Contours");
                    egui::ComboBox::from_label("Color Ramp")
                        .selected_text(self.ramp_mode.label())
                        .show_ui(ui, |ui| {
                            for mode in [
                                ColorRampMode::Elevation,
                                ColorRampMode::CutFill,
                                ColorRampMode::SlopeAngle,
                                ColorRampMode::AspectDirection,
                                ColorRampMode::ElevationBands,
                            ] {
                                if mode == ColorRampMode::CutFill && self.ref_surface_idx.is_none() {
                                    continue;
                                }
                                ui.selectable_value(&mut self.ramp_mode, mode, mode.label());
                            }
                        });

                    if self.ramp_mode == ColorRampMode::CutFill {
                        ui.add(
                            egui::Slider::new(&mut self.cut_fill_sym_limit, 0.1..=25.0)
                                .text("±Limit (m)"),
                        );
                    } else if self.ramp_mode == ColorRampMode::ElevationBands {
                        ui.add(egui::Slider::new(&mut self.band_count, 2..=30).text("Bands"));
                    }

                    ui.add(
                        egui::Slider::new(&mut self.contour_interval, 0.0..=10.0)
                            .text("Contour (m)"),
                    );
                    ui.add(
                        egui::Slider::new(&mut self.wireframe_alpha, 0.0..=1.0)
                            .text("TIN Triangles"),
                    );

                    ui.separator();
                    ui.strong("Plan-View Clipping");
                    if !self.bundle.boundaries.is_empty() {
                        let b_label = self
                            .selected_boundary_idx
                            .and_then(|i| self.bundle.boundaries.get(i))
                            .map(|b| b.name.as_str())
                            .unwrap_or("None");
                        egui::ComboBox::from_label("12da Boundary")
                            .selected_text(b_label)
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_value(&mut self.selected_boundary_idx, None, "None")
                                    .clicked()
                                {
                                    self.custom_poly.clear();
                                    self.poly_dirty = true;
                                    clip_changed = true;
                                }
                                for (i, b) in self.bundle.boundaries.iter().enumerate() {
                                    if ui
                                        .selectable_value(
                                            &mut self.selected_boundary_idx,
                                            Some(i),
                                            &b.name,
                                        )
                                        .clicked()
                                    {
                                        self.custom_poly.clear();
                                        self.poly_dirty = true;
                                        clip_changed = true;
                                    }
                                }
                            });
                    }

                    ui.horizontal(|ui| {
                        let drawing = self.tool == InteractionTool::DrawClipPoly;
                        if ui.selectable_label(drawing, "Draw Clip Poly").clicked() {
                            self.tool = if drawing {
                                InteractionTool::Navigate
                            } else {
                                self.custom_poly.clear();
                                self.selected_boundary_idx = None;
                                self.poly_dirty = true;
                                clip_changed = true;
                                InteractionTool::DrawClipPoly
                            };
                        }
                        if ui.button("Clear Poly").clicked() {
                            self.custom_poly.clear();
                            self.selected_boundary_idx = None;
                            self.poly_dirty = true;
                            clip_changed = true;
                            if self.tool == InteractionTool::DrawClipPoly {
                                self.tool = InteractionTool::Navigate;
                            }
                        }
                    });

                    clip_changed |= ui
                        .add(
                            egui::Slider::new(
                                &mut self.clip_min_x,
                                self.bundle.global_min.x..=self.clip_max_x,
                            )
                            .text("Min E"),
                        )
                        .changed();
                    clip_changed |= ui
                        .add(
                            egui::Slider::new(
                                &mut self.clip_max_x,
                                self.clip_min_x..=self.bundle.global_max.x,
                            )
                            .text("Max E"),
                        )
                        .changed();
                    clip_changed |= ui
                        .add(
                            egui::Slider::new(
                                &mut self.clip_min_y,
                                self.bundle.global_min.y..=self.clip_max_y,
                            )
                            .text("Min N"),
                        )
                        .changed();
                    clip_changed |= ui
                        .add(
                            egui::Slider::new(
                                &mut self.clip_max_y,
                                self.clip_min_y..=self.bundle.global_max.y,
                            )
                            .text("Max N"),
                        )
                        .changed();

                    if ui.button("Reset Clip Box").clicked() {
                        self.reset_clip_bounds();
                        clip_changed = true;
                    }

                    clip_changed |= ui
                        .checkbox(&mut self.plane_clip_enabled, "Azimuth Section Clip")
                        .changed();
                    if self.plane_clip_enabled {
                        clip_changed |= ui
                            .add(
                                egui::Slider::new(&mut self.plane_angle_deg, 0.0..=360.0)
                                    .text("Azimuth"),
                            )
                            .changed();
                        let max_r = (self.bundle.global_max - self.bundle.global_min).length() * 0.5;
                        clip_changed |= ui
                            .add(
                                egui::Slider::new(&mut self.plane_offset, -max_r..=max_r)
                                    .text("Offset (m)"),
                            )
                            .changed();
                    }
                });
            });

        if clip_changed && self.ref_surface_idx.is_some() {
            self.recompute_volumes();
        }

        if self.show_section_panel {
            egui::TopBottomPanel::bottom("cross_section_panel")
                .resizable(true)
                .default_height(210.0)
                .min_height(130.0)
                .show(ctx, |ui| {
                    self.draw_cross_section_panel(ui);
                });
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            let (rect, response) =
                ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());

            // Check draggable section endpoints A & B in Plan View
            let screen_a = self.world_xy_to_screen(self.section_start, rect);
            let screen_b = self.world_xy_to_screen(self.section_end, rect);

            if self.show_section_panel && response.drag_started_by(egui::PointerButton::Primary) {
                if let Some(pos) = response.interact_pointer_pos() {
                    if let Some(sa) = screen_a {
                        if sa.distance(pos) < 12.0 {
                            self.dragging_handle = DragHandle::SectionA;
                        }
                    }
                    if self.dragging_handle == DragHandle::None {
                        if let Some(sb) = screen_b {
                            if sb.distance(pos) < 12.0 {
                                self.dragging_handle = DragHandle::SectionB;
                            }
                        }
                    }
                }
            }

            if self.dragging_handle != DragHandle::None {
                if response.dragged_by(egui::PointerButton::Primary) {
                    if let Some(pos) = response.interact_pointer_pos() {
                        if let Some(w_pt) = self.screen_to_world_xy(pos, rect) {
                            match self.dragging_handle {
                                DragHandle::SectionA => self.section_start = w_pt,
                                DragHandle::SectionB => self.section_end = w_pt,
                                DragHandle::None => {}
                            }
                        }
                    }
                }
                if response.drag_stopped() {
                    self.dragging_handle = DragHandle::None;
                }
            } else {
                match self.tool {
                    InteractionTool::Navigate => {
                        if response.dragged_by(egui::PointerButton::Primary) {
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
                    InteractionTool::ZoomWindow => {
                        if response.drag_started_by(egui::PointerButton::Primary) {
                            self.drag_start_screen = response.interact_pointer_pos();
                            self.drag_current_screen = self.drag_start_screen;
                        } else if response.dragged_by(egui::PointerButton::Primary) {
                            self.drag_current_screen = response.interact_pointer_pos();
                        } else if response.drag_stopped() {
                            if let (Some(p0), Some(p1)) =
                                (self.drag_start_screen, self.drag_current_screen)
                            {
                                if let (Some(w0), Some(w1)) = (
                                    self.screen_to_world_xy(p0, rect),
                                    self.screen_to_world_xy(p1, rect),
                                ) {
                                    let min_w = w0.min(w1);
                                    let max_w = w0.max(w1);
                                    let span = max_w - min_w;
                                    if span.x > 0.5 && span.y > 0.5 {
                                        let c = (min_w + max_w) * 0.5;
                                        self.pan.x = c.x;
                                        self.pan.y = c.y;
                                        let aspect = rect.width() / rect.height().max(1.0);
                                        self.zoom = span.y.max(span.x / aspect).max(2.0);
                                    }
                                }
                            }
                            self.drag_start_screen = None;
                            self.drag_current_screen = None;
                            self.tool = InteractionTool::Navigate;
                        }
                    }
                    InteractionTool::DrawClipPoly => {
                        if response.clicked_by(egui::PointerButton::Primary) {
                            if let Some(pos) = response.interact_pointer_pos() {
                                if let Some(w_pt) = self.screen_to_world_xy(pos, rect) {
                                    self.custom_poly.push(w_pt);
                                    self.poly_dirty = true;
                                    if self.ref_surface_idx.is_some() {
                                        self.recompute_volumes();
                                    }
                                }
                            }
                        } else if response.clicked_by(egui::PointerButton::Secondary) {
                            self.tool = InteractionTool::Navigate;
                        }
                    }
                    InteractionTool::EditSectionLine => {
                        if response.clicked_by(egui::PointerButton::Primary) {
                            if let Some(pos) = response.interact_pointer_pos() {
                                if let Some(w_pt) = self.screen_to_world_xy(pos, rect) {
                                    if let Some(pt_a) = self.section_pending_a.take() {
                                        self.section_start = pt_a;
                                        self.section_end = w_pt;
                                        self.tool = InteractionTool::Navigate;
                                    } else {
                                        self.section_pending_a = Some(w_pt);
                                    }
                                }
                            }
                        }
                    }
                }
            }

            if response.hovered() {
                let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                if scroll != 0.0 {
                    self.zoom = (self.zoom * (1.0 - scroll * 0.001)).clamp(2.0, 50_000.0);
                }
            }

            let surf = &self.bundle.surfaces[self.active_surface_idx];
            let (min_val, max_val) = if self.ramp_mode == ColorRampMode::CutFill {
                (-self.cut_fill_sym_limit, self.cut_fill_sym_limit)
            } else {
                (
                    surf.min_bounds.z + self.bundle.origin_offset.z as f32,
                    surf.max_bounds.z + self.bundle.origin_offset.z as f32,
                )
            };

            let aspect = rect.width() / rect.height().max(1.0);
            let rad = self.plane_angle_deg.to_radians();
            let poly_len = self.active_poly().len() as u32;

            let uniforms = Uniforms {
                view_proj: self.build_view_proj(aspect).to_cols_array_2d(),
                clip_box: [
                    self.clip_min_x,
                    self.clip_min_y,
                    self.clip_max_x,
                    self.clip_max_y,
                ],
                clip_plane: [
                    rad.cos(),
                    rad.sin(),
                    self.plane_offset,
                    if self.plane_clip_enabled { 1.0 } else { 0.0 },
                ],
                shading_params: [
                    min_val,
                    max_val,
                    self.contour_interval,
                    self.wireframe_alpha,
                ],
                sun_dir: [-0.45, 0.55, 0.75, f32::from_bits(poly_len)],
                mode_params: [
                    self.ramp_mode as u32,
                    if self.ref_surface_idx.is_some() { 1 } else { 0 },
                    self.band_count,
                    0,
                ],
            };

            ui.painter().add(egui_wgpu::Callback::new_paint_callback(
                rect,
                TinPaintCallback { uniforms },
            ));

            let painter = ui.painter_at(rect);

            // Render Zoom Window rubber-band rectangle
            if let (Some(p0), Some(p1)) = (self.drag_start_screen, self.drag_current_screen) {
                let win_rect = egui::Rect::from_two_pos(p0, p1);
                painter.rect_stroke(
                    win_rect,
                    0.0,
                    egui::Stroke::new(1.5, egui::Color32::YELLOW),
                );
            }

            // Render active Clip Polygon outline
            let poly = self.active_poly();
            if poly.len() >= 2 {
                let pts: Vec<egui::Pos2> = poly
                    .iter()
                    .filter_map(|&p| self.world_xy_to_screen(p, rect))
                    .collect();
                for w in pts.windows(2) {
                    painter.line_segment(
                        [w[0], w[1]],
                        egui::Stroke::new(2.0, egui::Color32::from_rgb(255, 190, 40)),
                    );
                }
                if pts.len() >= 3 && self.tool != InteractionTool::DrawClipPoly {
                    painter.line_segment(
                        [*pts.last().unwrap(), pts[0]],
                        egui::Stroke::new(2.0, egui::Color32::from_rgb(255, 190, 40)),
                    );
                }
            }

            // Render Cross-Section Line & Draggable Handles (A / B) in viewport
            if self.show_section_panel {
                let active_a = self.section_pending_a.unwrap_or(self.section_start);
                let active_b = if self.section_pending_a.is_some() {
                    response
                        .hover_pos()
                        .and_then(|hp| self.screen_to_world_xy(hp, rect))
                        .unwrap_or(self.section_end)
                } else {
                    self.section_end
                };

                if let (Some(sa), Some(sb)) = (
                    self.world_xy_to_screen(active_a, rect),
                    self.world_xy_to_screen(active_b, rect),
                ) {
                    painter.line_segment(
                        [sa, sb],
                        egui::Stroke::new(2.5, egui::Color32::WHITE),
                    );
                    for (pt, label) in [(sa, "A"), (sb, "B")] {
                        painter.circle_filled(pt, 6.0, egui::Color32::from_rgb(20, 22, 26));
                        painter.circle_stroke(
                            pt,
                            6.0,
                            egui::Stroke::new(2.0, egui::Color32::WHITE),
                        );
                        painter.text(
                            pt + egui::vec2(8.0, -8.0),
                            egui::Align2::LEFT_BOTTOM,
                            label,
                            egui::FontId::monospace(12.0),
                            egui::Color32::WHITE,
                        );
                    }
                }
            }

            // Live Cursor Coordinate & Engineering Readout HUD
            if let Some(hover_pos) = response.hover_pos() {
                if let Some(w_xy) = self.screen_to_world_xy(hover_pos, rect) {
                    let easting = w_xy.x as f64 + self.bundle.origin_offset.x;
                    let northing = w_xy.y as f64 + self.bundle.origin_offset.y;

                    let mut hud_lines = vec![format!("E: {:.3}   N: {:.3}", easting, northing)];

                    if let Some(act_sample) = surf.spatial.sample_at(w_xy) {
                        if let Some(ref_idx) = self.ref_surface_idx {
                            if let Some(ref_surf) = self.bundle.surfaces.get(ref_idx) {
                                if let Some(ref_sample) = ref_surf.spatial.sample_at(w_xy) {
                                    let dz = act_sample.rl - ref_sample.rl;
                                    let status = if dz > 0.005 {
                                        "FILL"
                                    } else if dz < -0.005 {
                                        "CUT"
                                    } else {
                                        "ON GRADE"
                                    };
                                    hud_lines.push(format!(
                                        "Active RL: {:.3} m  |  Ref RL: {:.3} m",
                                        act_sample.rl, ref_sample.rl
                                    ));
                                    hud_lines.push(format!("Diff (ΔZ): {:+.3} m  [{}]", dz, status));
                                } else {
                                    hud_lines.push(format!(
                                        "Active RL: {:.3} m  (Outside Ref TIN)",
                                        act_sample.rl
                                    ));
                                }
                            }
                        } else {
                            let one_in_str = match act_sample.one_in_x {
                                Some(x) if x < 9999.0 => format!("1 in {:.1}", x),
                                _ => "Flat".to_string(),
                            };
                            hud_lines.push(format!("RL: {:.3} m", act_sample.rl));
                            hud_lines.push(format!(
                                "Slope: {:.2}%  |  {:.2}°  |  {}",
                                act_sample.slope_pct, act_sample.slope_deg, one_in_str
                            ));
                        }
                    } else {
                        hud_lines.push("Outside Active TIN".to_string());
                    }

                    let hud_text = hud_lines.join("\n");
                    let hud_pos = egui::pos2(rect.left() + 12.0, rect.bottom() - 12.0);
                    let galley = painter.layout_no_wrap(
                        hud_text,
                        egui::FontId::monospace(12.5),
                        egui::Color32::WHITE,
                    );
                    let bg_rect = egui::Rect::from_min_size(
                        egui::pos2(hud_pos.x - 8.0, hud_pos.y - galley.size().y - 8.0),
                        galley.size() + egui::vec2(16.0, 12.0),
                    );
                    painter.rect_filled(bg_rect, 4.0, egui::Color32::from_black_alpha(195));
                    painter.rect_stroke(
                        bg_rect,
                        4.0,
                        egui::Stroke::new(1.0, egui::Color32::from_gray(80)),
                    );
                    painter.galley(
                        egui::pos2(bg_rect.left() + 8.0, bg_rect.top() + 6.0),
                        galley,
                        egui::Color32::WHITE,
                    );
                }
            }
        });
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        depth_buffer: 24,
        ..Default::default()
    };

    let sample_xml = build_sample_landxml();
    let bundle = parse_landxml_bundle(&sample_xml).expect("Failed to parse sample LandXML");

    eframe::run_native(
        "12da LandXML TIN Viewer",
        options,
        Box::new(|cc| Ok(Box::new(LandXmlViewerApp::new(cc, bundle)))),
    )
}
