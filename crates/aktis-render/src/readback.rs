//! Reading rendered images and buffers back to the CPU (tests, PNG export, see
//! [`crate::export`], and the path tracer's denoiser features).

use crate::{GpuContext, RenderError};

/// Copies an `Rgba8*` texture (mip 0, layer 0) into tightly packed RGBA bytes, rows top to
/// bottom. Blocks until the GPU is done. The texture needs `COPY_SRC` usage.
pub fn read_rgba8(gpu: &GpuContext, texture: &wgpu::Texture) -> Result<Vec<u8>, RenderError> {
    let (width, height) = (texture.width(), texture.height());
    let row = 4 * width;
    let padded =
        row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("aktis readback"),
        size: u64::from(padded) * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("aktis readback"),
        });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit([encoder.finish()]);

    read_mapped(gpu, &buffer, |mapped| {
        let mut out = Vec::with_capacity((row * height) as usize);
        for y in 0..height as usize {
            let start = y * padded as usize;
            out.extend_from_slice(&mapped[start..start + row as usize]);
        }
        out
    })
}

/// Copies a whole buffer (for example an `f32` storage buffer) to the CPU as bytes. Blocks
/// until the GPU is done. The buffer needs `COPY_SRC` usage.
pub fn read_buffer(gpu: &GpuContext, source: &wgpu::Buffer) -> Result<Vec<u8>, RenderError> {
    let size = source.size();
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("aktis buffer readback"),
        size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("aktis buffer readback"),
        });
    encoder.copy_buffer_to_buffer(source, 0, &buffer, 0, size);
    gpu.queue.submit([encoder.finish()]);
    read_mapped(gpu, &buffer, |mapped| mapped.to_vec())
}

/// Maps `buffer` for reading, waits for the GPU, and hands the bytes to `f`.
fn read_mapped<T>(
    gpu: &GpuContext,
    buffer: &wgpu::Buffer,
    f: impl FnOnce(&[u8]) -> T,
) -> Result<T, RenderError> {
    let slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| RenderError::Gpu(e.to_string()))?;
    rx.recv()
        .map_err(|e| RenderError::Gpu(e.to_string()))?
        .map_err(|e| RenderError::Gpu(e.to_string()))?;

    let mapped = slice
        .get_mapped_range()
        .map_err(|e| RenderError::Gpu(e.to_string()))?;
    let out = f(&mapped);
    drop(mapped);
    buffer.unmap();
    Ok(out)
}
