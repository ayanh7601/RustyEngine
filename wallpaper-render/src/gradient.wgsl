struct Uniforms {
    time: f32,
    speed: f32,
    hue: f32,
    _pad: f32,
};
@group(0) @binding(0) var<uniform> u: Uniforms;

const PI: f32 = 3.141592653589793;

fn hue_rotate(color: vec3<f32>, angle: f32) -> vec3<f32> {
    let axis = vec3<f32>(0.57735026919, 0.57735026919, 0.57735026919);
    return color * cos(angle)
        + cross(axis, color) * sin(angle)
        + axis * dot(axis, color) * (1.0 - cos(angle));
}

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
    let t = u.time * u.speed;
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
    // 210 degrees is the built-in gradient's neutral setting.
    col = hue_rotate(col, (u.hue - 210.0) * PI / 180.0);
    return vec4(col, 1.0);
}
