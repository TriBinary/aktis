//! Reading one chunk out of a region file, including oversized chunks (M18 task 8).
//!
//! A chunk too big for a region file (over 255 sectors, about 1 MiB compressed) is saved by
//! the game in a file of its own, `c.<x>.<z>.mcc` next to the region, with chunk coordinates
//! in the name. The region keeps a one-sector stub whose compression byte has bit `0x80` set;
//! the low bits give the compression of the `.mcc` file, which holds only the compressed data.
//! fastanvil stops at such a stub with `UnknownCompression`; this module reads the file.

use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

/// Bit in a chunk's compression byte that says the data is in a `.mcc` file.
const EXTERNAL: u8 = 0x80;

/// Reads chunk `(cx, cz)` (world chunk coordinates) from `region`, the open region file in
/// `dir`. `Ok(None)` if the chunk isn't saved. Errors are short messages for the log.
pub(crate) fn read_chunk(
    region: &mut fastanvil::Region<File>,
    dir: &Path,
    cx: i32,
    cz: i32,
) -> Result<Option<Vec<u8>>, String> {
    let local = (cx.rem_euclid(32) as usize, cz.rem_euclid(32) as usize);
    match region.read_chunk(local.0, local.1) {
        Ok(bytes) => Ok(bytes),
        Err(fastanvil::Error::UnknownCompression(scheme)) if scheme & EXTERNAL != 0 => {
            read_external(dir, cx, cz, scheme & !EXTERNAL).map(Some)
        }
        Err(e) => Err(e.to_string()),
    }
}

/// Reads and decompresses `c.<cx>.<cz>.mcc` in `dir`.
fn read_external(dir: &Path, cx: i32, cz: i32, scheme: u8) -> Result<Vec<u8>, String> {
    let name = format!("c.{cx}.{cz}.mcc");
    let data = std::fs::read(dir.join(&name)).map_err(|e| format!("{name}: {e}"))?;
    decompress(&data, scheme).map_err(|e| format!("{name}: {e}"))
}

/// Decompresses chunk data by the region format's scheme number.
fn decompress(data: &[u8], scheme: u8) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    match scheme {
        1 => flate2::read::GzDecoder::new(data)
            .read_to_end(&mut out)
            .map_err(|e| e.to_string())?,
        2 => flate2::read::ZlibDecoder::new(data)
            .read_to_end(&mut out)
            .map_err(|e| e.to_string())?,
        3 => return Ok(data.to_vec()),
        4 => {
            let mut lz4 = fastanvil::Lz4DecoderWrapper::new(Vec::new());
            lz4.write_all(data).map_err(|e| e.to_string())?;
            return lz4.finish().map_err(|e| e.to_string());
        }
        other => return Err(format!("unknown compression {other}")),
    };
    Ok(out)
}

#[cfg(test)]
mod tests;
