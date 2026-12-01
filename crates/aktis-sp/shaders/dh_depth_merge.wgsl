// Writes the detail area's depth into the far terrain's depth buffer (M8 task 8), converted
// from the pack's projection to Distant Horizons' (`dhProjection`), so far water drawn later
// (`dh_water`) is hidden behind nearer detail terrain. Both are GL perspective projections
// whose depth Aktis stores as (z_ndc + 1) / 2.

@group(0) @binding(0) var depth: texture_depth_2d;
// x, y = the pack projection's near and far planes; z, w = dhNearPlane, dhFarPlane.
@group(0) @binding(1) var<uniform> planes: vec4<f32>;

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) p: vec4<f32>) -> @builtin(frag_depth) f32 {
    let d = textureLoad(depth, vec2<i32>(p.xy), 0);
    if d >= 1.0 {
        discard;
    }
    let n = planes.x;
    let f = planes.y;
    let n2 = planes.z;
    let f2 = planes.w;
    // Distance along the view axis, then the same point's depth in the far projection.
    let z = d * 2.0 - 1.0;
    let view = 2.0 * n * f / ((f + n) - z * (f - n));
    let z2 = (f2 + n2) / (f2 - n2) - 2.0 * f2 * n2 / ((f2 - n2) * view);
    return clamp((z2 + 1.0) * 0.5, 0.0, 1.0);
}
