//! Plays M4A/AAC files (like Apple's preview clips) by decoding them with
//! symphonia straight from the file. rodio's own decoder can't find the
//! audio in these files because it doesn't tell symphonia the file's length.

use std::fs::File;
use std::path::Path;
use std::time::Duration;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{Decoder, DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error;
use symphonia::core::formats::{FormatOptions, FormatReader};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

pub struct M4aSource {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    track_id: u32,
    buf: Vec<f32>,
    pos: usize,
    channels: u16,
    rate: u32,
}

impl M4aSource {
    pub fn open(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| e.to_string())?;
        let mss = MediaSourceStream::new(Box::new(file), Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }
        let probed = symphonia::default::get_probe()
            .format(&hint, mss, &FormatOptions::default(), &MetadataOptions::default())
            .map_err(|e| e.to_string())?;
        let format = probed.format;
        let track = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .ok_or("no audio in this file")?;
        let decoder = symphonia::default::get_codecs()
            .make(&track.codec_params, &DecoderOptions::default())
            .map_err(|e| e.to_string())?;
        let mut s = M4aSource {
            track_id: track.id,
            rate: track.codec_params.sample_rate.unwrap_or(44_100),
            channels: track.codec_params.channels.map(|c| c.count() as u16).unwrap_or(2),
            format,
            decoder,
            buf: Vec::new(),
            pos: 0,
        };
        if !s.refill() {
            return Err("no audio could be decoded".into());
        }
        Ok(s)
    }

    fn refill(&mut self) -> bool {
        loop {
            let packet = match self.format.next_packet() {
                Ok(p) => p,
                Err(_) => return false,
            };
            if packet.track_id() != self.track_id {
                continue;
            }
            match self.decoder.decode(&packet) {
                Ok(audio) => {
                    let spec = *audio.spec();
                    let mut sb = SampleBuffer::<f32>::new(audio.capacity() as u64, spec);
                    sb.copy_interleaved_ref(audio);
                    if sb.samples().is_empty() {
                        continue;
                    }
                    self.buf.clear();
                    self.buf.extend_from_slice(sb.samples());
                    self.pos = 0;
                    self.channels = spec.channels.count() as u16;
                    self.rate = spec.rate;
                    return true;
                }
                Err(Error::DecodeError(_)) => continue,
                Err(_) => return false,
            }
        }
    }
}

impl Iterator for M4aSource {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        if self.pos >= self.buf.len() && !self.refill() {
            return None;
        }
        let v = self.buf[self.pos];
        self.pos += 1;
        Some(v)
    }
}

#[cfg(test)]
mod tests {
    /// Set SPOT_TEST_M4A to a preview file to run: decodes it fully.
    #[test]
    fn decodes_preview() {
        let Ok(p) = std::env::var("SPOT_TEST_M4A") else { return };
        let src = super::M4aSource::open(std::path::Path::new(&p)).expect("open");
        let (ch, rate) = (src.channels, src.rate);
        let n = src.count();
        let secs = n as f32 / ch as f32 / rate as f32;
        println!("decoded {} samples, {} ch, {} Hz, {:.1} s", n, ch, rate, secs);
        assert!(secs > 5.0);
    }
}

impl rodio::Source for M4aSource {
    fn current_frame_len(&self) -> Option<usize> {
        Some(self.buf.len() - self.pos)
    }
    fn channels(&self) -> u16 {
        self.channels
    }
    fn sample_rate(&self) -> u32 {
        self.rate
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}
