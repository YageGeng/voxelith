import bevy_render::color_operations::srgb_to_linear;

@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var<storage, read> lightmap: array<vec4<f32>, 256>;

// One chest in render space and its block emission, shared by all terrain draws.
@group(constants::MATERIAL_BIND_GROUP) @binding(103)
var<storage, read> held_light: vec4<f32>;

/// Raise only the block channel before the common lightmap applies warmth and flicker.
fn with_held_light(lighting: vec3<f32>, position: vec3<f32>) -> vec3<f32> {
    if (held_light.w <= lighting.y) {
        return lighting;
    }
    // Perspective interpolation can put a constant 15 a few f32 ulps below full sky.
    // When that row is already white, preserve the original lookup bit-for-bit:
    // changing columns would blend in slightly different amounts of row 14.
    if (lighting.x >= 15.0 - 1e-5 && all(lightmap[15u * 16u].rgb == vec3(1.0))) {
        return lighting;
    }
    let level = held_light.w - distance(position, held_light.xyz);
    return vec3(lighting.x, max(lighting.y, level), lighting.z);
}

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
