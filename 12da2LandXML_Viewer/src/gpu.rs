use crate::landxml::TinVertex;
use eframe::{egui, egui_wgpu};
use wgpu::util::DeviceExt;

#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Uniforms {
    pub view_proj: [[f32; 4]; 4],
    pub clip_box: [f32; 4],
    pub clip_plane: [f32; 4],
    pub shading_params: [f32; 4],
    pub sun_dir: [f32; 4],
    pub mode_params: [f32; 4],
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ShadingMode {
    Elevation = 0,
    CutFill = 1,
    SlopeAngle = 2,
    Aspect = 3,
    ElevationBands = 4,
}

impl ShadingMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Elevation => "Elevation (Continuous)",
            Self::CutFill => "Cut / Fill Isopach",
            Self::SlopeAngle => "Slope Angle (0°–45°)",
            Self::Aspect => "Aspect Direction",
            Self::ElevationBands => "Elevation Bands",
        }
    }
}

pub struct TinRenderResources {
    pub pipeline: wgpu::RenderPipeline,
    pub vertex_buffer: wgpu::Buffer,
    pub index_buffer: wgpu::Buffer,
    pub num_indices: u32,
    pub uniform_buffer: wgpu::Buffer,
    pub poly_buffer: wgpu::Buffer,
    pub bind_group_layout: wgpu::BindGroupLayout,
    pub bind_group: wgpu::BindGroup,
}

pub enum GpuUpdateCommand {
    ReplaceMesh {
        vertices: Vec<TinVertex>,
        indices: Vec<u32>,
    },
    UpdateVertices {
        vertices: Vec<TinVertex>,
    },
    UpdatePolygon {
        points: Vec<[f32; 2]>,
    },
}

pub struct TinPaintCallback {
    pub uniforms: Uniforms,
    pub commands: Vec<GpuUpdateCommand>,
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
            queue.write_buffer(&res.uniform_buffer, 0, bytemuck::bytes_of(&self.uniforms));

            for cmd in &self.commands {
                match cmd {
                    GpuUpdateCommand::ReplaceMesh { vertices, indices } => {
                        res.vertex_buffer =
                            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                                label: Some("TIN Vertex Buffer"),
                                contents: bytemuck::cast_slice(vertices),
                                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                            });
                        res.index_buffer =
                            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                                label: Some("TIN Index Buffer"),
                                contents: bytemuck::cast_slice(indices),
                                usage: wgpu::BufferUsages::INDEX,
                            });
                        res.num_indices = indices.len() as u32;
                    }
                    GpuUpdateCommand::UpdateVertices { vertices } => {
                        let byte_len = (vertices.len() * std::mem::size_of::<TinVertex>()) as u64;
                        if byte_len == res.vertex_buffer.size() {
                            queue.write_buffer(
                                &res.vertex_buffer,
                                0,
                                bytemuck::cast_slice(vertices),
                            );
                        } else {
                            res.vertex_buffer =
                                device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                                    label: Some("TIN Vertex Buffer"),
                                    contents: bytemuck::cast_slice(vertices),
                                    usage: wgpu::BufferUsages::VERTEX
                                        | wgpu::BufferUsages::COPY_DST,
                                });
                        }
                    }
                    GpuUpdateCommand::UpdatePolygon { points } => {
                        let data: &[[f32; 2]] = if points.is_empty() {
                            &[[0.0, 0.0]]
                        } else {
                            points.as_slice()
                        };
                        res.poly_buffer =
                            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                                label: Some("Clip Poly Storage"),
                                contents: bytemuck::cast_slice(data),
                                usage: wgpu::BufferUsages::STORAGE,
                            });
                        res.bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("TIN BindGroup"),
                            layout: &res.bind_group_layout,
                            entries: &[
                                wgpu::BindGroupEntry {
                                    binding: 0,
                                    resource: res.uniform_buffer.as_entire_binding(),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 1,
                                    resource: res.poly_buffer.as_entire_binding(),
                                },
                            ],
                        });
                    }
                }
            }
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
