struct Quad {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
    @location(1) @interpolate(flat) index: u32,
}

override columns: f32 = 1.0;

@vertex fn vertex(@builtin(vertex_index) vertex_id: u32, @builtin(instance_index) row: u32) -> Quad {
    let uv = array<vec2f, 6>(
        vec2f(0., 0.), vec2f(0., 1.), vec2f(1., 1.),
        vec2f(0., 0.), vec2f(1., 1.), vec2f(1., 0.)
    )[vertex_id];
    let x = (uv.x + f32(row)) / columns;
    return Quad(vec4f(x * 2. - 1., 1. - uv.y * 2., 0., 1.), uv, row);
}
