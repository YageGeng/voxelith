import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::globals,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{alpha_discard, main_pass_post_lighting_processing},
};
import super::lightmap::shade;

@group(constants::MATERIAL_BIND_GROUP) @binding(101)
var<uniform> frames: u32;

/// Animate only UV_0, preserving the shared terrain vertex stage's decoded RGB10 tint.
@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var animated = in;
    // Bevy wraps hourly, an exact 36000 ticks for the default 32-frame strip.
    let frame = u32(globals.time * 10.0) % frames;
    animated.uv.y += f32(frame) / f32(frames);
    let input = pbr_input_from_standard_material(animated, is_front);
    let color = alpha_discard(input.material.flags, input.material.alpha_cutoff, input.material.base_color);

    let shaded = shade(color, in.uv_b);
    return FragmentOutput(main_pass_post_lighting_processing(input, shaded));
}
