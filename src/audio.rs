// SPDX-License-Identifier: AGPL-3.0-only
use std::{fs::File, io::ErrorKind, path::Path};

use bytes::Bytes;
use symphonia::core::{
    audio::SampleBuffer,
    codecs::{CODEC_TYPE_MP3, Decoder, DecoderOptions},
    errors::Error,
    formats::{FormatOptions, FormatReader},
    io::MediaSourceStream,
    meta::MetadataOptions,
    probe::Hint,
};
use tokio_util::sync::CancellationToken;

pub const UPLOAD_CAP: usize = 24_000_000;
const WAV_HEADER: usize = 44;
// The transcription model can return an empty result for two-minute chunks.
// Keep chunks shorter while preserving every decoded sample in order.
const TARGET_SECONDS: usize = 90;

pub struct Mp3Chunks {
    reader: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    track_id: u32,
    rate: u32,
    channels: usize,
    target_frames: usize,
    pcm: Vec<i16>,
    eof: bool,
}

impl Mp3Chunks {
    pub fn open(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| format!("Cannot open MP3: {e}"))?;
        let stream = MediaSourceStream::new(Box::new(file), Default::default());
        let mut hint = Hint::new();
        hint.with_extension("mp3");
        let reader = symphonia::default::get_probe()
            .format(
                &hint,
                stream,
                // Keep decoded frames rather than trimming against potentially estimated
                // duration metadata. This can retain a little encoder padding at file ends.
                &FormatOptions::default(),
                &MetadataOptions::default(),
            )
            .map_err(|_| "Cannot read an MP3 stream from this file.")?
            .format;
        let track = reader.default_track().ok_or("MP3 has no audio track.")?;
        let params = &track.codec_params;
        if params.codec != CODEC_TYPE_MP3 {
            return Err("The selected file is not MP3 audio.".into());
        }
        let rate = params.sample_rate.ok_or("MP3 has no sample rate.")?;
        let channels = params
            .channels
            .ok_or("MP3 has no channel metadata.")?
            .count();
        if !matches!(channels, 1 | 2) || !(8_000..=48_000).contains(&rate) {
            return Err("Unexpected MP3 channel count or sample rate.".into());
        }
        let track_id = track.id;
        let decoder = symphonia::default::get_codecs()
            .make(params, &DecoderOptions::default())
            .map_err(|_| "Cannot initialize the MP3 decoder.")?;
        Ok(Self {
            reader,
            decoder,
            track_id,
            rate,
            channels,
            target_frames: target_frames(rate, channels),
            pcm: Vec::new(),
            eof: false,
        })
    }

    pub fn next_chunk(&mut self, cancel: &CancellationToken) -> Result<Option<Bytes>, String> {
        let target = self.target_frames * self.channels;
        let mut converted = None;
        while self.pcm.len() <= target && !self.eof {
            if cancel.is_cancelled() {
                return Ok(None);
            }
            let packet = match self.reader.next_packet() {
                Ok(packet) => packet,
                Err(Error::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => {
                    self.eof = true;
                    break;
                }
                Err(_) => return Err("Error reading the MP3 stream.".into()),
            };
            if packet.track_id() != self.track_id {
                continue;
            }
            let decoded = self
                .decoder
                .decode(&packet)
                .map_err(|_| "An MP3 frame could not be decoded.")?;
            let spec = *decoded.spec();
            if spec.rate != self.rate || spec.channels.count() != self.channels {
                return Err("The MP3 changes sample rate or channel count mid-file.".into());
            }
            let buffer = converted
                .get_or_insert_with(|| SampleBuffer::<i16>::new(decoded.capacity() as u64, spec));
            if buffer.capacity() < decoded.capacity() * self.channels {
                *buffer = SampleBuffer::new(decoded.capacity() as u64, spec);
            }
            buffer.copy_interleaved_ref(decoded);
            self.pcm.extend_from_slice(buffer.samples());
        }
        if self.pcm.is_empty() || cancel.is_cancelled() {
            return Ok(None);
        }
        let cut = if self.pcm.len() <= target {
            self.pcm.len()
        } else {
            quiet_cut(&self.pcm[..target], self.rate, self.channels)
        };
        let wav = encode_wav(&self.pcm[..cut], self.rate, self.channels);
        let remaining = self.pcm.split_off(cut);
        self.pcm = remaining;
        Ok(Some(wav))
    }
}

fn target_frames(rate: u32, channels: usize) -> usize {
    (rate as usize * TARGET_SECONDS).min((UPLOAD_CAP - WAV_HEADER) / (channels * 2))
}

// Search backward for the latest quiet 100 ms window within the last 8 s.
// Fall back to the exact size boundary; neighboring chunks neither overlap nor skip samples.
fn quiet_cut(samples: &[i16], rate: u32, channels: usize) -> usize {
    let window = rate as usize / 10 * channels;
    for i in 0..80 {
        let end = samples.len().saturating_sub(i * window);
        let Some(start) = end.checked_sub(window) else {
            break;
        };
        let energy: u64 = samples[start..end]
            .iter()
            .map(|&s| (i64::from(s).pow(2)) as u64)
            .sum();
        if energy <= 350 * 350 * window as u64 {
            return end - (window / channels / 2) * channels;
        }
    }
    samples.len()
}

fn encode_wav(samples: &[i16], rate: u32, channels: usize) -> Bytes {
    let data_len = (samples.len() * 2) as u32;
    let align = (channels * 2) as u16;
    let mut wav = Vec::with_capacity(WAV_HEADER + data_len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16_u32.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&(channels as u16).to_le_bytes());
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * u32::from(align)).to_le_bytes());
    wav.extend_from_slice(&align.to_le_bytes());
    wav.extend_from_slice(&16_u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        wav.extend_from_slice(&sample.to_le_bytes());
    }
    debug_assert!(wav.len() <= UPLOAD_CAP);
    Bytes::from(wav)
}

#[cfg(test)]
pub(crate) fn test_fixture() -> std::path::PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let local = manifest.join("tests/fixtures/stereo-tone.mp3");
    if local.is_file() {
        local
    } else {
        manifest.join("../tests/fixtures/stereo-tone.mp3")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn largest_supported_stereo_chunks_fit() {
        let pcm = vec![16384; target_frames(48_000, 2) * 2];
        let wav = encode_wav(&pcm, 48_000, 2);
        assert_eq!(target_frames(48_000, 2), 48_000 * 90);
        assert_eq!(wav.len(), WAV_HEADER + 48_000 * 90 * 2 * 2);
        assert!(wav.len() < UPLOAD_CAP);
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(&wav[40..44], &((48_000_u32 * 90 * 2 * 2).to_le_bytes()));
    }

    #[test]
    fn chooses_quiet_boundary_and_falls_back_when_loud() {
        let mut samples = vec![3_000; 80_000];
        assert_eq!(quiet_cut(&samples, 8_000, 1), 80_000);
        samples[72_000..72_800].fill(0);
        assert_eq!(quiet_cut(&samples, 8_000, 1), 72_400);
    }

    #[test]
    fn chunking_fixture_preserves_all_decoded_pcm_in_order() {
        let path = test_fixture();
        let cancel = CancellationToken::new();
        let mut whole = Mp3Chunks::open(&path).unwrap();
        let expected = whole.next_chunk(&cancel).unwrap().unwrap();
        assert!(whole.next_chunk(&cancel).unwrap().is_none());
        assert_eq!(u16::from_le_bytes(expected[22..24].try_into().unwrap()), 2);
        assert!(expected.len() > WAV_HEADER);

        let mut split = Mp3Chunks::open(&path).unwrap();
        split.target_frames = split.rate as usize / 2;
        let mut actual = Vec::new();
        let mut count = 0;
        while let Some(wav) = split.next_chunk(&cancel).unwrap() {
            assert!(wav.len() <= UPLOAD_CAP);
            actual.extend_from_slice(&wav[WAV_HEADER..]);
            count += 1;
        }
        assert!(count > 1);
        assert_eq!(actual, expected[WAV_HEADER..]);
    }

    #[test]
    #[ignore = "requires a generated two-hour MP3; see tests/fixtures/README.md"]
    fn chunks_two_hour_mp3_without_an_api() {
        let path = std::env::var_os("LONG_MP3_FIXTURE").expect("set LONG_MP3_FIXTURE");
        let mut audio = Mp3Chunks::open(Path::new(&path)).unwrap();
        let cancel = CancellationToken::new();
        let mut frames = 0;
        let mut chunks = 0;
        while let Some(wav) = audio.next_chunk(&cancel).unwrap() {
            assert!(wav.len() <= UPLOAD_CAP);
            let data_bytes = wav.len() - WAV_HEADER;
            assert_eq!(data_bytes % (audio.channels * 2), 0);
            frames += data_bytes / (audio.channels * 2);
            chunks += 1;
        }
        assert!((80..=90).contains(&chunks), "actual chunks: {chunks}");
        let seconds = frames as f64 / f64::from(audio.rate);
        assert!(
            (7199.9..=7200.5).contains(&seconds),
            "actual seconds: {seconds}"
        );
        eprintln!("{chunks} upload-sized WAV chunks, {seconds:.3} seconds decoded");
    }
}
