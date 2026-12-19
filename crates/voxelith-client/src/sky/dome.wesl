import bevy_pbr::render::forward_io::{VertexOutput, FragmentOutput};
import bevy_render::color_operations::srgb_to_linear;

// Keep member order and alignment in sync with the Rust ShaderType.
struct DomeUniform {
    sky: vec3<f32>,
    horizon: vec3<f32>,
    glow: vec4<f32>,
    azimuth: vec2<f32>,
}
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> dome: DomeUniform;

/// Interpolate by elevation and limit twilight to the sunward half of the dome.
@fragment
fn fragment(in: VertexOutput) -> FragmentOutput {
    let ray = normalize(in.world_normal);
    let elevation = degrees(asin(clamp(ray.y, -1.0, 1.0)));
    let base = mix(dome.horizon, dome.sky, smoothstep(0.0, 15.0, elevation));
    let facing = max(0.0, dot(ray.xz, dome.azimuth) / max(0.00001, length(ray.xz)));
    // Preserve the fog color at zero elevation. Below it, let the haze
    // attenuate the lower wing so it does not mirror a second sunset.
    let angle = abs(elevation);
    let rise = select(smoothstep(0.0, 20.0, angle), smoothstep(0.0, 4.0, angle), elevation > 0.0);
    let band = rise * (1.0 - smoothstep(0.0, 20.0, angle));
    let color = mix(base, dome.glow.rgb, dome.glow.a * facing * band);
    return FragmentOutput(vec4(srgb_to_linear(color), 1.0));
}
