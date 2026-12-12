struct Screen {
    size: vec2<f32>,
}

@group(0) @binding(0) var<uniform> screen: Screen;
@group(1) @binding(0) var picture: texture_2d<f32>;
@group(1) @binding(1) var smooth_sampler: sampler;

struct Vertex {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) repeat: vec2<f32>,
    // Position from the middle of the rectangle, and half its size.
    @location(2) local: vec2<f32>,
    @location(3) @interpolate(flat) extent: vec2<f32>,
}

@vertex
fn vertex(
    @builtin(vertex_index) index: u32,
    @location(0) rect: vec4<f32>,
    @location(1) tile: vec4<f32>,
    @location(2) repeat: vec2<f32>,
) -> Vertex {
    let corner = vec2<f32>(f32(index & 1u), f32((index >> 1u) & 1u));
    // Grow by a pixel so the antialiased edge is not cut off.
    let pixel = rect.xy - 1.0 + corner * (rect.zw + 2.0);
    var out: Vertex;
    out.position = vec4<f32>(
        pixel.x / screen.size.x * 2.0 - 1.0,
        1.0 - pixel.y / screen.size.y * 2.0,
        0.0,
        1.0,
    );
    out.uv = (pixel - tile.xy) / tile.zw;
    out.repeat = repeat;
    out.extent = rect.zw * 0.5;
    out.local = pixel - rect.xy - out.extent;
    return out;
}

@fragment
fn fragment(input: Vertex) -> @location(0) vec4<f32> {
    // Without repeating, the far edge must not bleed into the near one.
    let half = 0.5 / vec2<f32>(textureDimensions(picture));
    let inside = clamp(input.uv, half, vec2<f32>(1.0) - half);
    let uv = select(inside, input.uv, input.repeat > vec2<f32>(0.0));
    let color = textureSample(picture, smooth_sampler, uv);
    // The same edge as a box has, so that neither shows around the other.
    let q = abs(input.local) - input.extent;
    let distance = length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0);
    return vec4<f32>(color.rgb, color.a * clamp(0.5 - distance, 0.0, 1.0));
}
