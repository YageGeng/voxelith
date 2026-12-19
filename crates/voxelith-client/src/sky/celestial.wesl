import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::view,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::main_pass_post_lighting_processing,
};

// Match Body::CUTOFF so whole-disc culling meets the per-ray fade.
const cutoff = -0.06975647;

/// Fade every ray independently so a single rotating star mesh can cross the horizon.
@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    let input = pbr_input_from_standard_material(in, is_front);
    let ray = normalize(in.world_position.xyz - view.world_position.xyz);
    var color = input.material.base_color;
    // Inward normals point back from each quad center. Fade the entire disc
    // before its center is culled, even where its upper edge remains above the horizon.
    color.a *= smoothstep(cutoff, 0.0, min(ray.y, -in.world_normal.y));
    return FragmentOutput(main_pass_post_lighting_processing(input, color));
}
