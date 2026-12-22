// explorer-gpui patch (PS-15): backdrop blur. Two passes over a copy of the
// target drawn so far: `fs_horizontal` blurs it along x into a scratch
// texture, `fs_vertical` blurs that along y and replaces the target inside
// the rounded shape, mixing with the copy by the shape's coverage.

struct Params {
    viewport_size: vec2<f32>,
    sigma: f32,
    radius: i32,
    // min.xy, max.xy of the area this pass draws, in pixels.
    rect: vec4<f32>,
    // origin.xy, size.xy of the blurred shape.
    bounds: vec4<f32>,
    // top_left, top_right, bottom_right, bottom_left.
    corner_radii: vec4<f32>,
}

@group(0) @binding(0) var<uniform> params: Params;
// What the pass blurs: the copy of the target (horizontal), the scratch (vertical).
@group(0) @binding(1) var t_input: texture_2d<f32>;
// The copy of the target, which the vertical pass mixes the blur with.
@group(0) @binding(2) var t_source: texture_2d<f32>;

@vertex
fn vs_main(@builtin(vertex_index) vertex_id: u32) -> @builtin(position) vec4<f32> {
    let unit_vertex = vec2<f32>(f32(vertex_id & 1u), f32(vertex_id >> 1u));
    let position = mix(params.rect.xy, params.rect.zw, unit_vertex);
    let device_position = position / params.viewport_size * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    return vec4<f32>(device_position, 0.0, 1.0);
}

// The Gaussian-weighted mean of `src` along `axis`, clamped at its edges.
fn blur(src: texture_2d<f32>, pixel: vec2<i32>, axis: vec2<i32>) -> vec4<f32> {
    let last = vec2<i32>(textureDimensions(src)) - vec2<i32>(1);
    var sum = vec4<f32>(0.0);
    var weight_sum = 0.0;
    for (var i = -params.radius; i <= params.radius; i += 1) {
        let weight = exp(-f32(i * i) / (2.0 * params.sigma * params.sigma));
        let at = clamp(pixel + axis * i, vec2<i32>(0), last);
        sum += textureLoad(src, at, 0) * weight;
        weight_sum += weight;
    }
    return sum / weight_sum;
}

@fragment
fn fs_horizontal(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    return blur(t_input, vec2<i32>(position.xy), vec2<i32>(1, 0));
}

fn pick_corner_radius(center_to_point: vec2<f32>) -> f32 {
    if (center_to_point.x < 0.0) {
        return select(params.corner_radii.w, params.corner_radii.x, center_to_point.y < 0.0);
    }
    return select(params.corner_radii.z, params.corner_radii.y, center_to_point.y < 0.0);
}

// Signed distance of the point to the shape's border: negative inside.
fn shape_sdf(point: vec2<f32>) -> f32 {
    let half_size = params.bounds.zw / 2.0;
    let center_to_point = point - (params.bounds.xy + half_size);
    let corner_radius = pick_corner_radius(center_to_point);
    let corner_center_to_point = abs(center_to_point) - half_size + corner_radius;
    if (corner_radius == 0.0) {
        return max(corner_center_to_point.x, corner_center_to_point.y);
    }
    return length(max(vec2<f32>(0.0), corner_center_to_point)) +
        min(0.0, max(corner_center_to_point.x, corner_center_to_point.y)) - corner_radius;
}

@fragment
fn fs_vertical(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(position.xy);
    let blurred = blur(t_input, pixel, vec2<i32>(0, 1));
    let original = textureLoad(t_source, pixel, 0);
    let coverage = saturate(0.5 - shape_sdf(position.xy));
    return mix(original, blurred, coverage);
}
