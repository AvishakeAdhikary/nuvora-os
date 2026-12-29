//! 16-bit sound, and WAV files around it.
use anyhow::{Result, bail};

pub fn mono(b: &[u8], channels: usize) -> Vec<f32> {
    let v: Vec<f32> = b.chunks_exact(2).map(|x| i16::from_le_bytes([x[0], x[1]]) as f32 / 32768.0).collect();
    if channels < 2 { v } else { v.chunks_exact(channels).map(|c| c.iter().sum::<f32>() / channels as f32).collect() }
}
pub fn bytes(pcm: &[f32]) -> Vec<u8> {
    pcm.iter().flat_map(|x| ((x.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()).collect()
}
pub fn wav(rate: u32, pcm: &[f32]) -> Vec<u8> {
    around(rate, &bytes(pcm))
}
/// A file with these 16-bit samples of one channel.
pub fn around(rate: u32, pcm: &[u8]) -> Vec<u8> {
    let mut o = start(rate, pcm.len() as u32);
    o.extend(pcm);
    o
}
/// The beginning of a file whose length is not known yet.
pub fn endless(rate: u32) -> Vec<u8> {
    start(rate, u32::MAX - 36)
}
fn start(rate: u32, len: u32) -> Vec<u8> {
    let mut o = b"RIFF".to_vec();
    o.extend((36 + len).to_le_bytes());
    o.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    o.extend(rate.to_le_bytes());
    o.extend((rate * 2).to_le_bytes());
    o.extend(b"\x02\0\x10\0data");
    o.extend(len.to_le_bytes());
    o
}
pub fn read_wav(b: &[u8]) -> Result<(u32, Vec<f32>)> {
    if b.len() < 44 || &b[..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        bail!("that is not a WAV file");
    }
    let int = |at: usize| u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
    let (mut at, mut rate, mut channels) = (12, 0, 1);
    while at + 8 <= b.len() {
        let (n, body) = (int(at + 4) as usize, at + 8);
        match &b[at..at + 4] {
            b"fmt " if n >= 16 && body + 16 <= b.len() => (rate, channels) = (int(body + 4), b[body + 2] as usize),
            b"data" => return Ok((rate, mono(&b[body..(body + n).min(b.len())], channels))),
            _ => {}
        }
        at = body + n + n % 2;
    }
    bail!("the WAV file holds no sound")
}
/// Where the sound of a WAV file begins that is still arriving: samples per second, channels and position.
pub fn head(b: &[u8]) -> Option<(u32, usize, usize)> {
    let int = |at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?));
    let (mut at, mut rate, mut channels) = (12, 0, 1);
    loop {
        let (n, body) = (int(at + 4)? as usize, at + 8);
        match b.get(at..at + 4)? {
            b"fmt " => (rate, channels) = (int(body + 4)?, *b.get(body + 2)? as usize),
            b"data" => return (rate > 0).then_some((rate, channels, body)),
            _ => {}
        }
        at = body.checked_add(n)?.checked_add(n % 2)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wav_files() {
        let (r, v) = read_wav(&wav(16000, &[0.0, 0.5, -0.5])).unwrap();
        assert_eq!((r, v.len()), (16000, 3));
        assert!((v[1] - 0.5).abs() < 0.001);
        assert!(read_wav(b"nope").is_err());
    }
    #[test]
    fn a_file_that_still_arrives() {
        let w = wav(22050, &[0.1; 50]);
        assert!(head(&w[..30]).is_none());
        assert_eq!(head(&w[..44]), Some((22050, 1, 44)));
        assert!(head(b"RIFF....WAVEjunk\xff\xff\xff\xff").is_none());
    }
}
