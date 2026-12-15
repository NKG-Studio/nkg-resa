use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use glam::{Mat4, Vec3};
use wgpu::{
    util::{BufferInitDescriptor, DeviceExt},
    *,
};

use super::{
    View,
    load::{self, Scene, Vertex},
};

const COLOR: TextureFormat = TextureFormat::Rgba8Unorm;
const DEPTH: TextureFormat = TextureFormat::Depth24Plus;
const SAMPLES: u32 = 4;
const MESH_BUDGET: usize = 192 << 20;

struct Mesh {
    vertices: Buffer,
    indices: Buffer,
    batches: Vec<load::Batch>,
    images: HashMap<usize, BindGroup>,
    normalize: Mat4,
    bytes: usize,
    used: u64,
}

struct Scratch {
    color: TextureView,
    depth: TextureView,
}

pub(super) struct Renderer {
    device: Device,
    queue: Queue,
    pipeline: RenderPipeline,
    camera: Buffer,
    globals: BindGroup,
    white: BindGroup,
    scratch: Option<Scratch>,
    meshes: HashMap<PathBuf, Mesh>,
    bytes: usize,
    clock: u64,
}

impl Renderer {
    pub fn new(device: Device, queue: Queue) -> Self {
        let shader = device.create_shader_module(include_wgsl!("preview.wgsl"));
        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("model preview"),
            layout: None,
            vertex: VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[VertexBufferLayout {
                    array_stride: size_of::<Vertex>() as u64,
                    step_mode: VertexStepMode::Vertex,
                    attributes: &vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x4, 4 => Float32],
                }],
            },
            primitive: PrimitiveState::default(),
            depth_stencil: Some(DepthStencilState {
                format: DEPTH,
                depth_write_enabled: true,
                depth_compare: CompareFunction::Less,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: MultisampleState { count: SAMPLES, ..Default::default() },
            fragment: Some(FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(ColorTargetState {
                    format: COLOR,
                    blend: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: ColorWrites::ALL,
                })],
            }),
            multiview: None,
            cache: None,
        });
        let camera = device.create_buffer(&BufferDescriptor {
            label: Some("model camera"),
            size: 2 * 64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&SamplerDescriptor {
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            address_mode_u: AddressMode::Repeat,
            address_mode_v: AddressMode::Repeat,
            ..Default::default()
        });
        let globals = device.create_bind_group(&BindGroupDescriptor {
            label: Some("model globals"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: camera.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::Sampler(&sampler),
                },
            ],
        });
        let white = albedo(&device, &queue, &pipeline, 1, 1, &[255; 4]);
        Self {
            device,
            queue,
            pipeline,
            camera,
            globals,
            white,
            scratch: None,
            meshes: HashMap::new(),
            bytes: 0,
            clock: 0,
        }
    }

    fn upload(&mut self, path: &Path, scene: Scene) {
        let bytes = scene.bytes();
        while self.meshes.len() >= 48 || self.bytes + bytes > MESH_BUDGET {
            let oldest = self.meshes.values().map(|mesh| mesh.used).min().unwrap();
            self.meshes.retain(|_, mesh| {
                if mesh.used == oldest {
                    self.bytes -= mesh.bytes;
                }
                mesh.used != oldest
            });
        }
        let device = &self.device;
        let vertices = device.create_buffer_init(&BufferInitDescriptor {
            label: Some("model vertices"),
            contents: bytemuck::cast_slice(&scene.vertices),
            usage: BufferUsages::VERTEX,
        });
        let indices = device.create_buffer_init(&BufferInitDescriptor {
            label: Some("model triangles"),
            contents: bytemuck::cast_slice(&scene.indices),
            usage: BufferUsages::INDEX,
        });
        let images = scene
            .images
            .into_iter()
            .map(|(index, image)| {
                (
                    index,
                    albedo(
                        device,
                        &self.queue,
                        &self.pipeline,
                        image.width(),
                        image.height(),
                        &image,
                    ),
                )
            })
            .collect();
        let normalize = Mat4::from_scale(Vec3::splat(scene.radius.recip()))
            * Mat4::from_translation(-scene.center);
        self.meshes.insert(
            path.to_owned(),
            Mesh {
                vertices,
                indices,
                batches: scene.batches,
                images,
                normalize,
                bytes,
                used: self.clock,
            },
        );
        self.bytes += bytes;
    }

    pub fn render(
        &mut self,
        path: &Path,
        view: View,
        reuse: Option<TextureView>,
    ) -> Result<TextureView, String> {
        self.clock += 1;
        if !self.meshes.contains_key(path) {
            self.upload(
                path,
                load::read(path, self.device.limits().max_texture_dimension_2d)?,
            );
        }
        let mesh = self.meshes.get_mut(path).unwrap();
        mesh.used = self.clock;
        let [yaw, pitch] = view.angles;
        let rotation = Mat4::from_rotation_x(pitch) * Mat4::from_rotation_y(-yaw);
        let camera = Mat4::from_translation(Vec3::new(0., 0., -3.6)) * rotation * mesh.normalize;
        let projection = Mat4::perspective_rh(36f32.to_radians(), 4. / 3., 0.1, 10.);
        let uniforms = [
            (projection * camera).to_cols_array(),
            camera.to_cols_array(),
        ];
        self.queue
            .write_buffer(&self.camera, 0, bytemuck::cast_slice(&uniforms));

        let attachment = |format, sample_count| {
            let mut usage = TextureUsages::RENDER_ATTACHMENT;
            if sample_count == 1 {
                usage |= TextureUsages::TEXTURE_BINDING;
            }
            self.device
                .create_texture(&TextureDescriptor {
                    label: Some("model attachment"),
                    size: Extent3d {
                        width: view.width,
                        height: view.height(),
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count,
                    dimension: TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let target = reuse.unwrap_or_else(|| attachment(COLOR, 1));
        if self
            .scratch
            .as_ref()
            .is_none_or(|s| s.color.texture().width() != view.width)
        {
            self.scratch = Some(Scratch {
                color: attachment(COLOR, SAMPLES),
                depth: attachment(DEPTH, SAMPLES),
            });
        }
        let scratch = self.scratch.as_ref().unwrap();
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("model preview"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &scratch.color,
                    depth_slice: None,
                    resolve_target: Some(&target),
                    ops: Operations {
                        load: LoadOp::Clear(Color::TRANSPARENT),
                        store: StoreOp::Discard,
                    },
                })],
                depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
                    view: &scratch.depth,
                    depth_ops: Some(Operations {
                        load: LoadOp::Clear(1.),
                        store: StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.globals, &[]);
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            pass.set_index_buffer(mesh.indices.slice(..), IndexFormat::Uint32);
            for batch in &mesh.batches {
                let texture = batch
                    .texture
                    .map_or(&self.white, |index| &mesh.images[&index]);
                pass.set_bind_group(1, texture, &[]);
                pass.draw_indexed(batch.indices.clone(), 0, 0..1);
            }
        }
        self.queue.submit([encoder.finish()]);
        Ok(target)
    }
}

fn albedo(
    device: &Device,
    queue: &Queue,
    pipeline: &RenderPipeline,
    width: u32,
    height: u32,
    pixels: &[u8],
) -> BindGroup {
    let texture = device.create_texture_with_data(
        queue,
        &TextureDescriptor {
            label: Some("model base color"),
            size: Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Rgba8UnormSrgb,
            usage: TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        Default::default(),
        pixels,
    );
    device.create_bind_group(&BindGroupDescriptor {
        label: Some("model texture"),
        layout: &pipeline.get_bind_group_layout(1),
        entries: &[BindGroupEntry {
            binding: 0,
            resource: BindingResource::TextureView(&texture.create_view(&Default::default())),
        }],
    })
}
