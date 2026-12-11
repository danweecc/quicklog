//! Minimal WAV reading and writing (PCM 8/16/24/32-bit and float), mixed to mono.

pub fn read(bytes: &[u8]) -> Result<(u32, Vec<f32>), String> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("not a WAV file".into());
    }
    let u16_at = |i: usize| u16::from_le_bytes([bytes[i], bytes[i + 1]]);
    let u32_at = |i: usize| u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
    let mut i = 12;
    let mut fmt: Option<(u16, u16, u32, u16)> = None;
    while i + 8 <= bytes.len() {
        let id = &bytes[i..i + 4];
        let len = u32_at(i + 4) as usize;
        let body = i + 8;
        if id == b"fmt " && body + 16 <= bytes.len() {
            let mut tag = u16_at(body);
            if tag == 0xFFFE && body + 26 <= bytes.len() {
                tag = u16_at(body + 24); // WAVE_FORMAT_EXTENSIBLE: sub-format
            }
            fmt = Some((tag, u16_at(body + 2), u32_at(body + 4), u16_at(body + 14)));
        } else if id == b"data" {
            let (tag, ch, rate, bits) = fmt.ok_or("no format chunk before the data")?;
            let data = &bytes[body..(body + len).min(bytes.len())];
            let bps = (bits as usize).div_ceil(8);
            let frame = bps * ch as usize;
            if frame == 0 {
                return Err("bad format".into());
            }
            let sample = |c: &[u8]| -> f32 {
                match (tag, bits) {
                    (3, 32) => f32::from_le_bytes([c[0], c[1], c[2], c[3]]),
                    (1, 8) => (c[0] as f32 - 128.0) / 128.0,
                    (1, 16) => i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0,
                    (1, 24) => (i32::from_le_bytes([0, c[0], c[1], c[2]]) >> 8) as f32 / 8388608.0,
                    (1, 32) => i32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f32 / 2147483648.0,
                    _ => 0.0,
                }
            };
            if !matches!((tag, bits), (3, 32) | (1, 8 | 16 | 24 | 32)) {
                return Err(format!("unsupported WAV format {tag}/{bits} bit"));
            }
            let out = data
                .chunks_exact(frame)
                .map(|f| f.chunks_exact(bps).map(sample).sum::<f32>() / ch as f32)
                .collect();
            return Ok((rate, out));
        }
        i = body + len + (len & 1);
    }
    Err("no audio in the WAV file".into())
}

/// 16-bit mono.
pub fn write(rate: u32, samples: &[f32]) -> Vec<u8> {
    let n = samples.len() as u32 * 2;
    let mut v = Vec::with_capacity(44 + n as usize);
    v.extend(b"RIFF");
    v.extend((36 + n).to_le_bytes());
    v.extend(b"WAVEfmt ");
    v.extend(16u32.to_le_bytes());
    v.extend(1u16.to_le_bytes());
    v.extend(1u16.to_le_bytes());
    v.extend(rate.to_le_bytes());
    v.extend((rate * 2).to_le_bytes());
    v.extend(2u16.to_le_bytes());
    v.extend(16u16.to_le_bytes());
    v.extend(b"data");
    v.extend(n.to_le_bytes());
    for s in samples {
        v.extend(((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    v
}

#[cfg(test)]
mod tests {
    #[test]
    fn round_trip() {
        let x: Vec<f32> = (0..100).map(|i| (i as f32 / 10.0).sin() * 0.5).collect();
        let (rate, y) = super::read(&super::write(12000, &x)).unwrap();
        assert_eq!(rate, 12000);
        assert!(x.iter().zip(&y).all(|(a, b)| (a - b).abs() < 1e-4));
    }
}
