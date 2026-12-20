import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::view,
};
import super::atmosphere::sky_color;

/// Use the same camera-relative direction as fogged geometry at this pixel.
@fragment
fn fragment(in: VertexOutput) -> FragmentOutput {
    let ray = normalize(in.world_position.xyz - view.world_position.xyz);
    return FragmentOutput(vec4(sky_color(ray), 1.0));
}
