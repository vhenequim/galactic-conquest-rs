// The battle map's ground: up to 16 texture layers blended by per-vertex
// weights (sampled from a weight texture laid over the terrain lattice),
// a detail texture, and the baked light in the vertex colour, then lit
// like every other surface.

import bevy_pbr::render::{
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    forward_io::{VertexOutput, FragmentOutput},
};

struct TerrainParams {
    layer_count: u32,
    // Lattice points along one side of the weight texture.
    weight_side: f32,
    // World metres per repeat of the detail texture (0: no detail).
    detail_scale: f32,
    // How strongly the detail texture modulates the colour.
    detail_strength: f32,
    // Per layer, two rows of an affine map from world (x, y, z, 1) to UV.
    uv: array<vec4<f32>, 32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> terrain: TerrainParams;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var layer_textures: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var layer_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(103) var weight_textures: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(104) var weight_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(105) var detail_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(106) var detail_sampler: sampler;

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);
    let p = vec4<f32>(in.world_position.xyz, 1.0);
    let side = max(terrain.weight_side, 2.0);
    let tc = in.uv * ((side - 1.0) / side) + vec2<f32>(0.5 / side);
    var albedo = vec3<f32>(0.0);
    var total = 0.0;
    for (var i = 0u; i < terrain.layer_count; i = i + 1u) {
        let w4 = textureSampleLevel(weight_textures, weight_sampler, tc, i32(i / 4u), 0.0);
        let w = w4[i % 4u];
        let uv = vec2<f32>(dot(terrain.uv[2u * i], p), dot(terrain.uv[2u * i + 1u], p));
        let c = textureSample(layer_textures, layer_sampler, uv, i32(i)).rgb;
        albedo = albedo + c * w;
        total = total + w;
    }
    albedo = albedo / max(total, 1e-3);
    if terrain.detail_scale > 0.0 {
        let d = textureSample(detail_texture, detail_sampler, p.xz / terrain.detail_scale).rgb;
        // A mid-grey detail texture leaves the colour as it is.
        albedo = albedo * mix(vec3<f32>(1.0), d * 2.0, terrain.detail_strength);
    }
    pbr_input.material.base_color = vec4<f32>(albedo * pbr_input.material.base_color.rgb, 1.0);

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr_input);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
