/// Move a place on a texture so that a linear sampler shows sharp texels with smooth edges.
///
/// Both are measured in texels, and `width` is what one pixel covers. A large texel keeps
/// the color of its middle, except within the one pixel that also shows its neighbour.
/// Without that pixel all edges would jump from pixel to pixel while the view moves. From
/// afar, where a pixel covers a whole texel, nothing changes.
fn crisp(texel: vec2<f32>, width: vec2<f32>) -> vec2<f32> {
    let corner = floor(texel + 0.5);
    let way = (texel - corner) / clamp(width, vec2(1e-4), vec2(1.0));
    return corner + clamp(way, vec2(-0.5), vec2(0.5));
}
