import bevy_pbr::render::{
    forward_io::FragmentOutput,
    mesh_functions,
    mesh_view_bindings::{globals, view},
    view_transformations::position_world_to_clip,
    pbr_bindings::{base_color_sampler, base_color_texture, material},
    pbr_functions::alpha_discard,
};
import bevy_pbr::prepass::utils::prepass_depth;
import super::lightmap::{shade, with_held_light};
import super::wind::sway;
import super::super::sky::atmosphere::{dome, sky_color};

// The normalized distance between two frames and the frame rate.
@group(constants::MATERIAL_BIND_GROUP) @binding(101)
var<uniform> animation: vec2<f32>;

// Keep frame counts flat so interpolation cannot round a strip down by one.
struct TerrainVaryings {
    @builtin(position) position: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) light: vec3<f32>,
    @location(4) @interpolate(flat) frames: u32,
    @location(5) color: vec4<f32>,
}

/// Unpack the four words written by `Terrain::mesh`.
@vertex
fn vertex(@builtin(instance_index) instance: u32, @location(0) words: vec4<u32>) -> TerrainVaryings {
    var out: TerrainVaryings;
    let low = words & vec4(0xffffu);
    let high = words >> vec4(16u);
    // Chunks count steps of 1/1024 block from -8, and small models finer ones from -2.
    let flags = high.y;
    let small = (flags >> 15u) == 1u;
    let steps = select(1024.0, 16384.0, small);
    let position = vec3<f32>(vec3(low.x, high.x, low.y)) / steps - select(8.0, 2.0, small);
    let motion = (flags >> 12u) & 7u;
    // Restore quarter-level sums and shade percentages before interpolation.
    var light = vec3(flags & 63u, (flags >> 6u) & 63u, words.w >> 24u);
    @if(TAGGED_LIGHT) {
        // One tag lights the whole mesh with the levels of the cell around it. The kind of a
        // motion stays below the sky level.
        let tag = mesh_functions::get_tag(instance);
        light = vec3(((tag & 15u) << 2u) | (light.x & 3u), ((tag >> 4u) & 15u) << 2u, light.z);
    }
    let transform = mesh_functions::get_world_from_local(instance);
    out.world_position = mesh_functions::mesh_position_local_to_world(transform, vec4(position, 1.0));
    var sheen = 1.0;
    @if(SWAYS) {
        // A card keeps the kind of its motion below its sky level, which is a multiple of four.
        let mode = light.x & 3u;
        light.x &= 60u;
        if (motion != 0u) {
            let moved = sway(mode, motion, out.world_position.xyz, f32(light.x) / 4.0);
            out.world_position += vec4(moved.way, 0.0);
            sheen = moved.sheen;
        }
        out.frames = 1u;
    }
    @else {
        // A strip has a power of two of frames, and a static tile has one.
        out.frames = 1u << motion;
    }
    out.position = position_world_to_clip(out.world_position.xyz);
    @if(FIRST_PERSON_HAND) {
        // Preserve a 70 degree vertical field of view and the window aspect ratio.
        let scale = (1.0 / tan(radians(35.0))) / view.clip_from_view[1][1];
        out.position.x *= scale;
        out.position.y *= scale;
        // Reserve the nearest tenth of reverse-Z for hands, retaining their own depth order.
        out.position.z = 0.9 * out.position.w + 0.1 * out.position.z;
    }
    // Decode exact binary atlas coordinates before interpolation.
    out.uv = vec2<f32>(vec2(low.z, high.z)) / 65536.0;
    out.light = vec3<f32>(light) / vec3(4.0, 4.0, 100.0 / sheen);
    // The tint is stored as the square root of its linear channels.
    let root = vec3<f32>((vec3(words.w) >> vec3(0u, 8u, 16u)) & vec3(255u)) / 255.0;
    out.color = vec4(root * root, 1.0);
    return out;
}

/// Let water hide things the more, the longer the view passes through it.
///
/// The alpha of the texture is that of about six blocks of water seen from above.
@if(WATER)
fn water_opacity(alpha: f32, position: vec4<f32>, offset: vec3<f32>) -> f32 {
    let normal = normalize(cross(dpdx(offset), dpdy(offset)));
    let radius = length(offset);
    let facing = max(abs(dot(offset, normal)) / radius, 0.01);
    // A depth is the reciprocal of a distance, and zero where nothing solid follows.
    let solid = max(prepass_depth(position, 0u), 1e-6);
    var path = radius * (position.z / solid - 1.0);
    // Beside glass the water ends long before the next solid thing behind it.
    if (abs(normal.y) < 0.5 || offset.y > 0.0) {
        path = min(path, 6.0 / facing);
    }
    let clear = (1.0 - alpha) * exp(0.86 - 0.15 / facing - 0.11 * path);
    return 1.0 - min(clear, 1.0);
}

/// Animate both atlases and select the fog target when specializing the blend mode.
///
/// The material is unlit without tonemapping, so sample its texture directly instead of
/// assembling Bevy's full PBR input for every pixel.
@fragment
fn fragment(in: TerrainVaryings, @builtin(front_facing) outside: bool) -> FragmentOutput {
    var uv = in.uv;
    if (in.frames > 1u) {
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
        @if(WATER) {
            // A swimmer below looks at the back of the surface.
            shaded.a = select(shaded.a, water_opacity(shaded.a, in.position, offset), outside);
        }
        // The first pair holds the sun direction used by sky_color.
        let range = dome.direction_range.zw;
        if (radius > range.x) {
            let fog = saturate((radius - range.x) / (range.y - range.x));
            shaded = vec4(mix(shaded.rgb, sky_color(offset / radius), fog), shaded.a);
        }
        return FragmentOutput(shaded);
    }
}
