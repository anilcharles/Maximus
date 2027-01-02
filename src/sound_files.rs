//! Reads sounds piece by piece, for those that play from the disk and for their pictures.
//!
//! Kira can do this by itself, but it waits forever for the end of a file that has less in it than
//! it says, such as an MP3 that was not downloaded completely. Here, silence follows.

use std::path::Path;

use kira::{
    Frame,
    sound::{FromFileError, streaming::Decoder},
};
use symphonia::core::{
    codecs::{CodecParameters, audio::AudioDecoder},
    errors::Error,
    formats::{FormatReader, SeekMode, SeekTo, TrackType, probe::Hint},
    io::MediaSourceStream,
    units::Timestamp,
};

use crate::packed;

/// How much silence comes at once.
const SILENCE: usize = 4096;

pub struct SoundFile {
    reader: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track: u32,
    rate: u32,
    frames: usize,
}

impl SoundFile {
    pub fn open(path: &Path) -> Result<Self, FromFileError> {
        let source = MediaSourceStream::new(Box::new(packed::open(path)?), Default::default());
        let probe = symphonia::default::get_probe();
        let usual = (Default::default(), Default::default());
        let reader = probe.probe(&Hint::default(), source, usual.0, usual.1)?;
        let track = reader.default_track(TrackType::Audio);
        let track = track.ok_or(FromFileError::NoDefaultTrack)?;
        let Some(CodecParameters::Audio(about)) = &track.codec_params else {
            return Err(FromFileError::NoDefaultTrack);
        };
        let codecs = symphonia::default::get_codecs();
        Ok(Self {
            decoder: codecs.make_audio_decoder(about, &Default::default())?,
            track: track.id,
            rate: about.sample_rate.ok_or(FromFileError::UnknownSampleRate)?,
            frames: track.num_frames.ok_or(FromFileError::UnknownDuration)? as usize,
            reader,
        })
    }

    /// The next piece, or nothing at the end.
    pub fn next(&mut self) -> Result<Option<Vec<Frame>>, FromFileError> {
        loop {
            let packet = match self.reader.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => return Ok(None),
                Err(Error::IoError(error)) if error.kind() == std::io::ErrorKind::UnexpectedEof => {
                    return Ok(None);
                }
                Err(error) => return Err(error.into()),
            };
            if packet.track_id != self.track {
                continue;
            }
            let buffer = self.decoder.decode(&packet)?;
            let sides = buffer.spec().channels().count();
            let mut samples: Vec<f32> = Vec::new();
            buffer.copy_to_vec_interleaved(&mut samples);
            let frames = match sides {
                1 => samples.into_iter().map(Frame::from_mono).collect(),
                2 => samples
                    .as_chunks()
                    .0
                    .iter()
                    .map(|[left, right]| Frame::new(*left, *right))
                    .collect(),
                _ => return Err(FromFileError::UnsupportedChannelConfiguration),
            };
            return Ok(Some(frames));
        }
    }
}

impl SoundFile {
    /// Frames in each second.
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// In seconds.
    pub fn length(&self) -> f32 {
        self.frames as f32 / self.rate as f32
    }
}

impl Decoder for SoundFile {
    type Error = FromFileError;

    fn sample_rate(&self) -> u32 {
        self.rate
    }

    fn num_frames(&self) -> usize {
        self.frames
    }

    fn decode(&mut self) -> Result<Vec<Frame>, FromFileError> {
        Ok(self.next()?.unwrap_or_else(|| vec![Frame::ZERO; SILENCE]))
    }

    fn seek(&mut self, index: usize) -> Result<usize, FromFileError> {
        let to = SeekTo::Timestamp {
            ts: Timestamp::new(index as i64),
            track_id: self.track,
        };
        let place = self.reader.seek(SeekMode::Accurate, to)?.actual_ts.get();
        Ok((place.max(0) as usize).min(self.frames))
    }
}
