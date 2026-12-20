import bevy_render::color_operations::srgb_to_linear;

// Match the four explicit vec4 rows of AtmosphereData without implicit padding.
struct Atmosphere {
    sky: vec4<f32>,
    horizon: vec4<f32>,
    glow: vec4<f32>,
    direction_range: vec4<f32>,
}
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var<storage, read> dome: Atmosphere;

/// Return linear RGB for a unit view ray, including the lower wing of twilight.
fn sky_color(ray: vec3<f32>) -> vec3<f32> {
    let elevation = degrees(asin(clamp(ray.y, -1.0, 1.0)));
    let base = mix(dome.horizon.xyz, dome.sky.xyz, smoothstep(0.0, 15.0, elevation));
    let facing = max(0.0, dot(ray.xz, dome.direction_range.xy) / max(0.00001, length(ray.xz)));
    // Preserve the fog color at zero elevation. Below it, let the haze
    // attenuate the lower wing so it does not mirror a second sunset.
    let angle = abs(elevation);
    let rise = select(smoothstep(0.0, 20.0, angle), smoothstep(0.0, 4.0, angle), elevation > 0.0);
    let band = rise * (1.0 - smoothstep(0.0, 20.0, angle));
    let color = mix(base, dome.glow.rgb, dome.glow.a * facing * band);
    return srgb_to_linear(color);
}
