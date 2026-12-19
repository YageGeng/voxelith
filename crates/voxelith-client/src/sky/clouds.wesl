import bevy_pbr::render::forward_io::{VertexOutput, FragmentOutput};
import bevy_pbr::render::mesh_view_bindings::view;
import bevy_render::color_operations::srgb_to_linear;

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> tint: vec4<f32>;

// Match CloudMesher::RADIUS and CloudMesher::FADE in block units.
const cloud_range = vec2(512.0, 128.0);

/// Combine display-space face shade and weather before conversion, bypassing terrain fog.
@fragment
fn fragment(in: VertexOutput) -> FragmentOutput {
    // Use the current camera rather than the eye at the last mesh build.
    let radius = distance(in.world_position.xz, view.world_position.xz);
    let fade = clamp((cloud_range.x - radius) / cloud_range.y, 0.0, 1.0);
    let alpha = fade * tint.a;
    return FragmentOutput(vec4(srgb_to_linear(in.color.rgb * tint.rgb), alpha));
}
