mod landxml;

use eframe::{egui, egui_wgpu};
use glam::{Mat4, Vec3};
use landxml::{parse_landxml_surface, TinMesh, TinVertex};
use wgpu::util::DeviceExt;

#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    view_proj: [[f32; 4]; 4],
    clip_box: [f32; 4],       // [min_x, min_y, max_x, max_y]
    clip_plane: [f32; 4],     // [nx, ny, dist, enabled]
    shading_params: [f32; 4], // [min_z, max_z, contour_interval, 0.0]
    sun_dir: [f32; 4],
}

struct TinRenderResources {
    pipeline: wgpu::RenderPipeline,
    vertex_buffer: wgpu::Buffer,
    index_buffer: wgpu::Buffer,
    num_indices: u32,
    uniform_buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

struct TinPaintCallback {
    uniforms: Uniforms,
    new_mesh: Option<TinMesh>,
}

impl egui_wgpu::CallbackTrait for TinPaintCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen_descriptor: &egui_wgpu::ScreenDescriptor,
        _egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(res) = callback_resources.get_mut::<TinRenderResources>() {
            if let Some(mesh) = &self.new_mesh {
                res.vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("TIN Vertex Buffer"),
                    contents: bytemuck::cast_slice(&mesh.vertices),
                    usage: wgpu::BufferUsages::VERTEX,
                });
                res.index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("TIN Index Buffer"),
                    contents: bytemuck::cast_slice(&mesh.indices),
                    usage: wgpu::BufferUsages::INDEX,
                });
                res.num_indices = mesh.indices.len() as u32;
            }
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
            render_pass.set_pipeline(&res.pipeline);
            render_pass.set_bind_group(0, &res.bind_group, &[]);
            render_pass.set_vertex_buffer(0, res.vertex_buffer.slice(..));
            render_pass.set_index_buffer(res.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
            render_pass.draw_indexed(0..res.num_indices, 0, 0..1);
        }
    }
}

pub struct LandXmlViewerApp {
    surface_name: String,
    triangle_count: usize,
    pending_mesh: Option<TinMesh>,

    // Camera orbit/plan state
    yaw: f32,
    pitch: f32,
    zoom: f32,
    pan: Vec3,
    is_plan_view: bool,

    // Plan-view clipping state
    clip_min_x: f32,
    clip_max_x: f32,
    clip_min_y: f32,
    clip_max_y: f32,
    plane_clip_enabled: bool,
    plane_angle_deg: f32,
    plane_offset: f32,

    // Shading state
    contour_interval: f32,
    bounds_min: Vec3,
    bounds_max: Vec3,
    origin_offset: glam::DVec3,
    status_msg: String,
}

impl LandXmlViewerApp {
    pub fn new(cc: &eframe::CreationContext<'_>, mesh: TinMesh) -> Self {
        let wgpu_state = cc.wgpu_render_state.as_ref().expect("WGPU backend required");
        let device = &wgpu_state.device;

        let shader = device.create_shader_module(wgpu::include_wgsl!("shader.wgsl"));

        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("TIN Uniforms"),
            size: std::mem::size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("TIN BindGroupLayout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("TIN BindGroup"),
            layout: &bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buffer.as_entire_binding(),
            }],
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
                        0 => Float32x3,
                        1 => Float32x3,
                        2 => Float32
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
            contents: bytemuck::cast_slice(&mesh.vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });

        let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("TIN Index Buffer"),
            contents: bytemuck::cast_slice(&mesh.indices),
            usage: wgpu::BufferUsages::INDEX,
        });

        wgpu_state.renderer.write().callback_resources.insert(TinRenderResources {
            pipeline,
            vertex_buffer,
            index_buffer,
            num_indices: mesh.indices.len() as u32,
            uniform_buffer,
            bind_group,
        });

        let mut app = Self {
            surface_name: String::new(),
            triangle_count: 0,
            pending_mesh: None,
            yaw: 0.0,
            pitch: 0.8,
            zoom: 100.0,
            pan: Vec3::ZERO,
            is_plan_view: false,
            clip_min_x: 0.0,
            clip_max_x: 0.0,
            clip_min_y: 0.0,
            clip_max_y: 0.0,
            plane_clip_enabled: false,
            plane_angle_deg: 0.0,
            plane_offset: 0.0,
            contour_interval: 1.0,
            bounds_min: Vec3::ZERO,
            bounds_max: Vec3::ZERO,
            origin_offset: glam::DVec3::ZERO,
            status_msg: String::from("Loaded sample TIN surface"),
        };
        app.apply_mesh_metadata(&mesh);
        app
    }

    fn apply_mesh_metadata(&mut self, mesh: &TinMesh) {
        let center = (mesh.min_bounds + mesh.max_bounds) * 0.5;
        let extent = (mesh.max_bounds - mesh.min_bounds).length();

        self.surface_name = mesh.surface_name.clone();
        self.triangle_count = mesh.indices.len() / 3;
        self.yaw = 0.0;
        self.pitch = 0.8;
        self.zoom = extent.max(50.0);
        self.pan = center;
        self.clip_min_x = mesh.min_bounds.x;
        self.clip_max_x = mesh.max_bounds.x;
        self.clip_min_y = mesh.min_bounds.y;
        self.clip_max_y = mesh.max_bounds.y;
        self.plane_offset = 0.0;
        self.bounds_min = mesh.min_bounds;
        self.bounds_max = mesh.max_bounds;
        self.origin_offset = mesh.origin_offset;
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
}

impl eframe::App for LandXmlViewerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::SidePanel::left("controls").show(ctx, |ui| {
            ui.heading("12da TIN Viewer");
            if ui.button("Open LandXML (.xml)...").clicked() {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("LandXML", &["xml", "landxml"])
                    .pick_file()
                {
                    match std::fs::read_to_string(&path) {
                        Ok(xml) => match parse_landxml_surface(&xml) {
                            Ok(mesh) => {
                                self.apply_mesh_metadata(&mesh);
                                self.status_msg = format!("Loaded: {}", mesh.surface_name);
                                self.pending_mesh = Some(mesh);
                            }
                            Err(e) => self.status_msg = format!("Parse error: {e}"),
                        },
                        Err(e) => self.status_msg = format!("File read error: {e}"),
                    }
                }
            }
            ui.small(&self.status_msg);
            ui.label(format!("Surface: {}", self.surface_name));
            ui.label(format!("Triangles: {}", self.triangle_count));

            ui.separator();
            ui.checkbox(&mut self.is_plan_view, "Top-Down Plan View (Ortho)");
            if ui.button("Reset View & Clip").clicked() {
                let center = (self.bounds_min + self.bounds_max) * 0.5;
                self.pan = center;
                self.clip_min_x = self.bounds_min.x;
                self.clip_max_x = self.bounds_max.x;
                self.clip_min_y = self.bounds_min.y;
                self.clip_max_y = self.bounds_max.y;
                self.plane_clip_enabled = false;
                self.plane_offset = 0.0;
            }

            ui.separator();
            ui.label("Shading & Contours");
            ui.add(egui::Slider::new(&mut self.contour_interval, 0.0..=10.0).text("Contour (m)"));

            ui.separator();
            ui.label("Plan-View XY Clip Box");
            ui.add(egui::Slider::new(&mut self.clip_min_x, self.bounds_min.x..=self.clip_max_x).text("Min E"));
            ui.add(egui::Slider::new(&mut self.clip_max_x, self.clip_min_x..=self.bounds_max.x).text("Max E"));
            ui.add(egui::Slider::new(&mut self.clip_min_y, self.bounds_min.y..=self.clip_max_y).text("Min N"));
            ui.add(egui::Slider::new(&mut self.clip_max_y, self.clip_min_y..=self.bounds_max.y).text("Max N"));

            ui.separator();
            ui.checkbox(&mut self.plane_clip_enabled, "Plan Section Slice");
            if self.plane_clip_enabled {
                ui.add(egui::Slider::new(&mut self.plane_angle_deg, 0.0..=360.0).text("Azimuth"));
                let max_r = (self.bounds_max - self.bounds_min).length() * 0.5;
                ui.add(egui::Slider::new(&mut self.plane_offset, -max_r..=max_r).text("Offset (m)"));
            }
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            let (rect, response) = ui.allocate_exact_size(ui.available_size(), egui::Sense::drag());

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
            if response.dragged_by(egui::PointerButton::Secondary) {
                let delta = response.drag_delta();
                let scale = self.zoom / rect.height().max(1.0);
                self.pan.x -= delta.x * scale;
                self.pan.y += delta.y * scale;
            }
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 {
                self.zoom = (self.zoom * (1.0 - scroll * 0.001)).clamp(5.0, 50_000.0);
            }

            let aspect = rect.width() / rect.height().max(1.0);
            let rad = self.plane_angle_deg.to_radians();
            let uniforms = Uniforms {
                view_proj: self.build_view_proj(aspect).to_cols_array_2d(),
                clip_box: [self.clip_min_x, self.clip_min_y, self.clip_max_x, self.clip_max_y],
                clip_plane: [
                    rad.cos(),
                    rad.sin(),
                    self.plane_offset,
                    if self.plane_clip_enabled { 1.0 } else { 0.0 },
                ],
                shading_params: [
                    self.bounds_min.z + self.origin_offset.z as f32,
                    self.bounds_max.z + self.origin_offset.z as f32,
                    self.contour_interval,
                    0.0,
                ],
                sun_dir: [-0.5, 0.5, 0.8, 0.0],
            };

            let new_mesh = self.pending_mesh.take();
            ui.painter().add(egui_wgpu::Callback::new_paint_callback(
                rect,
                TinPaintCallback { uniforms, new_mesh },
            ));
        });
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        depth_buffer: 24,
        ..Default::default()
    };

    let sample_xml = r#"<LandXML><Surfaces><Surface name="Sample 12da Design TIN"><Definition surfType="TIN">
        <Pnts>
            <P id="1">6100000 1750000 10.0</P>
            <P id="2">6100000 1750100 12.5</P>
            <P id="3">6100100 1750050 18.0</P>
            <P id="4">6100100 1750150 14.0</P>
        </Pnts>
        <Faces>
            <F>1 2 3</F>
            <F>2 4 3</F>
        </Faces>
    </Definition></Surface></Surfaces></LandXML>"#;

    let mesh = parse_landxml_surface(sample_xml).expect("Failed to parse sample LandXML");

    eframe::run_native(
        "12da LandXML TIN Viewer",
        options,
        Box::new(|cc| Ok(Box::new(LandXmlViewerApp::new(cc, mesh)))),
    )
}
