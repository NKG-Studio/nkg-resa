use super::*;
use serde_json::json;

fn glb(json: serde_json::Value, bin: &[u8]) -> Vec<u8> {
    gltf::Glb {
        header: gltf::binary::Header {
            magic: *b"glTF",
            version: 2,
            length: 0,
        },
        json: Cow::Owned(serde_json::to_vec(&json).unwrap()),
        bin: (!bin.is_empty()).then_some(Cow::Borrowed(bin)),
    }
    .to_vec()
    .unwrap()
}

#[test]
fn obj_ignores_external_libraries_but_keeps_vertex_colors() {
    let obj = b"mtllib ../outside.mtl\nv 0 0 0 1 0 0\nv 0 2 0 0 1 0\nv 1 0 0 0 0 1\nf -3 -2 -1\n";
    let scene = Scene::obj(&obj[..]).unwrap();
    assert_eq!(scene.vertices[0].color, [1., 0., 0., 1.]);
    assert_eq!(scene.center, Vec3::new(0.5, 1., 0.));
    assert!(Scene::obj(&b"v 1 1 1\nv 1 1 1\nv 1 1 1\nf 1 2 3\n"[..]).is_err());
}

#[test]
fn rejects_external_resources_and_cyclic_nodes() {
    for uri in [
        "file:///demo.bin",
        "../demo.bin",
        "https://example.org/demo.bin",
    ] {
        let bytes = glb(
            json!({"asset":{"version":"2.0"}, "buffers":[{"uri":uri,"byteLength":4}]}),
            &[],
        );
        assert!(matches!(Scene::glb(&bytes, 1024), Err(EXTERNAL)));
    }
    let bytes = glb(
        json!({"asset":{"version":"2.0"}, "images":[{"uri":"../demo.png"}]}),
        &[],
    );
    assert!(matches!(Scene::glb(&bytes, 1024), Err(EXTERNAL)));
    let cycle = glb(
        json!({"asset":{"version":"2.0"},"scenes":[{"nodes":[0]}],"nodes":[{"children":[0]}]}),
        &[],
    );
    assert!(matches!(Scene::glb(&cycle, 1024), Err(INVALID)));
}

#[test]
fn textured_glb_applies_parent_transform_and_inverse_transpose() {
    let mut bytes = Vec::new();
    for p in [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]] {
        let n = std::f32::consts::FRAC_1_SQRT_2;
        for f in p.into_iter().chain([0.0_f32, n, n, p[0], p[1]]) {
            bytes.extend(f.to_le_bytes());
        }
    }
    let mut png = Cursor::new(Vec::new());
    RgbaImage::from_pixel(1, 1, image::Rgba([20, 120, 255, 255]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let png = png.into_inner();
    bytes.extend(&png);
    let doc = json!({
        "asset":{"version":"2.0"}, "scenes":[{"nodes":[0]}],
        "nodes":[{"translation":[3,1,0],"children":[1]}, {"scale":[1,2,1],"mesh":0}],
        "buffers":[{"byteLength": bytes.len()}],
        "bufferViews":[{"buffer":0,"byteLength":96,"byteStride":32},
                    {"buffer":0,"byteOffset":96,"byteLength":png.len()}],
        "accessors":[
            {"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]},
            {"bufferView":0,"byteOffset":12,"componentType":5126,"count":3,"type":"VEC3"},
            {"bufferView":0,"byteOffset":24,"componentType":5126,"count":3,"type":"VEC2"}],
        "images":[{"bufferView":1,"mimeType":"image/png"}],"textures":[{"source":0}],
        "materials":[{"pbrMetallicRoughness":{"baseColorFactor":[1,0.5,0,1],"baseColorTexture":{"index":0}}}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0,"NORMAL":1,"TEXCOORD_0":2},"material":0}]}]
    });
    let scene = Scene::glb(&glb(doc, &bytes), 1024).unwrap();
    assert_eq!(scene.vertices[2].position, [3., 3., 0.]);
    assert_eq!(scene.vertices[2].uv, [0., 1.]);
    assert_eq!(scene.vertices[2].color, [1., 0.5, 0., 1.]);
    let normal = Vec3::from(scene.vertices[2].normal);
    assert!(normal.abs_diff_eq(Vec3::new(0., 1., 2.).normalize(), 1e-6));
    let index = scene.batches[0].texture.unwrap();
    assert_eq!(scene.images[&index].get_pixel(0, 0).0, [20, 120, 255, 255]);
}
