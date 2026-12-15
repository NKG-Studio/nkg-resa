use std::{
    borrow::Cow,
    collections::HashMap,
    fs::File,
    io::{BufRead, BufReader, Cursor, Read},
    ops::Range,
    path::Path,
};

use glam::{Mat3, Mat4, Vec3, Vec4};
use gltf::{buffer, image::Source, mesh::Mode};
use image::{ImageReader, RgbaImage};

const MAX_FILE: u64 = 128 << 20;
const MAX_GEOMETRY: usize = 96 << 20;
const MAX_TEXTURES: usize = 64 << 20;
const TOO_LARGE: &str = "模型过大，无法预览";
const INVALID: &str = "模型数据无效";
const EXTERNAL: &str = "GLB 包含外部资源";
const EMPTY: &str = "模型没有可显示的几何体";

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct Vertex {
    position: [f32; 3],
    normal: [f32; 3],
    uv: [f32; 2],
    color: [f32; 4],
    cutoff: f32,
}

pub(super) struct Batch {
    pub indices: Range<u32>,
    pub texture: Option<usize>,
    blend: bool,
}

#[derive(Default)]
pub(super) struct Scene {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub batches: Vec<Batch>,
    pub images: HashMap<usize, RgbaImage>,
    pub center: Vec3,
    pub radius: f32,
    image_bytes: usize,
}

impl Scene {
    pub fn bytes(&self) -> usize {
        self.vertices.len() * size_of::<Vertex>() + self.indices.len() * 4 + self.image_bytes
    }

    fn reserve(&mut self, vertices: usize, indices: usize) -> Result<(), &'static str> {
        if vertices > MAX_GEOMETRY / size_of::<Vertex>()
            || indices > MAX_GEOMETRY / 4
            || (self.vertices.len() + vertices) * size_of::<Vertex>()
                + (self.indices.len() + indices) * 4
                > MAX_GEOMETRY
            || self.batches.len() >= 8192
        {
            return Err(TOO_LARGE);
        }
        self.vertices.reserve(vertices);
        self.indices.reserve(indices);
        Ok(())
    }

    fn finish(mut self) -> Result<Self, &'static str> {
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = Vec3::splat(f32::NEG_INFINITY);
        for &index in &self.indices {
            let p = Vec3::from(self.vertices[index as usize].position);
            if !p.is_finite() {
                return Err(INVALID);
            }
            min = min.min(p);
            max = max.max(p);
        }
        self.center = (min + max) * 0.5;
        self.radius = (max - min).length() * 0.5;
        if !self.center.is_finite() || !self.radius.is_finite() || self.radius <= 0.0 {
            return Err(EMPTY);
        }
        // Draw opaque surfaces first so they occlude any transparent parts.
        self.batches.sort_by_key(|batch| batch.blend);
        Ok(self)
    }

    fn obj(mut reader: impl BufRead) -> Result<Self, &'static str> {
        // An OBJ may name arbitrary material libraries. Only use its own geometry and RGB.
        let (models, _) = tobj::load_obj_buf(&mut reader, &tobj::GPU_LOAD_OPTIONS, |_| {
            Ok(Default::default())
        })
        .map_err(|_| INVALID)?;
        let mut scene = Self::default();
        for model in models {
            let mesh = model.mesh;
            let n = mesh.positions.len() / 3;
            scene.reserve(n, mesh.indices.len())?;
            let base = scene.vertices.len() as u32;
            for (i, p) in mesh.positions.chunks_exact(3).enumerate() {
                let triple = |data: &[f32]| data.get(3 * i..3 * i + 3).map(Vec3::from_slice);
                let color = triple(&mesh.vertex_color).unwrap_or(Vec3::new(0.62, 0.70, 0.80));
                scene.vertices.push(Vertex {
                    position: [p[0], p[1], p[2]],
                    normal: triple(&mesh.normals).unwrap_or_default().to_array(),
                    uv: [0.; 2],
                    color: color.extend(1.0).to_array(),
                    cutoff: -1.0,
                });
            }
            scene
                .indices
                .extend(mesh.indices.into_iter().map(|i| base + i));
        }
        scene.batches.push(Batch {
            indices: 0..scene.indices.len() as u32,
            texture: None,
            blend: false,
        });
        scene.finish()
    }

    fn glb(bytes: &[u8], max_size: u32) -> Result<Self, &'static str> {
        if bytes.len() < 12 || bytes[8..12] != (bytes.len() as u32).to_le_bytes() {
            return Err(INVALID);
        }
        let file = gltf::Glb::from_slice(bytes).map_err(|_| INVALID)?;
        let json = gltf::json::deserialize::from_slice(&file.json).map_err(|_| INVALID)?;
        let doc = gltf::Document::from_json(json).map_err(|_| INVALID)?;
        let mut binary = file.bin;
        let mut buffers = Vec::new();
        for buf in doc.buffers() {
            let data = match buf.source() {
                buffer::Source::Bin => binary.take().ok_or(INVALID)?,
                buffer::Source::Uri(uri) => Cow::Owned(data_uri(uri)?),
            };
            if data.len() < buf.length() {
                return Err(INVALID);
            }
            buffers.push(data);
        }
        for image in doc.images() {
            if let Source::Uri { uri, .. } = image.source()
                && !uri.starts_with("data:")
            {
                return Err(EXTERNAL);
            }
        }
        let mut scene = Self::default();
        let roots = doc
            .default_scene()
            .or_else(|| doc.scenes().next())
            .ok_or(EMPTY)?;
        let mut stack: Vec<_> = roots.nodes().map(|node| (node, Mat4::IDENTITY)).collect();
        let mut visited = vec![false; doc.nodes().len()];
        while let Some((node, parent)) = stack.pop() {
            if std::mem::replace(&mut visited[node.index()], true) {
                return Err(INVALID);
            }
            let world = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
            stack.extend(node.children().map(|child| (child, world)));
            if let Some(mesh) = node.mesh() {
                for primitive in mesh.primitives() {
                    scene.primitive(primitive, world, &buffers, max_size)?;
                }
            }
        }
        scene.finish()
    }

    fn primitive(
        &mut self,
        primitive: gltf::Primitive<'_>,
        world: Mat4,
        buffers: &[Cow<'_, [u8]>],
        max_size: u32,
    ) -> Result<(), &'static str> {
        let mode = primitive.mode();
        if !matches!(
            mode,
            Mode::Triangles | Mode::TriangleStrip | Mode::TriangleFan
        ) {
            return Ok(());
        }
        let positions = primitive
            .get(&gltf::Semantic::Positions)
            .ok_or(INVALID)?
            .count();
        let count = primitive.indices().map_or(positions, |a| a.count());
        if count < 3 || positions == 0 {
            return Err(INVALID);
        }
        let indices = match mode {
            Mode::Triangles if count.is_multiple_of(3) => count,
            Mode::Triangles => return Err(INVALID),
            _ => (count - 2).checked_mul(3).ok_or(TOO_LARGE)?,
        };
        self.reserve(positions, indices)?;
        let reader = primitive.reader(|b| Some(buffers[b.index()].as_ref()));
        let material = primitive.material();
        let pbr = material.pbr_metallic_roughness();
        let factor = Vec4::from(pbr.base_color_factor());
        let cutoff = match material.alpha_mode() {
            gltf::material::AlphaMode::Opaque => -1.,
            gltf::material::AlphaMode::Blend => -2.,
            gltf::material::AlphaMode::Mask => material.alpha_cutoff().unwrap_or(0.5),
        };
        let mut coords = None;
        let mut texture = None;
        if let Some(info) = pbr.base_color_texture() {
            coords = Some(
                reader
                    .read_tex_coords(info.tex_coord())
                    .ok_or(INVALID)?
                    .into_f32(),
            );
            let image = info.texture().source();
            let index = image.index();
            texture = Some(index);
            let num_images = self.images.len();
            if let std::collections::hash_map::Entry::Vacant(slot) = self.images.entry(index) {
                if num_images >= 256 {
                    return Err(TOO_LARGE);
                }
                let rgba = decode_image(image.source(), buffers, max_size)?;
                self.image_bytes += rgba.len();
                if self.image_bytes > MAX_TEXTURES {
                    return Err(TOO_LARGE);
                }
                slot.insert(rgba);
            }
        }
        let mut colors = reader.read_colors(0).map(|c| c.into_rgba_f32());
        let mut normals = reader.read_normals();
        let linear = Mat3::from_mat4(world);
        let normal_matrix = if normals.is_some() && linear.determinant() != 0.0 {
            linear.inverse().transpose()
        } else {
            Mat3::ZERO
        };
        let base = self.vertices.len() as u32;
        for p in reader.read_positions().ok_or(INVALID)? {
            let normal = normals
                .as_mut()
                .and_then(Iterator::next)
                .map_or(Vec3::ZERO, |v| {
                    (normal_matrix * Vec3::from(v)).normalize_or_zero()
                });
            let color = colors
                .as_mut()
                .and_then(Iterator::next)
                .map_or(factor, |v| factor * Vec4::from(v));
            self.vertices.push(Vertex {
                position: world.transform_point3(Vec3::from(p)).to_array(),
                normal: normal.to_array(),
                uv: coords.as_mut().and_then(Iterator::next).unwrap_or_default(),
                color: color.to_array(),
                cutoff,
            });
        }
        let start = self.indices.len() as u32;
        let mut source = reader.read_indices().map(|i| i.into_u32());
        if source.is_none() && primitive.indices().is_some() {
            return Err(INVALID);
        }
        let mut indices = (0..count).map(|i| {
            let index = match &mut source {
                Some(iter) => iter.next().ok_or(INVALID)?,
                None => i as u32,
            };
            if index as usize >= positions {
                return Err(INVALID);
            }
            Ok(base + index)
        });
        if mode == Mode::Triangles {
            for index in indices {
                self.indices.push(index?);
            }
        } else {
            let mut a = indices.next().unwrap()?;
            let mut b = indices.next().unwrap()?;
            for (i, c) in indices.enumerate() {
                let c = c?;
                if mode == Mode::TriangleStrip && i % 2 == 1 {
                    self.indices.extend([b, a, c]);
                } else {
                    self.indices.extend([a, b, c]);
                }
                if mode == Mode::TriangleStrip {
                    a = b;
                }
                b = c;
            }
        }
        self.batches.push(Batch {
            indices: start..self.indices.len() as u32,
            texture,
            blend: cutoff == -2.,
        });
        Ok(())
    }
}

fn data_uri(uri: &str) -> Result<Vec<u8>, &'static str> {
    if !uri.starts_with("data:") {
        return Err(EXTERNAL);
    }
    // None prevents path resolution; the buffer decoder also handles base64 image URIs.
    buffer::Data::from_source(buffer::Source::Uri(uri), None)
        .map(|v| v.0)
        .map_err(|_| INVALID)
}

fn decode_image(
    source: Source<'_>,
    buffers: &[Cow<'_, [u8]>],
    max_size: u32,
) -> Result<RgbaImage, &'static str> {
    let encoded;
    let bytes = match source {
        Source::View { view, .. } => {
            let end = view.offset().checked_add(view.length()).ok_or(INVALID)?;
            buffers[view.buffer().index()]
                .get(view.offset()..end)
                .ok_or(INVALID)?
        }
        Source::Uri { uri, .. } => {
            encoded = data_uri(uri)?;
            &encoded[..]
        }
    };
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| INVALID)?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(192 << 20);
    reader.limits(limits);
    let mut image = reader.decode().map_err(|_| "模型贴图无法解码")?;
    let max_size = max_size.min(2048);
    if image.width().max(image.height()) > max_size {
        image = image.thumbnail(max_size, max_size);
    }
    Ok(image.into_rgba8())
}

pub(super) fn read(path: &Path, max_size: u32) -> Result<Scene, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    if len > MAX_FILE {
        return Err(TOO_LARGE.into());
    }
    let mut file = file.take(MAX_FILE + 1);
    // Isolate parser assertions on malformed third-party files from subsequent jobs.
    std::panic::catch_unwind(move || {
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("obj"))
        {
            Scene::obj(BufReader::new(file))
        } else {
            let mut bytes = Vec::with_capacity(len as usize);
            file.read_to_end(&mut bytes).map_err(|_| INVALID)?;
            Scene::glb(&bytes, max_size)
        }
    })
    .unwrap_or(Err(INVALID))
    .map_err(str::to_owned)
}

#[cfg(test)]
mod tests;
