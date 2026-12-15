struct Camera {
    clip: mat4x4f,
    view: mat4x4f,
};
@group(0) @binding(0) var<uniform> camera: Camera;
@group(0) @binding(1) var filtering: sampler;
@group(1) @binding(0) var albedo: texture_2d<f32>;

struct Fragment {
    @builtin(position) clip: vec4f,
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
    @location(2) uv: vec2f,
    @location(3) color: vec4f,
    @location(4) @interpolate(flat) cutoff: f32,
};

@vertex
fn vs_main(@location(0) position: vec3f, @location(1) normal: vec3f,
           @location(2) uv: vec2f, @location(3) color: vec4f,
           @location(4) cutoff: f32) -> Fragment {
    var out: Fragment;
    out.clip = camera.clip * vec4f(position, 1.0);
    out.position = (camera.view * vec4f(position, 1.0)).xyz;
    out.normal = (camera.view * vec4f(normal, 0.0)).xyz;
    out.uv = uv;
    out.color = color;
    out.cutoff = cutoff;
    return out;
}

@fragment
fn fs_main(in: Fragment) -> @location(0) vec4f {
    let base = in.color * textureSample(albedo, filtering, in.uv);
    // Missing normals use the actual face, including non-uniform scales and reflections.
    let face = cross(dpdx(in.position), dpdy(in.position));
    var n = normalize(select(face, in.normal, dot(in.normal, in.normal) > 0.0));
    let eye = normalize(-in.position);
    if dot(n, eye) < 0.0 { n = -n; }
    let key = normalize(vec3f(-0.5, 0.8, 0.6));
    let fill = normalize(vec3f(0.8, 0.25, -0.45));
    let light = 0.31 + 0.1 * n.y + 0.64 * max(dot(n, key), 0.0) + 0.35 * max(dot(n, fill), 0.0);
    let gloss = 0.09 * pow(max(dot(n, normalize(key + eye)), 0.0), 36.0);
    let rgb = clamp(base.rgb * light + vec3f(gloss), vec3f(0.0), vec3f(1.0));
    // egui samples premultiplied gamma-space RGBA from the unorm render target.
    let gamma = select(1.055 * pow(rgb, vec3f(1.0 / 2.4)) - vec3f(0.055),
                       12.92 * rgb, rgb <= vec3f(0.0031308));
    let alpha = select(1.0, base.a, in.cutoff == -2.0);
    if base.a < in.cutoff || alpha <= 0.0 { discard; }
    return vec4f(gamma * alpha, alpha);
}
