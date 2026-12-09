//! Lazy Songbird audio bridge connecting `ytm-engine` streams and decoders to PCM output.

use std::io::{self, Read, Seek, SeekFrom};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use rodio::Source;
use songbird::input::{AudioStream, AudioStreamError, AuxMetadata, Compose, Input, RawAdapter};
use symphonia::core::io::MediaSource;
use ytm_engine::innertube::{self, Refused, Want};
use ytm_engine::model::{self, Track};
use ytm_engine::sponsorblock;
use ytm_engine::stream::{self, Media, Refresh, Shared};

const SPONSORBLOCK_INTRO_MAX_START_SECS: f64 = 1.0;
const SPONSORBLOCK_TIMEOUT: Duration = Duration::from_secs(3);

/// Resolved stream metadata returned by [`resolve_stream_full`].
struct ResolvedStream {
    media: Media,
    ua: String,
    size: u64,
    duration_ms: u64,
    loudness_db: Option<f32>,
    opus: bool,
    hls_starts: Vec<f64>,
    is_hls: bool,
}

/// Resolve an anonymous YouTube Music audio stream using the engine's fallback order:
/// `innertube::audio_stream(Want::Play)` -> `innertube::hls_audio` -> `innertube::ios_producer_audio_stream`.
///
/// Returns `(media, user_agent, byte_size, loudness_db, is_opus, is_hls)`.
pub async fn resolve_anonymous_stream(
    api: &ytm_engine::Api,
    video_id: &str,
) -> anyhow::Result<(Media, String, u64, Option<f32>, bool, bool)> {
    let resolved = resolve_stream_full(api, video_id).await?;
    Ok((
        resolved.media,
        resolved.ua,
        resolved.size,
        resolved.loudness_db,
        resolved.opus,
        resolved.is_hls,
    ))
}

async fn resolve_stream_full(
    api: &ytm_engine::Api,
    video_id: &str,
) -> anyhow::Result<ResolvedStream> {
    let visitor_data = api.visitor_data(false).await?;
    let http = api.http();

    let err_primary = match innertube::audio_stream(http, video_id, &visitor_data, Want::Play).await
    {
        Ok(stream) => {
            return Ok(ResolvedStream {
                media: Media::File(stream.url),
                ua: innertube::UA.to_owned(),
                size: stream.size,
                duration_ms: stream.duration_ms,
                loudness_db: stream.loudness_db,
                opus: stream.opus,
                hls_starts: Vec::new(),
                is_hls: false,
            });
        }
        Err(err) => {
            tracing::debug!("visionOS audio_stream failed for {video_id}: {err:#}");
            err
        }
    };

    let err_hls = match innertube::hls_audio(http, video_id, &visitor_data).await {
        Ok(hls) => {
            let (starts, urls): (Vec<f64>, Vec<String>) = hls.segments.into_iter().unzip();
            return Ok(ResolvedStream {
                media: Media::Segments(urls),
                ua: innertube::UA.to_owned(),
                size: 0,
                duration_ms: hls.duration_ms,
                loudness_db: hls.loudness_db,
                opus: false,
                hls_starts: starts,
                is_hls: true,
            });
        }
        Err(err) => {
            tracing::debug!("visionOS hls_audio failed for {video_id}: {err:#}");
            err
        }
    };

    let err_ios = match innertube::ios_producer_audio_stream(http, video_id, &visitor_data).await {
        Ok(stream) => {
            return Ok(ResolvedStream {
                media: Media::File(stream.url),
                ua: innertube::IOS_PRODUCER_UA.to_owned(),
                size: stream.size,
                duration_ms: stream.duration_ms,
                loudness_db: stream.loudness_db,
                opus: stream.opus,
                hls_starts: Vec::new(),
                is_hls: false,
            });
        }
        Err(err) => {
            tracing::debug!("iOS Producer fallback failed for {video_id}: {err:#}");
            err
        }
    };

    Err(format_resolution_error(
        video_id,
        &err_primary,
        &err_hls,
        &err_ios,
    ))
}

fn format_resolution_error(
    video_id: &str,
    primary: &anyhow::Error,
    hls: &anyhow::Error,
    ios: &anyhow::Error,
) -> anyhow::Error {
    if let Some(refused) = [primary, hls, ios]
        .into_iter()
        .find_map(|err| err.downcast_ref::<Refused>())
    {
        return anyhow::anyhow!(
            "track '{video_id}' cannot be played anonymously ({}: {}) — it may require YouTube Music Premium, sign-in, or age verification",
            refused.status,
            refused.reason
        );
    }

    anyhow::anyhow!(
        "failed to resolve anonymous stream for '{video_id}' (visionOS: {primary:#}; HLS: {hls:#}; iOS Producer: {ios:#})"
    )
}

/// Adapts any `rodio::Source<Item = f32> + Send` into a byte stream of little-endian
/// `f32` PCM samples suitable for [`songbird::input::RawAdapter`].
pub struct DecoderByteStream<S> {
    // Mutex makes DecoderByteStream: Sync even if S is only Send; `get_mut()` has zero lock cost.
    source: Mutex<S>,
    pending: [u8; 4],
    pending_offset: usize,
    pending_len: usize,
}

impl<S: Source<Item = f32> + Send> DecoderByteStream<S> {
    /// Wrap a `rodio::Source<Item = f32>` as a little-endian PCM byte stream.
    pub fn new(source: S) -> Self {
        Self {
            source: Mutex::new(source),
            pending: [0; 4],
            pending_offset: 0,
            pending_len: 0,
        }
    }
}

impl<S: Source<Item = f32> + Send> Read for DecoderByteStream<S> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }

        let mut written = 0;

        if self.pending_offset < self.pending_len {
            let n = (self.pending_len - self.pending_offset).min(out.len());
            out[..n].copy_from_slice(&self.pending[self.pending_offset..self.pending_offset + n]);
            self.pending_offset += n;
            written += n;
        }

        let source = self.source.get_mut().unwrap_or_else(|e| e.into_inner());
        while written < out.len() {
            let Some(sample) = source.next() else {
                break;
            };
            let bytes = sample.to_le_bytes();
            let remaining = out.len() - written;
            if remaining >= 4 {
                out[written..written + 4].copy_from_slice(&bytes);
                written += 4;
            } else {
                out[written..written + remaining].copy_from_slice(&bytes[..remaining]);
                self.pending = bytes;
                self.pending_offset = remaining;
                self.pending_len = 4;
                written += remaining;
                break;
            }
        }

        Ok(written)
    }
}

impl<S: Source<Item = f32> + Send> Seek for DecoderByteStream<S> {
    fn seek(&mut self, _pos: SeekFrom) -> io::Result<u64> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "DecoderByteStream is not seekable",
        ))
    }
}

impl<S: Source<Item = f32> + Send> MediaSource for DecoderByteStream<S> {
    fn is_seekable(&self) -> bool {
        false
    }

    fn byte_len(&self) -> Option<u64> {
        None
    }
}

/// Lazy Songbird [`Compose`] input backed by `ytm-engine` anonymous stream resolution and decoding.
#[derive(Clone)]
pub struct YtmCompose {
    api: Arc<ytm_engine::Api>,
    track: Track,
    start_at: Option<Duration>,
    sponsorblock_enabled: bool,
}

impl YtmCompose {
    /// Create a lazy Songbird source for `track`.
    pub fn new(
        api: Arc<ytm_engine::Api>,
        track: Track,
        start_at: Option<Duration>,
        sponsorblock_enabled: bool,
    ) -> Self {
        Self {
            api,
            track,
            start_at,
            sponsorblock_enabled,
        }
    }

    async fn resolve_sponsorblock_intro(&self, duration_ms: u64) -> Option<Duration> {
        if !self.sponsorblock_enabled || !self.track.has_video() {
            return None;
        }

        let stream_secs = if duration_ms > 0 {
            duration_ms as f64 / 1000.0
        } else {
            f64::from(self.track.duration.unwrap_or(0))
        };

        let segments = match tokio::time::timeout(
            SPONSORBLOCK_TIMEOUT,
            sponsorblock::segments(self.api.http(), &self.track.id),
        )
        .await
        {
            Ok(Ok(segs)) => segs,
            Ok(Err(err)) => {
                tracing::debug!("SponsorBlock lookup failed for {}: {err:#}", self.track.id);
                return None;
            }
            Err(_) => {
                tracing::debug!("SponsorBlock lookup timed out for {}", self.track.id);
                return None;
            }
        };

        segments
            .into_iter()
            .find(|seg| {
                seg.start <= SPONSORBLOCK_INTRO_MAX_START_SECS
                    && seg.end > seg.start
                    && (stream_secs <= 0.0 || seg.fits(stream_secs))
            })
            .map(|seg| Duration::from_secs_f64(seg.end))
    }
}

impl From<YtmCompose> for Input {
    fn from(val: YtmCompose) -> Self {
        Input::Lazy(Box::new(val))
    }
}

#[async_trait]
impl Compose for YtmCompose {
    fn create(&mut self) -> Result<AudioStream<Box<dyn MediaSource>>, AudioStreamError> {
        Err(AudioStreamError::Unsupported)
    }

    async fn create_async(
        &mut self,
    ) -> Result<AudioStream<Box<dyn MediaSource>>, AudioStreamError> {
        let resolved = resolve_stream_full(&self.api, &self.track.id)
            .await
            .map_err(|err| AudioStreamError::Fail(err.into()))?;

        let shared = build_shared(&resolved);
        let refresh = build_refresh(self.api.clone(), self.track.id.clone());

        tokio::spawn(stream::download(
            self.api.http().clone(),
            resolved.media,
            resolved.ua,
            shared.clone(),
            Some(refresh),
        ));

        let seek_to = match self.start_at {
            Some(pos) => Some(pos),
            None => self.resolve_sponsorblock_intro(resolved.duration_ms).await,
        };

        let decoder_shared = shared.clone();
        let (decoder, sample_rate, channels) =
            tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
                let mut dec = stream::decoder(decoder_shared, true)?;
                if let Some(pos) = seek_to
                    && !pos.is_zero()
                    && let Err(err) = dec.try_seek(pos)
                {
                    tracing::warn!("initial seek to {pos:?} failed: {err:?}");
                }
                let sr = dec.sample_rate().get();
                let ch = u32::from(dec.channels().get());
                Ok((dec, sr, ch))
            })
            .await
            .map_err(|err| AudioStreamError::Fail(Box::new(err)))?
            .map_err(|err| AudioStreamError::Fail(err.into()))?;

        let raw = RawAdapter::new(DecoderByteStream::new(decoder), sample_rate, channels);
        Ok(AudioStream {
            input: Box::new(raw),
        })
    }

    fn should_create_async(&self) -> bool {
        true
    }

    async fn aux_metadata(&mut self) -> Result<AuxMetadata, AudioStreamError> {
        let artist = self.track.artist_line();
        Ok(AuxMetadata {
            track: Some(self.track.title.clone()),
            artist: (!artist.is_empty()).then_some(artist),
            album: self.track.album.as_ref().map(|a| a.name.clone()),
            duration: self
                .track
                .duration
                .map(|secs| Duration::from_secs(u64::from(secs))),
            start_time: self.start_at,
            source_url: Some(format!(
                "https://music.youtube.com/watch?v={}",
                self.track.id
            )),
            title: Some(self.track.title.clone()),
            thumbnail: model::pick(&self.track.thumbs, 544).map(str::to_owned),
            ..Default::default()
        })
    }
}

fn build_shared(resolved: &ResolvedStream) -> Arc<Shared> {
    if resolved.is_hls {
        Shared::segmented(
            resolved.hls_starts.clone(),
            resolved.duration_ms,
            resolved.loudness_db,
            false,
        )
    } else {
        Shared::new(
            resolved.size,
            resolved.duration_ms,
            resolved.loudness_db,
            resolved.opus,
            false,
        )
    }
}

fn build_refresh(api: Arc<ytm_engine::Api>, video_id: String) -> Refresh {
    Arc::new(move || {
        let api = api.clone();
        let video_id = video_id.clone();
        Box::pin(async move {
            let (media, _, _, _, _, _) = resolve_anonymous_stream(&api, &video_id).await?;
            Ok(media)
        })
    })
}

#[cfg(test)]
mod tests {
    use std::num::NonZero;

    use songbird::input::codecs::{RawReader, get_codec_registry, get_probe};
    use songbird::input::{AudioStream, LiveInput};
    use ytm_engine::model::{Link, Thumb};

    use super::*;

    struct SyntheticSource {
        samples: std::vec::IntoIter<f32>,
        sample_rate: u32,
        channels: u16,
    }

    impl SyntheticSource {
        fn new(samples: Vec<f32>, sample_rate: u32, channels: u16) -> Self {
            Self {
                samples: samples.into_iter(),
                sample_rate,
                channels,
            }
        }
    }

    impl Iterator for SyntheticSource {
        type Item = f32;

        fn next(&mut self) -> Option<f32> {
            self.samples.next()
        }
    }

    impl Source for SyntheticSource {
        fn current_span_len(&self) -> Option<usize> {
            Some(self.samples.len())
        }

        fn channels(&self) -> rodio::ChannelCount {
            NonZero::new(self.channels).unwrap()
        }

        fn sample_rate(&self) -> rodio::SampleRate {
            NonZero::new(self.sample_rate).unwrap()
        }

        fn total_duration(&self) -> Option<Duration> {
            None
        }
    }

    #[test]
    fn decoder_byte_stream_handles_unaligned_reads_and_le_f32_bytes() {
        let samples = vec![0.0_f32, 0.5_f32, -0.5_f32, 1.0_f32];
        let mut stream = DecoderByteStream::new(SyntheticSource::new(samples.clone(), 44_100, 1));
        assert!(!stream.is_seekable());
        assert_eq!(stream.byte_len(), None);
        assert!(stream.seek(SeekFrom::Start(0)).is_err());

        // Read in odd chunk sizes (3, 5, 1, ...) to exercise partial-sample buffering.
        let mut collected = Vec::new();
        let mut chunk_sizes = [3usize, 5, 1, 2, 16].into_iter().cycle();
        loop {
            let mut buf = vec![0u8; chunk_sizes.next().unwrap()];
            let n = stream.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            collected.extend_from_slice(&buf[..n]);
        }

        let expected: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        assert_eq!(collected, expected);
    }

    #[test]
    fn raw_adapter_preserves_mono_44100_and_stereo_48000_headers_and_pcm() {
        for (sr, ch, samples) in [
            (44_100_u32, 1_u16, vec![0.25_f32; 882]),
            (48_000_u32, 2_u16, vec![-0.25_f32; 1920]),
        ] {
            let source = SyntheticSource::new(samples.clone(), sr, ch);
            let actual_sr = source.sample_rate().get();
            let actual_ch = u32::from(source.channels().get());
            let mut adapter = RawAdapter::new(DecoderByteStream::new(source), actual_sr, actual_ch);

            let mut all = Vec::new();
            adapter.read_to_end(&mut all).unwrap();

            assert_eq!(&all[..8], b"SbirdRaw");
            assert_eq!(u32::from_le_bytes(all[8..12].try_into().unwrap()), sr);
            assert_eq!(
                u32::from_le_bytes(all[12..16].try_into().unwrap()),
                u32::from(ch)
            );
            let expected_pcm: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
            assert_eq!(&all[16..], expected_pcm.as_slice());

            // Also verify Songbird's RawReader + Symphonia promotion parses the stream.
            let source2 = SyntheticSource::new(samples, sr, ch);
            let raw = RawAdapter::new(DecoderByteStream::new(source2), sr, u32::from(ch));
            let live = LiveInput::Raw(AudioStream {
                input: Box::new(raw),
            });
            let parsed = live
                .promote(get_codec_registry(), get_probe())
                .expect("RawAdapter stream should promote via Songbird RawReader");
            assert!(matches!(parsed, LiveInput::Parsed(_)));
            let _ = std::any::type_name::<RawReader>();
        }
    }

    #[tokio::test]
    async fn ytm_compose_aux_metadata_populates_track_fields() {
        let api = Arc::new(ytm_engine::Api::new(None));
        let track = Track {
            id: "dQw4w9WgXcQ".to_owned(),
            title: "Never Gonna Give You Up".to_owned(),
            artists: vec![Link {
                name: "Rick Astley".to_owned(),
                id: None,
            }],
            album: Some(Link {
                name: "Whenever You Need Somebody".to_owned(),
                id: None,
            }),
            duration: Some(213),
            thumbs: vec![
                Thumb {
                    url: "https://example.com/small.jpg".to_owned(),
                    width: 120,
                    height: 120,
                },
                Thumb {
                    url: "https://example.com/large.jpg".to_owned(),
                    width: 544,
                    height: 544,
                },
            ],
            ..Default::default()
        };

        let mut compose = YtmCompose::new(api, track, Some(Duration::from_secs(12)), true);
        assert!(compose.should_create_async());
        assert!(compose.create().is_err());

        let meta = compose.aux_metadata().await.unwrap();
        assert_eq!(meta.track.as_deref(), Some("Never Gonna Give You Up"));
        assert_eq!(meta.title.as_deref(), Some("Never Gonna Give You Up"));
        assert_eq!(meta.artist.as_deref(), Some("Rick Astley"));
        assert_eq!(meta.album.as_deref(), Some("Whenever You Need Somebody"));
        assert_eq!(meta.duration, Some(Duration::from_secs(213)));
        assert_eq!(meta.start_time, Some(Duration::from_secs(12)));
        assert_eq!(
            meta.thumbnail.as_deref(),
            Some("https://example.com/large.jpg")
        );
        assert_eq!(
            meta.source_url.as_deref(),
            Some("https://music.youtube.com/watch?v=dQw4w9WgXcQ")
        );
    }

    #[test]
    fn format_resolution_error_surfaces_refused_reason() {
        let err = format_resolution_error(
            "abc12345678",
            &anyhow::Error::new(Refused {
                status: "LOGIN_REQUIRED".to_owned(),
                reason: "Sign in to confirm your age".to_owned(),
            }),
            &anyhow::anyhow!("no HLS manifest"),
            &anyhow::anyhow!("no audio stream"),
        );
        let msg = err.to_string();
        assert!(msg.contains("LOGIN_REQUIRED"), "{msg}");
        assert!(msg.contains("Sign in to confirm your age"), "{msg}");
    }
}
