import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_functions,
    view_transformations::position_world_to_clip,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{alpha_discard, main_pass_post_lighting_processing},
};
import super::lightmap::shade;

/// Restore linear RGB10 before interpolation for both terrain and fluid materials.
@vertex
fn vertex(@builtin(instance_index) instance: u32, @location(0) position: vec3<f32>,
          @location(2) uv: vec2<f32>, @location(3) light: vec2<f32>,
          @location(5) tint: u32) -> VertexOutput {
    var out: VertexOutput;
    let transform = mesh_functions::get_world_from_local(instance);
    out.world_position = mesh_functions::mesh_position_local_to_world(transform, vec4(position, 1.0));
    out.position = position_world_to_clip(out.world_position.xyz);
    out.uv = uv;
    out.uv_b = light;
    let rgb = vec3(tint, tint >> 10u, tint >> 20u) & vec3(1023u);
    out.color = vec4(vec3<f32>(rgb) / 1023.0, 1.0);
    @if(VERTEX_OUTPUT_INSTANCE_INDEX)
    out.instance_index = instance;
    @if(VISIBILITY_RANGE_DITHER)
    out.visibility_range_dither = mesh_functions::get_visibility_range_dither_level(instance, transform[3]);
    return out;
}

/// Shade the tinted atlas in linear space while preserving Bevy's alpha and fog handling.
@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    let input = pbr_input_from_standard_material(in, is_front);
    let color = alpha_discard(input.material.flags, input.material.alpha_cutoff, input.material.base_color);

    let shaded = shade(color, in.uv_b);
    return FragmentOutput(main_pass_post_lighting_processing(input, shaded));
}
