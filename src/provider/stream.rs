//! Stream facts supplied by the playback owner, independent of the catalog view.

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StreamInfo {
    pub codec: String,
    pub lossless: bool,
    pub bit_depth: Option<u32>,
    pub sample_rate_hz: Option<u32>,
    pub bitrate_kbps: Option<u32>,
    /// An average derived from total file bytes, including container overhead.
    pub estimated_bitrate: bool,
    pub quality_tier_kbps: Option<u32>,
    pub decoded_as: Option<String>,
    pub output: Option<String>,
    pub normalization: Option<Normalization>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Normalization {
    pub enabled: bool,
    pub mode: String,
    pub gain_db: Option<f32>,
}

impl StreamInfo {
    pub fn label(&self) -> String {
        let detail = if self.lossless {
            self.sample_rate_hz.map(|rate| match self.bit_depth {
                Some(bits) => format!("{bits}/{}", khz(rate)),
                None => khz(rate),
            })
        } else {
            self.bitrate_kbps
                .or(self.quality_tier_kbps)
                .map(|rate| {
                    if self.estimated_bitrate {
                        format!("~{rate}")
                    } else {
                        rate.to_string()
                    }
                })
                .or_else(|| self.sample_rate_hz.map(khz))
        };
        match detail {
            Some(detail) => format!("{} {detail}", self.codec),
            None => self.codec.clone(),
        }
    }

    fn soloist(stream: &crate::soloist::quality::Stream, normalize: bool) -> Self {
        Self {
            codec: stream.codec_name(),
            lossless: stream.lossless(),
            bit_depth: stream.bit_depth().map(u32::from),
            sample_rate_hz: (stream.sample_rate > 0).then_some(stream.sample_rate),
            bitrate_kbps: (stream.average_bitrate > 0).then(|| stream.kbps()),
            estimated_bitrate: false,
            quality_tier_kbps: (stream.bitrate > 0).then_some(stream.bitrate / 1000),
            decoded_as: (!stream.sample_format.is_empty()).then(|| stream.sample_format.clone()),
            output: (!stream.output.is_empty()).then(|| stream.output.clone()),
            normalization: Some(Normalization {
                enabled: normalize,
                mode: stream.normalization.clone(),
                gain_db: stream.gain_db,
            }),
        }
    }
}

pub fn khz(hz: u32) -> String {
    let text = format!("{:.1}", f64::from(hz) / 1000.0);
    text.strip_suffix(".0").unwrap_or(&text).to_owned()
}

impl crate::app::App {
    /// Never use a provider's last stream report for another playback owner or
    /// song. A provider that has not opened the current audio exposes no badge.
    pub fn playback_stream(&self, now: &crate::app::NowPlaying) -> Option<StreamInfo> {
        if self.playback_stamp().as_ref() != Some(&now.stamp) {
            return None;
        }
        match &now.stamp {
            super::ProviderStamp::Spotify => {
                let stream = self.soloist_stream(&now.uri)?;
                Some(StreamInfo::soloist(stream, self.settings.soloist_normalize))
            }
            super::ProviderStamp::Jellyfin { .. } => {
                self.jellyfin_player.stream_for(&now.stamp, &now.uri)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn soloist_reports_keep_their_labels_and_tooltip_facts() {
        for (codec, bitrate, average_bitrate, expected) in [
            ("vorbis", 160_000, 0, "Vorbis 160"),
            ("opus", 320_000, 256_000, "Opus 256"),
            ("flac", 1_400_000, 1_655_066, "FLAC 24/44.1"),
        ] {
            let report = crate::soloist::quality::Stream {
                codec: codec.into(),
                bitrate,
                average_bitrate,
                sample_rate: 44_100,
                sample_format: "32-bit-float-pcm".into(),
                output: "44100 Hz".into(),
                normalization: "album".into(),
                gain_db: Some(-4.7),
                ..Default::default()
            };
            let stream = StreamInfo::soloist(&report, true);
            assert_eq!(stream.label(), expected);
            assert_eq!(stream.label(), report.label());
            assert_eq!(stream.bitrate_kbps.is_some(), average_bitrate > 0);
            assert_eq!(stream.quality_tier_kbps, Some(bitrate / 1000));
            assert_eq!(stream.normalization.as_ref().unwrap().gain_db, Some(-4.7));
            assert_eq!(stream.decoded_as.as_deref(), Some("32-bit-float-pcm"));
        }
    }

    #[test]
    fn missing_details_never_become_zeroes_or_invented_depths() {
        let mut info = StreamInfo {
            codec: "FLAC".into(),
            lossless: true,
            ..Default::default()
        };
        assert_eq!(info.label(), "FLAC");
        info.sample_rate_hz = Some(96_000);
        assert_eq!(info.label(), "FLAC 96");
        info.bit_depth = Some(24);
        assert_eq!(info.label(), "FLAC 24/96");
        info.codec = "MP3".into();
        info.lossless = false;
        info.bitrate_kbps = Some(145);
        info.estimated_bitrate = true;
        assert_eq!(info.label(), "MP3 ~145");
    }
}
