use super::*;
use egui::epaint::{ClippedShape, RectShape};
use egui_wgpu::{RenderState, ScreenDescriptor};
use wgpu::{TextureFormat, TextureView};

pub(super) const TINT: Color32 = Color32::from_rgba_unmultiplied_const(44, 48, 60, 178);
pub(super) const RIM: Color32 = Color32::from_rgba_premultiplied(40, 40, 40, 40);

// A continuous wash behind the library and canvas keeps empty glass surfaces legible.
pub(super) fn background(ctx: &Context) {
    let r = ctx.viewport_rect();
    let mut mesh = Mesh::default();
    for (pos, color) in [
        (r.left_top(), [54, 49, 61]),
        (r.right_top(), [29, 43, 58]),
        (r.left_bottom(), [24, 34, 45]),
        (r.right_bottom(), [30, 27, 36]),
        (r.center(), [20, 22, 29]),
    ] {
        mesh.colored_vertex(pos, Color32::from_rgb(color[0], color[1], color[2]));
    }
    mesh.indices.extend([0, 1, 4, 1, 3, 4, 3, 2, 4, 2, 0, 4]);
    ctx.layer_painter(LayerId::background()).add(mesh);
}

struct Targets {
    size: [u32; 2],
    scene: TextureView,
    blurred: TextureView,
    group: wgpu::BindGroup,
    id: TextureId,
}

pub(super) struct Frost {
    rs: RenderState,
    pipeline: wgpu::RenderPipeline,
    targets: Option<Targets>,
}
impl Frost {
    pub(super) fn new(rs: &RenderState) -> Self {
        let shader = rs
            .device
            .create_shader_module(wgpu::include_wgsl!("frost.wgsl"));
        let pipeline = rs
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("Frosted panels"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs"),
                    targets: &[Some(TextureFormat::Rgba8Unorm.into())],
                    compilation_options: Default::default(),
                }),
                primitive: Default::default(),
                multisample: Default::default(),
                depth_stencil: None,
                multiview: None,
                cache: None,
            });
        Self {
            rs: rs.clone(),
            pipeline,
            targets: None,
        }
    }
    fn resize(&mut self, size: [u32; 2]) {
        if self.targets.as_ref().is_some_and(|t| t.size == size) {
            return;
        }
        let device = &self.rs.device;
        let surface = |format| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("Frost backdrop"),
                    size: wgpu::Extent3d {
                        width: size[0],
                        height: size[1],
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let scene = surface(self.rs.target_format);
        let blurred = surface(TextureFormat::Rgba8Unorm);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Frost input"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&scene),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        let mut renderer = self.rs.renderer.write();
        let id = if let Some(old) = &self.targets {
            renderer.update_egui_texture_from_wgpu_texture(
                device,
                &blurred,
                wgpu::FilterMode::Linear,
                old.id,
            );
            old.id
        } else {
            renderer.register_native_texture(device, &blurred, wgpu::FilterMode::Linear)
        };
        self.targets = Some(Targets {
            size,
            scene,
            blurred,
            group,
            id,
        });
    }
    pub(super) fn composite(&mut self, ctx: &Context) {
        let layers = ctx.memory(|m| {
            m.layer_ids()
                .filter(|l| l.order != Order::Background)
                .collect::<Vec<_>>()
        });
        let mut panels = Vec::new();
        ctx.graphics(|g| {
            for layer in layers {
                if let Some(list) = g.get(layer) {
                    for (i, s) in list.all_entries().enumerate() {
                        // Frame paints its shadow and fill together. Keep the shadow below the glass.
                        if let Shape::Vec(parts) = &s.shape
                            && let Some(Shape::Rect(frame)) = parts.last()
                            && frame.fill == TINT
                        {
                            panels.push((layer, egui::layers::ShapeIdx(i), frame.rect));
                        }
                    }
                }
            }
        });
        if panels.is_empty() {
            return;
        }
        let screen = ctx.viewport_rect();
        let scale = 0.2;
        let size = [
            (screen.width() * scale).ceil() as u32,
            (screen.height() * scale).ceil() as u32,
        ];
        if size.contains(&0) {
            return;
        }
        self.resize(size);
        let t = self.targets.as_ref().unwrap();
        let mut shapes = Vec::<ClippedShape>::new();
        ctx.graphics(|g| {
            if let Some(list) = g.get(LayerId::background()) {
                for s in list.all_entries() {
                    if matches!(&s.shape,Shape::Circle(c) if c.radius<=1.) {
                        continue;
                    }
                    let bounds = s.shape.visual_bounding_rect().intersect(s.clip_rect);
                    if panels
                        .iter()
                        .any(|(_, _, r)| r.expand(24.).intersects(bounds))
                    {
                        shapes.push(s.clone());
                    }
                }
            }
        });
        let jobs = ctx.tessellate(shapes, scale);
        let rs = &self.rs;
        let mut encoder = rs.device.create_command_encoder(&Default::default());
        let descriptor = ScreenDescriptor {
            size_in_pixels: size,
            pixels_per_point: scale,
        };
        let mut renderer = rs.renderer.write();
        let buffers =
            renderer.update_buffers(&rs.device, &rs.queue, &mut encoder, &jobs, &descriptor);
        let attachment = |view| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })
        };
        {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("Glass scene"),
                    color_attachments: &[attachment(&t.scene)],
                    ..Default::default()
                })
                .forget_lifetime();
            renderer.render(&mut pass, &jobs, &descriptor);
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Glass diffusion"),
                color_attachments: &[attachment(&t.blurred)],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &t.group, &[]);
            pass.draw(0..3, 0..1);
        }
        rs.queue
            .submit(buffers.into_iter().chain([encoder.finish()]));
        drop(renderer);
        let extent = vec2(size[0] as f32, size[1] as f32) / scale;
        ctx.graphics_mut(|g| {
            for (layer, i, r) in panels {
                g.entry(layer).mutate_shape(i, |s| {
                    if let Shape::Vec(parts) = &mut s.shape {
                        let uv = Rect::from_min_max(
                            (r.min.to_vec2() / extent).to_pos2(),
                            (r.max.to_vec2() / extent).to_pos2(),
                        );
                        let glass =
                            RectShape::filled(r, RADIUS, Color32::WHITE).with_texture(t.id, uv);
                        parts.insert(parts.len() - 1, Shape::Rect(glass));
                    }
                });
            }
        });
    }
}
