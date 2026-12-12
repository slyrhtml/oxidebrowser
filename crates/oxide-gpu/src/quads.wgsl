struct Screen {
    size: vec2<f32>,
}

@group(0) @binding(0) var<uniform> screen: Screen;

struct Instance {
    @location(0) rect: vec4<f32>,
    @location(1) color: vec4<f32>,
    // x: corner radius, y: ring width (0 fills)
    @location(2) shape: vec2<f32>,
}

struct Vertex {
    @builtin(position) position: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) extent: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) shape: vec2<f32>,
}

@vertex
fn vertex(@builtin(vertex_index) index: u32, instance: Instance) -> Vertex {
    let corner = vec2<f32>(f32(index & 1u), f32((index >> 1u) & 1u));
    // Grow by a pixel so the antialiased edge is not cut off.
    let pixel = instance.rect.xy - 1.0 + corner * (instance.rect.zw + 2.0);
    let extent = instance.rect.zw * 0.5;
    var out: Vertex;
    out.position = vec4<f32>(
        pixel.x / screen.size.x * 2.0 - 1.0,
        1.0 - pixel.y / screen.size.y * 2.0,
        0.0,
        1.0,
    );
    out.local = pixel - instance.rect.xy - extent;
    out.extent = extent;
    out.color = instance.color;
    out.shape = instance.shape;
    return out;
}

@fragment
fn fragment(input: Vertex) -> @location(0) vec4<f32> {
    let radius = min(input.shape.x, min(input.extent.x, input.extent.y));
    let q = abs(input.local) - input.extent + radius;
    let distance = length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - radius;
    var coverage = clamp(0.5 - distance, 0.0, 1.0);
    if input.shape.y > 0.0 {
        coverage -= clamp(0.5 - (distance + input.shape.y), 0.0, 1.0);
    }
    return vec4<f32>(input.color.rgb, input.color.a * coverage);
}
