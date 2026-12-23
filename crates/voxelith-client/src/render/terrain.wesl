import bevy_pbr::render::{
    forward_io::FragmentOutput,
    mesh_functions,
    mesh_view_bindings::{globals, view},
    view_transformations::position_world_to_clip,
    pbr_bindings::{base_color_sampler, base_color_texture, material},
    pbr_functions::alpha_discard,
};
import super::lightmap::{shade, with_held_light};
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
}

/// Restore linear RGB10 and split animation metadata from interpolated lighting.
@vertex
fn vertex(@builtin(instance_index) instance: u32, @location(0) position: vec3<f32>,
          @location(2) uv: vec2<u32>, @location(3) light: vec4<u32>,
          @location(5) tint: u32) -> TerrainVaryings {
    var out: TerrainVaryings;
    let transform = mesh_functions::get_world_from_local(instance);
    out.world_position = mesh_functions::mesh_position_local_to_world(transform, vec4(position, 1.0));
    out.position = position_world_to_clip(out.world_position.xyz);
    @if(FIRST_PERSON_HAND) {
        // Preserve a 70 degree vertical field of view and the window aspect ratio.
        let scale = (1.0 / tan(radians(35.0))) / view.clip_from_view[1][1];
        out.position.x *= scale;
        out.position.y *= scale;
        // Reserve the nearest tenth of reverse-Z for hands, retaining their own depth order.
        out.position.z = 0.9 * out.position.w + 0.1 * out.position.z;
    }
    // Transform the tagged diagonal's normal as a direction, so a rotating
    // model keeps the same sprite orientation as a stationary plant.
    var u = uv.x;
    let plane = tint >> 30u;
    if (plane != 0u) {
        let normal = transform * vec4(-1.0, 0.0, select(1.0, -1.0, plane == 2u), 0.0);
        if (dot(view.world_position.xyz - out.world_position.xyz, normal.xyz) < 0.0) {
            // The tile occupies the middle half of its slot. Add before
            // subtracting to exchange the edges without unsigned underflow.
            let slot = u32(animation.z);
            u = u + slot - 2u * (u % slot);
        }
    }
    // Decode exact binary atlas coordinates before interpolation.
    out.uv = vec2<f32>(vec2(u, uv.y)) / 65536.0;
    // Restore quarter-level sums and shade percentages before interpolation.
    out.light = vec3<f32>(light.xyz) / vec3(4.0, 4.0, 100.0);
    out.frames = light.w;
    let rgb = vec3(tint, tint >> 10u, tint >> 20u) & vec3(1023u);
    out.color = vec4(vec3<f32>(rgb) / 1023.0, 1.0);
    return out;
}

/// Animate both atlases and select the fog target when specializing the blend mode.
///
/// The material is unlit without tonemapping, so sample its texture directly instead of
/// assembling Bevy's full PBR input for every pixel.
@fragment
fn fragment(in: TerrainVaryings) -> FragmentOutput {
    var uv = in.uv;
    if (in.frames > 0u) {
        let frame = u32(globals.time * animation.y) % in.frames;
        uv.y += f32(frame) * animation.x;
    }
    let texel = in.color * textureSampleBias(base_color_texture, base_color_sampler, uv, view.mip_bias);
    @if(BLEND_MULTIPLY) {
        // The scene behind glass is already lit and fogged. Fade the multiplier
        // toward white and use unit alpha to leave only the colour product.
        let radius = distance(in.world_position.xyz, view.world_position.xyz);
        let range = dome.direction_range.zw;
        let fog = saturate((radius - range.x) / (range.y - range.x));
        return FragmentOutput(vec4(mix(texel.rgb, vec3(1.0), fog), 1.0));
    }
    @else {
        let color = alpha_discard(material.flags, material.alpha_cutoff, texel);
        // Use the same render space for chunks, travellers and projected hands.
        let lighting = with_held_light(in.light, in.world_position.xyz);
        var shaded = shade(color, lighting);
        // Discard masked texels before computing distance and skip the gradient up close.
        let offset = in.world_position.xyz - view.world_position.xyz;
        let radius = length(offset);
        // The first pair holds the sun direction used by sky_color.
        let range = dome.direction_range.zw;
        if (radius > range.x) {
            let fog = saturate((radius - range.x) / (range.y - range.x));
            shaded = vec4(mix(shaded.rgb, sky_color(offset / radius), fog), shaded.a);
        }
        return FragmentOutput(shaded);
    }
}
