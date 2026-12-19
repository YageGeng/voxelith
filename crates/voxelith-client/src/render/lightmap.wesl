import bevy_render::color_operations::srgb_to_linear;

@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var<uniform> lightmap: array<vec4<f32>, 16>;

/// Interpolate light levels and apply directional shade and AO before the sRGB transfer.
fn shade(color: vec4<f32>, uv_b: vec2<f32>) -> vec4<f32> {
    let x = clamp(uv_b.x * 15.0, 0.0, 15.0);
    let light = mix(lightmap[u32(floor(x))].rgb, lightmap[u32(ceil(x))].rgb, fract(x));
    return vec4(color.rgb * srgb_to_linear(light * uv_b.y), color.a);
}
