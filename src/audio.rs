// SPDX-License-Identifier: AGPL-3.0-only
use std::{collections::VecDeque, fs::File, io::ErrorKind, path::Path};

use bytes::Bytes;
use symphonia::core::{
    codecs::CODEC_TYPE_MP3,
    errors::Error,
    formats::{FormatOptions, FormatReader, SeekMode, SeekTo},
    io::MediaSourceStream,
    meta::MetadataOptions,
    probe::Hint,
};
use tokio_util::sync::CancellationToken;

pub const UPLOAD_CAP: usize = 24_000_000;

pub struct Mp3Chunks {
    reader: Box<dyn FormatReader>,
    cap: usize,
    format: Option<u8>,
    pending: Option<Frame>,
    lead_in: VecDeque<Frame>,
    lead_in_data: usize,
}

struct Frame {
    bytes: Box<[u8]>,
    main_data_len: usize,
}

impl Mp3Chunks {
    pub fn open(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| format!("Cannot open MP3: {e}"))?;
        let mut hint = Hint::new();
        hint.with_extension("mp3");
        let reader = symphonia::default::get_probe()
            .format(
                &hint,
                MediaSourceStream::new(Box::new(file), Default::default()),
                &FormatOptions::default(),
                &MetadataOptions::default(),
            )
            .map_err(|_| "Cannot read an MP3 stream from this file.")?
            .format;
        let track = reader.default_track().ok_or("MP3 has no audio track.")?;
        if track.codec_params.codec != CODEC_TYPE_MP3 {
            return Err("The selected file is not MP3 audio.".into());
        }
        Ok(Self {
            reader,
            cap: UPLOAD_CAP,
            format: None,
            pending: None,
            lead_in: VecDeque::new(),
            lead_in_data: 0,
        })
    }

    pub fn count(&mut self, cancel: &CancellationToken) -> Result<usize, String> {
        let mut total = 0;
        while self.scan_chunk(None, cancel)? {
            total += 1;
        }
        if total > 0 {
            self.reader
                .seek(
                    SeekMode::Accurate,
                    SeekTo::TimeStamp {
                        ts: 0,
                        track_id: self.reader.tracks()[0].id,
                    },
                )
                .map_err(|_| "Cannot rewind the MP3 stream.")?;
            self.lead_in.clear();
            self.lead_in_data = 0;
        }
        Ok(total)
    }

    pub fn next_chunk(&mut self, cancel: &CancellationToken) -> Result<Option<Bytes>, String> {
        let mut output = Vec::new();
        if self.scan_chunk(Some(&mut output), cancel)? {
            Ok(Some(Bytes::from(output)))
        } else {
            Ok(None)
        }
    }

    fn scan_chunk(
        &mut self,
        mut output: Option<&mut Vec<u8>>,
        cancel: &CancellationToken,
    ) -> Result<bool, String> {
        let first = match self.pending.take() {
            Some(frame) => Some(frame),
            None => self.read_frame()?,
        };
        let Some(mut frame) = first else {
            return Ok(false);
        };

        let mut len = 0;
        for previous in &self.lead_in {
            len += previous.bytes.len();
            if let Some(output) = &mut output {
                output.extend_from_slice(&previous.bytes);
            }
        }
        if len + frame.bytes.len() > self.cap {
            return Err("An MP3 frame and its lead-in exceed the upload limit.".into());
        }

        loop {
            if cancel.is_cancelled() {
                return Err("Canceled".into());
            }
            len += frame.bytes.len();
            if let Some(output) = &mut output {
                output.extend_from_slice(&frame.bytes);
            }
            self.remember(frame);

            let Some(next) = self.read_frame()? else {
                return Ok(true);
            };
            if len + next.bytes.len() > self.cap {
                self.pending = Some(next);
                return Ok(true);
            }
            frame = next;
        }
    }

    fn read_frame(&mut self) -> Result<Option<Frame>, String> {
        // The demuxer returns complete frames and skips file-level metadata such as Xing.
        let packet = match self.reader.next_packet() {
            Ok(packet) => packet,
            Err(Error::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => return Ok(None),
            Err(_) => return Err("Error reading the MP3 stream.".into()),
        };
        let bytes = packet.data;
        let header = bytes.get(..4).ok_or("An MP3 frame could not be read.")?;
        if header[1] & 0x06 != 0x02 {
            return Err("The selected file is not MP3 audio.".into());
        }
        let mono = header[3] >> 6 == 3;
        let format = ((header[1] & 0x18) << 2) | (header[2] & 0x0c) | u8::from(mono);
        if *self.format.get_or_insert(format) != format {
            return Err("The MP3 changes sample rate or channel count mid-file.".into());
        }
        let mpeg1 = header[1] & 0x18 == 0x18;
        let side_info = match (mpeg1, mono) {
            (true, false) => 32,
            (true, true) | (false, false) => 17,
            (false, true) => 9,
        };
        let crc = if header[1] & 1 == 0 { 2 } else { 0 };
        let main_data_len = bytes
            .len()
            .checked_sub(4 + crc + side_info)
            .ok_or("An MP3 frame could not be read.")?;
        Ok(Some(Frame {
            bytes,
            main_data_len,
        }))
    }

    fn remember(&mut self, frame: Frame) {
        // Layer III frames can borrow main data from earlier frames. Keep enough whole
        // frames to rebuild this reservoir before the two decoder warm-up frames.
        let reservoir = if frame.bytes[1] & 0x18 == 0x18 {
            511
        } else {
            255
        };
        self.lead_in_data += frame.main_data_len;
        self.lead_in.push_back(frame);
        let warm_up: usize = self
            .lead_in
            .iter()
            .rev()
            .take(2)
            .map(|frame| frame.main_data_len)
            .sum();
        while self.lead_in.len() > 2 {
            let oldest = self.lead_in.front().unwrap().main_data_len;
            if self.lead_in_data - oldest - warm_up < reservoir {
                break;
            }
            self.lead_in.pop_front();
            self.lead_in_data -= oldest;
        }
    }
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
    use std::io::Cursor;

    use super::*;
    use symphonia::core::{audio::SampleBuffer, codecs::DecoderOptions};

    fn decoded_frames(bytes: &Bytes) -> Vec<(usize, Vec<i16>)> {
        let stream =
            MediaSourceStream::new(Box::new(Cursor::new(bytes.clone())), Default::default());
        let mut reader = symphonia::default::get_probe()
            .format(
                &Hint::new(),
                stream,
                &FormatOptions::default(),
                &MetadataOptions::default(),
            )
            .unwrap()
            .format;
        let mut decoder = symphonia::default::get_codecs()
            .make(
                &reader.default_track().unwrap().codec_params,
                &DecoderOptions::default(),
            )
            .unwrap();
        let mut frames = Vec::new();
        loop {
            let packet = match reader.next_packet() {
                Ok(packet) => packet,
                Err(Error::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => break,
                Err(error) => panic!("{error}"),
            };
            let pcm = decoder.decode(&packet).unwrap();
            let mut samples = SampleBuffer::<i16>::new(pcm.capacity() as u64, *pcm.spec());
            samples.copy_interleaved_ref(pcm);
            frames.push((packet.data.len(), samples.samples().to_vec()));
        }
        frames
    }

    #[test]
    fn compressed_chunks_preserve_original_frames_and_decode_independently() {
        let stereo = test_fixture();
        let mono = stereo.with_file_name("mono-tone.mp3");
        assert_preserved_frames(&stereo, 4_000);
        assert_preserved_frames(&mono, 5_500);
    }

    fn assert_preserved_frames(path: &Path, cap: usize) {
        let cancel = CancellationToken::new();
        let mut audio = Mp3Chunks::open(path).unwrap();
        assert_eq!(audio.count(&cancel).unwrap(), 1);
        let whole = audio.next_chunk(&cancel).unwrap().unwrap();
        let expected_frames = decoded_frames(&whole);
        assert!(expected_frames.len() > 50);
        assert!(audio.next_chunk(&cancel).unwrap().is_none());

        let mut audio = Mp3Chunks::open(path).unwrap();
        audio.cap = cap;
        let count = audio.count(&cancel).unwrap();
        assert!(count > 1);
        let mut source_end = 0;
        let mut frame_end = 0;
        for index in 0..count {
            let overlap_frames = audio.lead_in.len();
            let overlap_bytes: usize = audio.lead_in.iter().map(|frame| frame.bytes.len()).sum();
            let chunk = audio.next_chunk(&cancel).unwrap().unwrap();
            assert!(chunk.len() <= audio.cap);
            let frames = decoded_frames(&chunk);
            assert_eq!(
                frames.iter().map(|frame| frame.0).sum::<usize>(),
                chunk.len()
            );

            assert_eq!(overlap_frames > 0, index > 0);
            let source_start = source_end - overlap_bytes;
            source_end = source_start + chunk.len();
            assert_eq!(&chunk[..], &whole[source_start..source_end]);

            let new_frames = &frames[overlap_frames..];
            let start = frame_end;
            frame_end += new_frames.len();
            assert!(
                new_frames == &expected_frames[start..frame_end],
                "PCM differs in chunk {index}"
            );
        }
        assert_eq!(source_end, whole.len());
        assert_eq!(frame_end, expected_frames.len());
        assert!(audio.next_chunk(&cancel).unwrap().is_none());
    }

    #[test]
    #[ignore = "requires a generated 54 MB MP3; see tests/fixtures/README.md"]
    fn splits_large_mp3_into_three_uploads() {
        let path = std::env::var_os("LONG_MP3_FIXTURE").expect("set LONG_MP3_FIXTURE");
        let mut audio = Mp3Chunks::open(Path::new(&path)).unwrap();
        let cancel = CancellationToken::new();
        assert_eq!(audio.count(&cancel).unwrap(), 3);
        let mut total = 0;
        for _ in 0..3 {
            let chunk = audio.next_chunk(&cancel).unwrap().unwrap();
            assert!(chunk.len() <= UPLOAD_CAP);
            total += chunk.len();
        }
        assert!(audio.next_chunk(&cancel).unwrap().is_none());
        assert!((53_900_000..54_100_000).contains(&total));
    }
}
