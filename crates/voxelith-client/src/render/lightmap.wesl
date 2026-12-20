import bevy_render::color_operations::srgb_to_linear;

@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var<storage, read> lightmap: array<vec4<f32>, 256>;

/// Interpolate block levels within each sky row, then blend the two rows.
fn shade(color: vec4<f32>, lighting: vec3<f32>) -> vec4<f32> {
    // Interpolated channels already use lightmap coordinates.
    let levels = clamp(lighting.xy, vec2(0.0), vec2(15.0));
    let lo = vec2<u32>(floor(levels));
    let hi = vec2<u32>(ceil(levels));
    let t = fract(levels);
    let a = mix(lightmap[lo.x * 16u + lo.y].rgb, lightmap[lo.x * 16u + hi.y].rgb, t.y);
    let b = mix(lightmap[hi.x * 16u + lo.y].rgb, lightmap[hi.x * 16u + hi.y].rgb, t.y);
    let light = mix(a, b, t.x);
    return vec4(color.rgb * srgb_to_linear(light * lighting.z), color.a);
}
