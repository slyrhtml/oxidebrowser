struct Screen {
    size: vec2<f32>,
}

@group(0) @binding(0) var<uniform> screen: Screen;
@group(1) @binding(0) var picture: texture_2d<f32>;
@group(1) @binding(1) var smooth_sampler: sampler;

struct Instance {
    // Where to draw, and where one copy of the image goes, both in pixels.
    @location(0) rect: vec4<f32>,
    @location(1) tile: vec4<f32>,
    @location(2) repeat: vec2<f32>,
    // A gradient's origin in the tile, and positions per pixel.
    @location(3) line: vec4<f32>,
    // Strip start and scale, shape (0 none, 1 line, 2 circles), repeating.
    @location(4) along: vec4<f32>,
    @location(5) round: vec4<f32>,
    @location(6) radius: f32,
}

struct Vertex {
    @builtin(position) position: vec4<f32>,
    // Measured from the top left of the tile.
    @location(0) in_tile: vec2<f32>,
    // Position from the middle of the rectangle, and half its size.
    @location(1) local: vec2<f32>,
    @location(2) @interpolate(flat) extent: vec2<f32>,
    // The same for the rectangle with rounded corners.
    @location(3) round_local: vec2<f32>,
    @location(4) @interpolate(flat) round_extent: vec2<f32>,
    @location(5) @interpolate(flat) size: vec2<f32>,
    @location(6) @interpolate(flat) repeat: vec2<f32>,
    @location(7) @interpolate(flat) line: vec4<f32>,
    @location(8) @interpolate(flat) along: vec4<f32>,
    @location(9) @interpolate(flat) radius: f32,
}

@vertex
fn vertex(@builtin(vertex_index) index: u32, instance: Instance) -> Vertex {
    let corner = vec2<f32>(f32(index & 1u), f32((index >> 1u) & 1u));
    // Grow by a pixel so the antialiased edge is not cut off.
    let pixel = instance.rect.xy - 1.0 + corner * (instance.rect.zw + 2.0);
    var out: Vertex;
    out.position = vec4<f32>(
        pixel.x / screen.size.x * 2.0 - 1.0,
        1.0 - pixel.y / screen.size.y * 2.0,
        0.0,
        1.0,
    );
    out.in_tile = pixel - instance.tile.xy;
    out.extent = instance.rect.zw * 0.5;
    out.local = pixel - instance.rect.xy - out.extent;
    out.round_extent = instance.round.zw * 0.5;
    out.round_local = pixel - instance.round.xy - out.round_extent;
    out.size = instance.tile.zw;
    out.repeat = instance.repeat;
    out.line = instance.line;
    out.along = instance.along;
    out.radius = instance.radius;
    return out;
}

// How much of a pixel falls within a rectangle with rounded corners.
fn coverage(local: vec2<f32>, extent: vec2<f32>, radius: f32) -> f32 {
    let r = min(radius, min(extent.x, extent.y));
    let q = abs(local) - extent + r;
    let distance = length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
    return clamp(0.5 - distance, 0.0, 1.0);
}

@fragment
fn fragment(input: Vertex) -> @location(0) vec4<f32> {
    // Without repeating, the far edge must not bleed into the near one.
    let half = 0.5 / vec2<f32>(textureDimensions(picture));
    let far = vec2<f32>(1.0) - half;

    let plain = input.in_tile / input.size;
    let plain_uv = select(clamp(plain, half, far), plain, input.repeat > vec2<f32>(0.0));

    // A gradient is measured within one copy of its tile.
    let wrapped = input.in_tile - floor(plain) * input.size;
    let point = select(input.in_tile, wrapped, input.repeat > vec2<f32>(0.0));
    let from_origin = (point - input.line.xy) * input.line.zw;
    let position = select(from_origin.x + from_origin.y, length(from_origin), input.along.z > 1.5);
    let strip = (position - input.along.x) * input.along.y;
    let strip_uv = select(clamp(strip, half.x, far.x), fract(strip), input.along.w > 0.0);

    let uv = select(plain_uv, vec2<f32>(strip_uv, 0.5), input.along.z > 0.0);
    let color = textureSampleLevel(picture, smooth_sampler, uv, 0.0);
    // The same edges as a box has, so that neither shows around the other.
    var shown = coverage(input.local, input.extent, 0.0);
    if input.radius > 0.0 {
        shown = min(shown, coverage(input.round_local, input.round_extent, input.radius));
    }
    return vec4<f32>(color.rgb, color.a * shown);
}
