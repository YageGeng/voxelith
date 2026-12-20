import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_functions,
    mesh_view_bindings::{globals, view},
    view_transformations::position_world_to_clip,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{alpha_discard, main_pass_post_lighting_processing},
};
import super::lightmap::shade;
import super::super::sky::atmosphere::{dome, sky_color};

@group(constants::MATERIAL_BIND_GROUP) @binding(101)
var<uniform> animation: vec4<f32>;

// Keep frame counts flat so interpolation cannot round a strip down by one.
struct TerrainVaryings {
    @builtin(position) position: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) light: vec3<f32>,
    @location(4) @interpolate(flat) frames: u32,
    @location(5) color: vec4<f32>,
    @if(VERTEX_OUTPUT_INSTANCE_INDEX)
    @location(6) @interpolate(flat) instance_index: u32,
    @if(VISIBILITY_RANGE_DITHER)
    @location(7) @interpolate(flat) visibility_range_dither: i32,
}

/// Restore linear RGB10 and split animation metadata from interpolated lighting.
@vertex
fn vertex(@builtin(instance_index) instance: u32, @location(0) position: vec3<f32>,
          @location(2) uv: vec2<f32>, @location(3) light: vec4<u32>,
          @location(5) tint: u32) -> TerrainVaryings {
    var out: TerrainVaryings;
    let transform = mesh_functions::get_world_from_local(instance);
    out.world_position = mesh_functions::mesh_position_local_to_world(transform, vec4(position, 1.0));
    out.position = position_world_to_clip(out.world_position.xyz);
    out.uv = uv;
    // Restore quarter-level sums and shade percentages before interpolation.
    out.light = vec3<f32>(light.xyz) / vec3(4.0, 4.0, 100.0);
    out.frames = light.w;
    let rgb = vec3(tint, tint >> 10u, tint >> 20u) & vec3(1023u);
    out.color = vec4(vec3<f32>(rgb) / 1023.0, 1.0);
    @if(VERTEX_OUTPUT_INSTANCE_INDEX)
    out.instance_index = instance;
    @if(VISIBILITY_RANGE_DITHER)
    out.visibility_range_dither = mesh_functions::get_visibility_range_dither_level(instance, transform[3]);
    return out;
}

/// Animate the atlas before alpha testing and fog toward the corresponding sky ray.
@fragment
fn fragment(in: TerrainVaryings, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var surface: VertexOutput;
    surface.position = in.position;
    surface.world_position = in.world_position;
    surface.uv = in.uv;
    surface.color = in.color;
    @if(VERTEX_OUTPUT_INSTANCE_INDEX)
    surface.instance_index = in.instance_index;
    @if(VISIBILITY_RANGE_DITHER)
    surface.visibility_range_dither = in.visibility_range_dither;
    if (in.frames > 0u) {
        let frame = u32(globals.time * animation.y) % in.frames;
        surface.uv.y += f32(frame) * animation.x;
    }
    let input = pbr_input_from_standard_material(surface, is_front);
    let color = alpha_discard(input.material.flags, input.material.alpha_cutoff, input.material.base_color);
    var shaded = shade(color, in.light);
    // Skip the gradient for nearby surfaces and preserve water and sprite alpha.
    let offset = in.world_position.xyz - view.world_position.xyz;
    let radius = length(offset);
    // The first pair holds the sun direction used by sky_color.
    let range = dome.direction_range.zw;
    if (radius > range.x) {
        let fog = saturate((radius - range.x) / (range.y - range.x));
        shaded = vec4(mix(shaded.rgb, sky_color(offset / radius), fog), shaded.a);
    }
    return FragmentOutput(main_pass_post_lighting_processing(input, shaded));
}
