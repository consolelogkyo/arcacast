//! Orquestra captura + codecs + rede em sessões de transmissão e de espectador.
#![cfg(windows)]

pub mod host;
#[cfg(test)]
mod netsim;
pub mod viewer;

pub use host::{AudioSelection, HostConfig, HostPreviewSink, HostSession, EncoderMode, HostStats, VideoSettings};
pub use viewer::{VideoSink, ViewerSession, ViewerStats, WatchOptions};

use arca_codec::VideoCodec;
use arca_proto::Codec;

pub fn to_proto(c: VideoCodec) -> Codec {
    match c {
        VideoCodec::H264 => Codec::H264,
        VideoCodec::Hevc => Codec::Hevc,
        VideoCodec::Av1 => Codec::Av1,
    }
}
