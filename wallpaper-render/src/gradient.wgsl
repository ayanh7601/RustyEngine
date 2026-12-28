struct Uniforms { time: f32, _pad: vec3<f32> };
@group(0) @binding(0) var<uniform> u: Uniforms;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs(@builtin(vertex_index) i: u32) -> VsOut {
    var pos = array<vec2<f32>, 3>(
        vec2(-1.0, -1.0),
        vec2( 3.0, -1.0),
        vec2(-1.0,  3.0),
    );
    var out: VsOut;
    out.pos = vec4(pos[i], 0.0, 1.0);
    out.uv = pos[i] * 0.5 + 0.5;
    return out;
}

@fragment
fn fs(in: VsOut) -> @location(0) vec4<f32> {
    let t = u.time;
    let uv = in.uv;
    let c1 = vec3(0.10, 0.15, 0.45);
    let c2 = vec3(0.65, 0.20, 0.55);
    let c3 = vec3(0.95, 0.60, 0.20);
    let w = sin(uv.x * 4.0 + t * 0.6) * 0.5 + 0.5;
    let w2 = sin(uv.y * 3.0 - t * 0.4) * 0.5 + 0.5;
    var col = mix(c1, c2, w);
    col = mix(col, c3, w2 * 0.5);
    let d = distance(uv, vec2(0.5));
    col *= 1.0 - d * 0.8;
    return vec4(col, 1.0);
}
