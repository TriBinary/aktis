// Aktis camera-path overlay, drawn last in the preview pass (depth-tested, no depth write).
//
// Line: one vertex per frame of the path (location 0, position relative to the mesh origin),
// drawn as a 1-pixel line strip.
// Dots: one instance per position key (location 0 position, location 1 linear colour), six
// vertices each, expanded to a square of `overlay.viewport.z` pixels on screen.

struct Overlay {
    view_proj: mat4x4<f32>,
    // xy = target size in pixels, z = dot size in pixels.
    viewport: vec4<f32>,
    // Linear colour of the line.
    line_color: vec4<f32>,
}

@group(0) @binding(0) var<uniform> overlay: Overlay;

struct LineOut {
    @builtin(position) clip: vec4<f32>,
}

@vertex
fn vs_line(@location(0) pos: vec3<f32>) -> LineOut {
    var out: LineOut;
    out.clip = overlay.view_proj * vec4<f32>(pos, 1.0);
    return out;
}

@fragment
fn fs_line() -> @location(0) vec4<f32> {
    return vec4<f32>(overlay.line_color.rgb, 1.0);
}

struct DotOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec3<f32>,
}

@vertex
fn vs_dot(
    @builtin(vertex_index) vi: u32,
    @location(0) pos: vec3<f32>,
    @location(1) color: vec4<f32>,
) -> DotOut {
    // Two triangles: (-1,-1) (1,-1) (1,1) / (-1,-1) (1,1) (-1,1).
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
    );
    var out: DotOut;
    let clip = overlay.view_proj * vec4<f32>(pos, 1.0);
    // Half the dot size in NDC units (2 NDC units = the target size), scaled by w so the
    // offset survives the perspective divide.
    let half = overlay.viewport.z / overlay.viewport.xy;
    out.clip = vec4<f32>(clip.xy + corners[vi] * half * clip.w, clip.zw);
    out.color = color.rgb;
    return out;
}

@fragment
fn fs_dot(in: DotOut) -> @location(0) vec4<f32> {
    return vec4<f32>(in.color, 1.0);
}
