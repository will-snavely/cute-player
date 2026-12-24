//! How long a video file is, from its container: the engine times video cues
//! by the picture, which may have no sound to measure.
//!
//! Reads ISO base media files (MP4, MOV, M4V): the movie header (`mvhd`) in
//! the `moov` box, wherever it is in the file. Other containers aren't read
//! yet; for them the sound's length stands in.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Seconds, if the file is an MP4/MOV that says how long it is. Errors only
/// for files that look like MP4/MOV but can't be read.
pub fn container_length(path: &Path) -> Result<Option<f64>, String> {
    let shown = path.display();
    let mut file = File::open(path).map_err(|e| format!("can't open {shown}: {e}"))?;
    let size = file
        .metadata()
        .map_err(|e| format!("can't read {shown}: {e}"))?
        .len();
    let bad = |e: std::io::Error| format!("can't read {shown}: {e}");
    let mut at = 0u64;
    let mut first = true;
    while at + 8 <= size {
        let Some((kind, body, end)) = read_box_header(&mut file, at, size).map_err(bad)? else {
            break;
        };
        if first {
            first = false;
            // An ISO file starts with ftyp (or, in old QuickTime files, moov/mdat/wide/free).
            if !matches!(
                &kind,
                b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free" | b"skip"
            ) {
                return Ok(None);
            }
        }
        if &kind == b"moov" {
            return movie_length(&mut file, body, end)
                .map_err(bad)?
                .map(Some)
                .ok_or_else(|| format!("{shown}: no movie header (mvhd)"));
        }
        at = end;
    }
    if first {
        Ok(None)
    } else {
        Err(format!(
            "{shown}: no movie box (moov); is the file complete?"
        ))
    }
}

/// A box at `at`: its type, where its body starts, and where it ends.
fn read_box_header(
    file: &mut File,
    at: u64,
    limit: u64,
) -> std::io::Result<Option<([u8; 4], u64, u64)>> {
    file.seek(SeekFrom::Start(at))?;
    let mut head = [0u8; 8];
    file.read_exact(&mut head)?;
    let size32 = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as u64;
    let kind = [head[4], head[5], head[6], head[7]];
    let (size, body) = match size32 {
        0 => (limit - at, at + 8),
        1 => {
            let mut large = [0u8; 8];
            file.read_exact(&mut large)?;
            (u64::from_be_bytes(large), at + 16)
        }
        n => (n, at + 8),
    };
    if size < body - at || at + size > limit {
        return Ok(None);
    }
    Ok(Some((kind, body, at + size)))
}

fn movie_length(file: &mut File, mut at: u64, end: u64) -> std::io::Result<Option<f64>> {
    while at + 8 <= end {
        let Some((kind, body, next)) = read_box_header(file, at, end)? else {
            return Ok(None);
        };
        if &kind == b"mvhd" {
            file.seek(SeekFrom::Start(body))?;
            let mut version = [0u8; 4];
            file.read_exact(&mut version)?;
            let (timescale, duration) = if version[0] == 1 {
                let mut b = [0u8; 28];
                file.read_exact(&mut b)?;
                (
                    u32::from_be_bytes(b[16..20].try_into().expect("4 bytes")) as u64,
                    u64::from_be_bytes(b[20..28].try_into().expect("8 bytes")),
                )
            } else {
                let mut b = [0u8; 16];
                file.read_exact(&mut b)?;
                (
                    u32::from_be_bytes(b[8..12].try_into().expect("4 bytes")) as u64,
                    u32::from_be_bytes(b[12..16].try_into().expect("4 bytes")) as u64,
                )
            };
            // Fragmented files may leave the length out (0 or all ones).
            if timescale == 0
                || duration == 0
                || duration == u32::MAX as u64
                || duration == u64::MAX
            {
                return Ok(None);
            }
            return Ok(Some(duration as f64 / timescale as f64));
        }
        at = next;
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        out
    }

    fn mvhd_v0(timescale: u32, duration: u32) -> Vec<u8> {
        let mut body = vec![0u8; 4 + 8];
        body.extend_from_slice(&timescale.to_be_bytes());
        body.extend_from_slice(&duration.to_be_bytes());
        body.extend_from_slice(&[0u8; 80]);
        boxed(b"mvhd", &body)
    }

    fn write(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("cute-probe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn reads_the_movie_header_wherever_moov_is() {
        let ftyp = boxed(b"ftyp", b"isom\0\0\0\0isom");
        let moov = boxed(
            b"moov",
            &[boxed(b"udta", &[1, 2, 3]), mvhd_v0(600, 1500)].concat(),
        );
        let mdat = boxed(b"mdat", &[0u8; 100]);
        let front = write(
            "front.mp4",
            &[ftyp.clone(), moov.clone(), mdat.clone()].concat(),
        );
        let back = write("back.mp4", &[ftyp, mdat, moov].concat());
        assert_eq!(container_length(&front).unwrap(), Some(2.5));
        assert_eq!(container_length(&back).unwrap(), Some(2.5));
    }

    #[test]
    fn version_1_headers_and_other_files() {
        let mut body = vec![1u8, 0, 0, 0];
        body.extend_from_slice(&[0u8; 16]);
        body.extend_from_slice(&1000u32.to_be_bytes());
        body.extend_from_slice(&4500u64.to_be_bytes());
        let file = [
            boxed(b"ftyp", b"qt  "),
            boxed(b"moov", &boxed(b"mvhd", &body)),
        ]
        .concat();
        assert_eq!(
            container_length(&write("v1.mov", &file)).unwrap(),
            Some(4.5)
        );
        assert_eq!(
            container_length(&write("a.wav", b"RIFF....WAVEfmt ")).unwrap(),
            None
        );
        let cut = [boxed(b"ftyp", b"isom"), boxed(b"mdat", &[0; 10])].concat();
        assert!(container_length(&write("cut.mp4", &cut)).is_err());
    }
}
