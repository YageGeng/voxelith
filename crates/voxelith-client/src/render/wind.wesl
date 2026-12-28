import bevy_render::maths::PI_2;

/// The rows of `LocalWind::rows`. Only the first three ever change.
struct Wind {
    // Where it blows over X and Z, its strength, and its seconds within an hour.
    flow: vec4<f32>,
    // The render origin within one repetition of all patterns, first on the ground
    // and then as the drifting gusts see it.
    origin: vec4<f32>,
    // The height of the render origin within one repetition of the trembling leaves, and
    // then the modes of leaves and of whatever follows the current.
    height: vec4<f32>,
    // How often the four waves of the gusts fit into one repetition along X and Z, and
    // their parts of the whole.
    waves_x: vec4<f32>,
    waves_z: vec4<f32>,
    parts: vec4<f32>,
    // The same for two eddies, first along X and then along Z.
    eddies: vec4<f32>,
    // By how much each eddy turns the wind, and the two shares of its push.
    bend: vec4<f32>,
    // The length of a repetition, the contrast of the gusts, and the skylight that lets
    // none and all of the wind in.
    limits: vec4<f32>,
    // The way of a step, after how many steps they grow, and by how much.
    reach: vec4<f32>,
}
@group(constants::MATERIAL_BIND_GROUP) @binding(104) var<storage, read> wind: Wind;

/// How the air or the water moves one corner of a card.
struct Sway {
    // Blocks along X, Y and Z.
    way: vec3<f32>,
    // A factor for the brightness, because a gust shows the light side of the blades.
    sheen: f32,
}

/// Lean with two slow waves, by at most one block in total.
fn flow(place: vec2<f32>, seconds: f32) -> vec2<f32> {
    // The waves repeat after 32 blocks, a part of the common repetition.
    let phase = vec2(place.x + place.y, 2.0 * place.x - place.y) / 32.0;
    // Both periods divide the hour after which the seconds start again.
    let wave = sin(PI_2 * (phase + seconds / vec2(5.0, 3.125)));
    return wave.x * vec2(0.6, 0.25) + wave.y * vec2(0.15, -0.3);
}

/// Move a corner at a render position under a level of skylight from 0 to 15.
///
/// `steps` tells how much of the way a corner takes, as `Sway::at` counts it.
fn sway(mode: u32, steps: u32, position: vec3<f32>, sky: f32) -> Sway {
    let ground = position.xz + wind.origin.xy;
    let seconds = wind.flow.w;
    let count = f32(steps);
    if (mode == u32(wind.height.z)) {
        // Seven steps above its root a plant moves by up to 0.14 blocks.
        let lean = wind.reach.x * count * flow(ground, seconds);
        return Sway(vec3(lean.x, 0.0, lean.y), 1.0);
    }
    // The skylight tells how much of the wind gets here, and none of it enters a room.
    let share = saturate((sky - wind.limits.z) / (wind.limits.w - wind.limits.z));
    let open = share * share;
    if (open <= 0.0) {
        return Sway(vec3(0.0), 1.0);
    }
    let repeat = wind.limits.x;
    let drifted = (position.xz + wind.origin.zw) / repeat;
    let waves = wind.waves_x * drifted.x + wind.waves_z * drifted.y;
    let sum = dot(wind.parts, sin(PI_2 * waves));
    let gust = clamp(wind.limits.y * sum, -1.0, 1.0);
    // Even the best gust of the worst storm only just reaches the full way.
    let force = min(wind.flow.z * (wind.bend.z + wind.bend.w * gust), 1.0) * open;
    if (mode == u32(wind.height.y)) {
        // Neighbouring twigs tremble out of step, by at most 0.03 blocks. All
        // factors fit the common repetition and the 100 blocks of LocalWind::STOREY.
        let place = vec3(ground, position.y + wind.height.x);
        let phase = place * vec3(0.25, 0.1875, 0.21) + place.yzx * vec3(0.125, 0.09, 0.0625);
        let tremble = sin(PI_2 * (phase + seconds * vec3(0.8, 1.15, 0.95)));
        return Sway(0.03 * force * tremble.xzy / sqrt(3.0), 1.0);
    }
    // Standing eddies bend the wind by up to 32 degrees, which draws streamlines.
    let still = ground / repeat;
    let eddies = wind.eddies.xy * still.x + wind.eddies.zw * still.y;
    let turn = dot(wind.bend.xy, sin(PI_2 * eddies));
    let heading = wind.flow.xy * cos(turn) + vec2(-wind.flow.y, wind.flow.x) * sin(turn);
    // On top of the gust every plant quivers a little by itself.
    let phase = vec2(dot(still, vec2(160.0, -96.0)), dot(still, vec2(-128.0, -208.0)));
    let quiver = sin(PI_2 * (phase + seconds * vec2(0.9, 0.7)));
    let bend = heading * (0.82 + 0.14 * quiver.x)
        + vec2(-heading.y, heading.x) * (0.18 * quiver.y);
    let more = max(count - wind.reach.y, 0.0);
    let reach = wind.reach.x * count + wind.reach.z * more;
    let lean = reach * force * bend;
    let tip = min(reach / 0.1, 1.0);
    return Sway(vec3(lean.x, 0.0, lean.y), 1.0 + 0.06 * gust * tip * open);
}
