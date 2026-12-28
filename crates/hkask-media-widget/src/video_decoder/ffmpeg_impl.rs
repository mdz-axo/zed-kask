//! FFmpeg-backed video and audio decoding implementation.

use super::{
    AUDIO_LEAD, AudioReading, DecodeOutcome, DecodedFrame, PlaybackAuthorization, PlaybackPermit,
    PlaybackWork, RateChange, charge_inner, media_elapsed,
};

#[allow(unsafe_code)]
mod ffmpeg_interrupt;
pub(super) use ffmpeg_interrupt::CancelableInput;

fn stream_origin_ms(start_time: i64, time_base: ffmpeg::Rational) -> Option<i64> {
    (start_time != ffmpeg::ffi::AV_NOPTS_VALUE).then(|| start_time.rescale(time_base, (1, 1000)))
}

fn common_origin_ms(video: Option<i64>, audio: Option<Option<i64>>) -> i64 {
    match (video, audio) {
        (Some(video), Some(Some(audio))) => video.min(audio),
        (Some(video), None) => video,
        _ => 0,
    }
}

fn normalized_frame_ms(source_ms: i64, origin_ms: i64) -> Option<u64> {
    u64::try_from(source_ms.saturating_sub(origin_ms)).ok()
}

pub(super) fn stable_cursor_sample(
    mut read_len: impl FnMut() -> usize,
    mut read_position: impl FnMut() -> Duration,
) -> Option<(usize, Duration)> {
    for _ in 0..3 {
        let before = read_len();
        let position = read_position();
        let after = read_len();
        if before == after {
            return Some((after, position));
        }
    }
    None
}

fn seek_timestamp_us(target: Duration, origin_ms: i64) -> i64 {
    let target_us = i128::try_from(target.as_micros()).unwrap_or(i128::MAX);
    let timestamp = i128::from(origin_ms)
        .saturating_mul(1_000)
        .saturating_add(target_us);
    i64::try_from(timestamp).unwrap_or_else(|_| if timestamp < 0 { i64::MIN } else { i64::MAX })
}

pub(super) fn validated_frame_bytes(width: u32, height: u32) -> anyhow::Result<usize> {
    if width == 0 || height == 0 {
        return Err(anyhow::anyhow!(
            "video frame has zero dimension: {width}x{height}"
        ));
    }
    let max_dimension = hkask_media::media_limits::MAX_VIDEO_FRAME_DIMENSION;
    if width > max_dimension || height > max_dimension {
        return Err(anyhow::anyhow!(
            "video frame dimension {width}x{height} exceeds limit {max_dimension}"
        ));
    }
    let bytes = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| anyhow::anyhow!("video frame size overflows: {width}x{height}"))?;
    usize::try_from(bytes)
        .map_err(|_| anyhow::anyhow!("video frame size does not fit in memory: {bytes} bytes"))
}
use std::path::Path;
use std::time::{Duration, Instant};

use ffmpeg::Rescale;
use ffmpeg_next as ffmpeg;

/// The audio output format every stream is resampled to: packed f32,
/// stereo, 48 kHz — a fixed format keeps the rodio `SamplesBuffer`
/// construction trivial.
const AUDIO_RATE: u32 = 48_000;

/// Samples buffered before one rodio append: 100ms of stereo f32. See
/// `AudioPipeline::pending_samples` for why appends are chunked. The
/// chunk size must exceed the 4ms worker and 8ms foreground poll gaps:
/// the pending buffer only flushes during pump calls, so a smaller chunk
/// starves the output between ticks (audible stutter; measurable
/// starvation in the streaming e2e test).
const APPEND_CHUNK_SAMPLES: usize = (AUDIO_RATE as usize) / 10 * 2;

/// Every FFmpeg 8.x demuxer except the network-manifest ones (`hls`,
/// `dash`, `webm_dash_manifest`), as a `format_whitelist` value. A URL can
/// serve HLS/DASH content under any extension and content type, so the
/// demuxer whitelist — not the URL extension — is the enforcement point.
/// Generated from the vendored FFmpeg 8.1 build's `av_demuxer_iterate`.
const NETWORK_SAFE_DEMUXERS: &str = concat!(
    "3dostr,3g2,3gp,4xm,aa,aac,aax,ac3,ac4,ace,acm,act,adf,adp,ads,adx,aea,afc,aiff,aix,alaw,alias_pix,alp,amr,amrnb,amrwb,anm,apac,apc,ape,apm,apng,aptx,aptx_hd,apv,aqtitle,argo_asf,argo_brp,argo_cvg,asf,asf_o,ass,ast,au,av1,avi,avr,avs,avs2,avs3,bethsoftvid,bfi,bfstm,bin,bink,binka,bit,bitpacked,bmp_pipe,bmv,boa,bonk,brender_pix,brstm,c93,caf,cavsvideo,cdg,cdxl,cine,codec2,codec2raw,cri_pipe,data,daud,dcstr,dds_pipe,derf,dfa,dfpwm,",
    "dhav,dirac,dnxhd,dpx_pipe,dsf,dsicin,dss,dts,dtshd,dv,dvbsub,dvbtxt,dxa,ea,eac3,ea_cdata,epaf,evc,exr_pipe,f32be,f32le,f64be,f64le,ffmetadata,film_cpk,filmstrip,fits,flac,flic,flv,frm,fsb,fwse,g722,g723_1,g726,g726le,g728,g729,gdv,gem_pipe,genh,gif,gif_pipe,gsm,gxf,h261,h263,h264,hca,hcom,hdr_pipe,hevc,hnm,hxvs,iamf,ico,idcin,idf,iff,ifv,ilbc,image2,image2pipe,ingenient,ipmovie,ipu,ircam,iss,iv8,ivf,ivr,j2k_pipe,jacosub,jpegls_pipe,jpeg_pipe,jpegxl_anim,jpegxl_pipe,jpegxs_pipe,jv,",
    "kux,kvag,laf,lc3,live_flv,lmlm4,loas,lrc,luodat,lvf,lxf,m4a,m4v,matroska,mca,mcc,mgsts,microdvd,mj2,mjpeg,mjpeg_2000,mlp,mlv,mm,mmf,mods,moflex,mov,mp3,mp4,mpc,mpc8,mpeg,mpegts,mpegtsraw,mpegvideo,mpjpeg,mpl2,mpsub,msf,msnwctcp,msp,mtaf,mtv,mulaw,musx,mv,mvi,mxf,mxg,nc,nistsphere,nsp,nsv,nut,nuv,obu,ogg,oma,osq,paf,pam_pipe,pbm_pipe,pcx_pipe,pdv,pfm_pipe,pgm_pipe,pgmyuv_pipe,pgx_pipe,phm_pipe,photocd_pipe,pictor_pipe,pjs,pmp,png_pipe,pp_bnk,ppm_pipe,psd_pipe,psxstr,pva,",
    "pvf,qcp,qdraw_pipe,qoa,qoi_pipe,r3d,rawvideo,rcwt,realtext,redspark,rka,rl2,rm,roq,rpl,rsd,rso,s16be,s16le,s24be,s24le,s32be,s32le,s337m,s8,sami,sbc,sbg,scc,scd,sdns,sdr2,sds,sdx,ser,sga,sgi_pipe,shn,siff,simbiosis_imx,sln,smjpeg,smk,smush,sol,sox,spdif,stl,subviewer,subviewer1,sunrast_pipe,sup,svag,svg_pipe,svs,swf,tak,tedcaptions,thp,tiertexseq,tiff_pipe,tmv,truehd,tta,tty,txd,ty,u16be,u16le,u24be,u24le,u32be,u32le,u8,usm,v210,v210x,vag,vbn_pipe,vc1,",
    "vc1test,vidc,vividas,vivo,vmd,vobsub,voc,vpk,vplayer,vqf,vvc,w64,wady,wav,wavarc,wc3movie,webm,webp_pipe,webvtt,wsaud,wsd,wsvqa,wtv,wv,wve,xa,xbin,xbm_pipe,xmd,xmv,xpm_pipe,xvag,xwd_pipe,xwma,yop,yuv4mpegpipe",
);

fn demuxer_whitelist() -> &'static str {
    NETWORK_SAFE_DEMUXERS
}

/// Minimum libavformat known to honor `format_whitelist` and
/// `max_redirects`. Older libraries silently ignore those options.
pub(super) const MIN_LIBAVFORMAT_VERSION: u32 = (62 << 16) | (12 << 8) | 100;

pub(super) fn ensure_ffmpeg_enforces_network_guards(version: u32) -> anyhow::Result<()> {
    if version < MIN_LIBAVFORMAT_VERSION {
        return Err(anyhow::anyhow!(
            "network media playback requires FFmpeg 8.1+ (libavformat 62.12+); \
             the linked library is too old to enforce redirect and manifest guards"
        ));
    }
    Ok(())
}

/// Open an FFmpeg input with HTTP redirects and network-manifest demuxers
/// disabled.
///
/// `streaming::validate_network_url` admits the URL the caller supplied, but
/// FFmpeg's `http` protocol follows 3xx responses internally, so a public
/// media URL could redirect the decoder to loopback, link-local, or a
/// private-network service (SSRF). The non-FFmpeg media path already refuses
/// redirects (`media_widget.rs` uses `RedirectPolicy::NoFollow`); this is the
/// matching enforcement point for the decoder. FFmpeg 8.x exposes the
/// `max_redirects` AVOption on its HTTP protocol; setting it to zero makes
/// the first redirect fail with `EIO` instead of opening the new location.
///
/// Scheme detection uses the URL parser, not the raw prefix: FFmpeg accepts
/// non-canonical spellings such as `http:/host` and `http:host`, and a
/// prefix check would leave those redirects enabled.
///
/// Local files receive the same `format_whitelist`: a caller-selected
/// `.m3u8`/`.mpd` must not re-enable the network-manifest demuxer that the
/// URL path just excluded. `max_redirects` is an HTTP protocol option and
/// is only added for network sources.
pub(super) fn open_input(
    path: &Path,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> anyhow::Result<CancelableInput> {
    // Both local and network inputs need this: a local manifest can make
    // the demuxer fetch segment URIs, so the version gate must precede the
    // local-path branch as well.
    ensure_ffmpeg_enforces_network_guards(ffmpeg::format::version())?;
    let mut options = ffmpeg::Dictionary::new();
    options.set("format_whitelist", demuxer_whitelist());
    let canonical = path.to_str().and_then(canonical_http_url);
    if canonical.is_some() {
        options.set("max_redirects", "0");
        // Bound a stalled network read even if the cancel flag is not
        // set (microseconds, the unit FFmpeg's protocol options use).
        options.set("rw_timeout", "30000000");
    }
    // Hand FFmpeg the canonical string, not the caller's raw spelling:
    // its URL parser disagrees with the `url` crate on backslashes and
    // userinfo, so the raw form could connect to a different host than
    // the one validation admitted.
    let open_path = canonical.as_deref().map(Path::new).unwrap_or(path);
    ffmpeg_interrupt::CancelableInput::open(open_path, options, cancel)
        .map_err(|error| anyhow::anyhow!(error))
}

/// Canonicalize an HTTP(S) URL with the same parser the SSRF guard uses,
/// returning the string FFmpeg will see. FFmpeg's own `av_url_split`
/// disagrees with the `url` crate on backslashes and userinfo, so passing
/// the original spelling could send the request to a different host than
/// the one validation admitted.
pub(super) fn canonical_http_url(raw: &str) -> Option<String> {
    let parsed = url::Url::parse(raw).ok()?;
    matches!(parsed.scheme(), "http" | "https").then(|| parsed.to_string())
}

/// FFmpeg-backed video + audio decoder.
///
/// Video: decodes any format FFmpeg supports (MP4, WebM, MKV, AV1, H.264,
/// HEVC, etc.) to BGRA via `libswscale` (adapted from the proven pattern
/// in Oxide browser's `video.rs` (Apache-2.0) and `iced_video_player`
/// (MIT)).
///
/// Audio: a separate FFmpeg input context (the same source for local
/// files and progressive URLs; the resolver's audio-only URL for DASH
/// sources), decoded and resampled to packed f32 stereo 48 kHz via
/// libswresample, queued on a rodio `Player` as the playback clock
/// advances. The `MixerDeviceSink` is stored to keep the audio device
/// alive for the decoder's lifetime.
pub struct VideoDecoderInner {
    input: ffmpeg_interrupt::CancelableInput,
    video_stream_index: usize,
    decoder: ffmpeg::decoder::Video,
    scaler: ffmpeg::software::scaling::Context,
    time_base: ffmpeg::Rational,
    duration_ms: u64,
    video_input_eof: bool,
    video_decoder_eof: bool,
    /// Raw timestamp origin shared with the audio pipeline at open.
    stream_origin_ms: i64,
    pending_video_frame: Option<TimedFrame<DecodedFrame>>,
    ready_video_frames: std::collections::VecDeque<DecodedFrame>,
    discard_before_ms: u64,
    video_resume: Option<VideoResume>,
    audio: Option<AudioPipeline>,
}

struct TimedFrame<T> {
    pts_ms: u64,
    frame: T,
}

enum VideoResume {
    Scale(TimedFrame<ffmpeg::util::frame::video::Video>),
    Copy(TimedFrame<ffmpeg::util::frame::video::Video>),
    ReadPacket,
    SendPacket(ffmpeg::Packet),
    SendEof,
}

/// The audio half of the decoder — its own demuxer, decoder, resampler,
/// and output device.
pub(super) struct AudioPipeline {
    input: ffmpeg_interrupt::CancelableInput,
    stream_index: usize,
    time_base: ffmpeg::Rational,
    decoder: ffmpeg::decoder::Audio,
    resampler: ffmpeg::software::resampling::Context,
    // Kept alive: dropping the device sink closes the audio output.
    _device_sink: rodio::MixerDeviceSink,
    player: rodio::Player,
    /// After a seek, demuxers may resume at an earlier keyframe. Audio
    /// frames before this media timestamp are discarded instead of replayed.
    discard_before_ms: u64,
    /// Samples buffered toward the next player append. Buffering to
    /// `APPEND_CHUNK_SAMPLES` avoids one output source per resampled frame.
    pending_samples: Vec<f32>,
    input_eof: bool,
    decoder_eof: bool,
    /// Playback rate, mirroring the rodio Player's speed so `consumed()`
    /// can convert its wall-equivalent `get_pos()` back to media time.
    speed: f32,
    /// Rate waiting for the current output queue to drain before it can be
    /// applied without seeking across a live chunk boundary.
    pending_speed: Option<(f32, PlaybackPermit)>,
    /// Rolling audio clock: completed media time plus the small set of
    /// chunk durations still queued on the player.
    audio_clock: AudioClock,
    /// Normalized output-clock base for this open/seek generation.
    media_origin: Duration,
    generation: u64,
    #[cfg(test)]
    first_retained_source_ms: Option<i64>,
    #[cfg(test)]
    first_retained_media_ms: Option<u64>,
    #[cfg(test)]
    appended_chunks: Vec<Vec<f32>>,
    #[cfg(test)]
    virtual_consumed: Option<Duration>,

    resume: Option<AudioResume>,
    append_pending: bool,
    pump_target: Option<u64>,
}

/// Successful input/output is stored here before the next charge, making
/// every exhaustion boundary resumable without repeating consumed work.
enum AudioResume {
    Frame(AudioFrameResume),
    StartGap {
        frame: ffmpeg::frame::Audio,
        remaining_ms: u64,
    },
    ReadPacket,
    SendPacket(ffmpeg::Packet),
    SendEof,
}

/// One resampled output frame and the per-channel samples already covered
/// by the continuous output timeline.
struct OutputFrame {
    frame: ffmpeg::frame::Audio,
    skip_samples: usize,
}

enum AudioFrameResume {
    Resample(OutputFrame),
    Copy {
        frame: OutputFrame,
        delay: Option<ffmpeg::software::resampling::Delay>,
        guard: u8,
    },
    Flush {
        delay: Option<ffmpeg::software::resampling::Delay>,
        guard: u8,
        skip_samples: usize,
    },
    FlushCopy {
        frame: OutputFrame,
        delay: Option<ffmpeg::software::resampling::Delay>,
        guard: u8,
    },
    Complete,
}

/// Bounded audio-clock state. Completed chunks collapse into one
/// accumulator; only the live queue retains per-chunk durations, so a
/// long playback does not keep an ever-growing history. Interior
/// mutability keeps the existing `&self` position/audio-clock reads.
#[derive(Default)]
pub(super) struct AudioClock {
    completed: std::cell::Cell<Duration>,
    queued: std::cell::RefCell<std::collections::VecDeque<Duration>>,
}

impl AudioClock {
    pub(super) fn push(&self, duration: Duration) {
        self.queued.borrow_mut().push_back(duration);
    }

    pub(super) fn clear(&self) {
        self.completed.set(Duration::ZERO);
        self.queued.borrow_mut().clear();
    }

    /// Move chunks the player has finished out of the live queue.
    fn sync_completed(&self, queued_sources: usize) {
        let mut queued = self.queued.borrow_mut();
        while queued.len() > queued_sources {
            let Some(completed) = queued.pop_front() else {
                break;
            };
            self.completed
                .set(self.completed.get().saturating_add(completed));
        }
    }

    pub(super) fn consumed(&self, queued_sources: usize, position: Duration) -> Duration {
        self.sync_completed(queued_sources);
        let mut consumed = self.completed.get();
        if queued_sources > 0 {
            consumed = consumed.saturating_add(position);
        }
        consumed
    }

    pub(super) fn appended_total(&self) -> Duration {
        self.queued
            .borrow()
            .iter()
            .fold(self.completed.get(), |total, duration| {
                total.saturating_add(*duration)
            })
    }

    #[cfg(test)]
    pub(super) fn queued_len(&self) -> usize {
        self.queued.borrow().len()
    }
}

impl VideoDecoderInner {
    /// Open a video source (local path or direct stream URL) plus an
    /// optional separate audio source. `audio_source` is `Some` for
    /// DASH streams where the video URL carries no audio; `None` opens
    /// audio from the same source as the video.
    pub fn open(
        video_source: &Path,
        audio_source: Option<&Path>,
        cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> anyhow::Result<Self> {
        ffmpeg::init().map_err(|error| anyhow::anyhow!("failed to initialize FFmpeg: {error}"))?;

        let input = open_input(video_source, cancel.clone())
            .map_err(|error| anyhow::anyhow!("failed to open video source: {error}"))?;

        let stream = input
            .streams()
            .best(ffmpeg::media::Type::Video)
            .ok_or_else(|| anyhow::anyhow!("no video stream found"))?;
        let video_stream_index = stream.index();
        let time_base = stream.time_base();
        let video_origin_ms = stream_origin_ms(stream.start_time(), time_base);

        let context = ffmpeg::codec::context::Context::from_parameters(stream.parameters())
            .map_err(|error| anyhow::anyhow!("failed to create codec context: {error}"))?;
        let decoder = context
            .decoder()
            .video()
            .map_err(|error| anyhow::anyhow!("failed to open video decoder: {error}"))?;

        let width = decoder.width();
        let height = decoder.height();
        validated_frame_bytes(width, height)?;

        // BGRA, not RGBA: GPUI's RenderImage upload path expects BGRA (its
        // own asset loader converts RGBA→BGRA before building frames —
        // see the swap in gpui's img.rs). Feeding RGBA swaps red/blue.
        let scaler = ffmpeg::software::scaling::context::Context::get(
            decoder.format(),
            width,
            height,
            ffmpeg::format::Pixel::BGRA,
            width,
            height,
            ffmpeg::software::scaling::flag::Flags::BILINEAR,
        )
        .map_err(|error| anyhow::anyhow!("failed to create scaler: {error}"))?;

        let duration_ms = if input.duration() > 0 {
            input.duration().rescale(
                ffmpeg::Rational::new(1, ffmpeg::ffi::AV_TIME_BASE),
                (1, 1000),
            ) as u64
        } else {
            0
        };

        let audio_source_was_explicit = audio_source.is_some();
        let audio_source = audio_source.unwrap_or(video_source);
        // An explicit audio URL that fails to open is an ERROR, not a
        // silent downgrade: DASH sources carry no audio in the video
        // URL, so a failed audio open means the requirement (sound) is
        // unmet. Only an implicit same-source audio lookup may degrade
        // to silent (the source may genuinely have no audio stream).
        let (audio, audio_origin_ms) = match AudioPipeline::open(audio_source, cancel) {
            Ok((audio, origin_ms)) => (Some(audio), Some(origin_ms)),
            Err(error) => {
                if audio_source_was_explicit {
                    return Err(anyhow::anyhow!(
                        "failed to open audio stream {}: {error} — \
                         refusing to play silent video from a DASH source",
                        audio_source.display()
                    ));
                }
                log::warn!(
                    "hkask-media-widget: audio pipeline unavailable for {}: {error} \
                     — playing video without sound",
                    audio_source.display()
                );
                (None, None)
            }
        };
        let stream_origin_ms = common_origin_ms(video_origin_ms, audio_origin_ms);

        Ok(Self {
            input,
            video_stream_index,
            decoder,
            scaler,
            time_base,
            duration_ms,
            video_input_eof: false,
            video_decoder_eof: false,
            stream_origin_ms,
            pending_video_frame: None,
            ready_video_frames: std::collections::VecDeque::new(),
            discard_before_ms: 0,
            video_resume: None,
            audio,
        })
    }

    #[cfg(any(feature = "video", test))]
    #[must_use]
    pub(super) fn has_audio(&self) -> bool {
        self.audio.is_some()
    }

    /// One coherent output-cursor observation, if the queue stayed stable while sampling.
    #[must_use]
    pub fn audio_reading(&self, observed_at: Instant) -> Option<AudioReading> {
        self.audio
            .as_ref()
            .and_then(|audio| audio.reading(observed_at))
    }

    #[cfg(test)]
    pub fn set_virtual_audio_consumed(&mut self, consumed: Duration) {
        if let Some(audio) = &mut self.audio {
            audio.set_virtual_consumed(consumed);
        }
    }

    #[cfg(test)]
    pub fn set_real_output_position(&self, position: Duration) -> anyhow::Result<()> {
        if let Some(audio) = &self.audio {
            return audio.set_real_output_position(position);
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn first_retained_audio_source_ms(&self) -> Option<Duration> {
        let millis = self.audio.as_ref()?.first_retained_source_ms?;
        u64::try_from(millis)
            .ok()
            .map(|millis| Duration::from_millis(millis))
    }

    #[cfg(test)]
    pub fn first_retained_audio_media_ms(&self) -> Option<Duration> {
        self.audio
            .as_ref()?
            .first_retained_media_ms
            .map(|millis| Duration::from_millis(millis))
    }

    #[cfg(test)]
    pub fn audio_covered_until(&self) -> Option<Duration> {
        Some(self.audio.as_ref()?.covered_until())
    }

    #[cfg(test)]
    pub fn audio_appended_chunks(&self) -> Option<&[Vec<f32>]> {
        Some(self.audio.as_ref()?.appended_chunks.as_slice())
    }

    #[cfg(test)]
    #[must_use]
    pub fn audio_queue_len(&self) -> Option<usize> {
        self.audio.as_ref().map(|audio| audio.player.len())
    }

    #[cfg(test)]
    pub fn append_silence_chunk_for_test(&mut self) {
        if let Some(audio) = &mut self.audio {
            audio.append_silence_chunk_for_test();
        }
    }

    #[cfg(test)]
    pub fn drain_audio_output_for_test(&mut self) {
        if let Some(audio) = &mut self.audio {
            audio.drain_output_for_test();
        }
    }

    /// Total appended audio time — chunks that reached the output
    /// player, consumed or not. The drain-proof form of
    /// `audio_queue_len`: an instantaneous queue length races the
    /// output device's drain speed.
    #[cfg(test)]
    #[must_use]
    pub fn audio_appended(&self) -> Option<Duration> {
        self.audio.as_ref().map(AudioPipeline::appended_total)
    }

    pub fn duration(&self) -> Duration {
        Duration::from_millis(self.duration_ms)
    }

    /// Reset both streams after a seek (or stop): demuxer seeks, decoder
    /// flushes, a fresh resampler (libswresample carries buffered state
    /// across seeks otherwise), and drop any queued audio. The caller
    /// resumes output only after fresh samples are available.
    pub fn reset_after_seek(
        &mut self,
        target: Duration,
        permit: &PlaybackPermit,
    ) -> anyhow::Result<()> {
        permit.ensure_work(PlaybackWork::Seek)?;
        let timestamp_us = seek_timestamp_us(target, self.stream_origin_ms);
        if let Err(error) = self.input.seek(timestamp_us, ..) {
            log::warn!("video seek to {target:?} failed: {error}");
        }
        self.decoder.flush();
        self.video_input_eof = false;
        self.video_decoder_eof = false;
        self.pending_video_frame = None;
        self.ready_video_frames.clear();
        self.discard_before_ms = target.as_millis() as u64;
        self.video_resume = None;
        if let Some(audio) = &mut self.audio {
            audio.reset_after_seek(target, self.stream_origin_ms, permit)?;
        }
        Ok(())
    }

    /// Align a newly opened audio pipeline to the first presented frame.
    pub fn anchor_audio_at(
        &mut self,
        target: Duration,
        permit: &PlaybackPermit,
    ) -> anyhow::Result<()> {
        permit.ensure_work(PlaybackWork::Open)?;
        if let Some(audio) = &mut self.audio {
            audio.reset_after_seek(target, self.stream_origin_ms, permit)?;
        }
        Ok(())
    }

    pub fn pause_audio(&mut self) {
        if let Some(audio) = &mut self.audio {
            audio.player.pause();
        }
    }

    /// Forward the playback rate to the audio output. The shared timeline
    /// reads the output cursor at the same rate (rodio reports wall time
    /// under its Speed wrapper, scaled back to media time per read).
    pub fn set_speed(&mut self, rate: f32, permit: &PlaybackPermit) -> anyhow::Result<RateChange> {
        if let Some(audio) = &mut self.audio {
            return audio.set_speed(rate, permit);
        }
        Ok(RateChange::Applied)
    }

    pub fn apply_pending_speed_if_drained(&mut self) -> anyhow::Result<()> {
        if let Some(audio) = &mut self.audio {
            audio.apply_pending_speed_if_drained()?;
        }
        Ok(())
    }

    pub fn resume_audio(&mut self) {
        if let Some(audio) = &mut self.audio {
            audio.player.play();
        }
    }

    /// Queue audio up to `target` on the playback clock.
    pub fn pump_audio_until(
        &mut self,
        target: Duration,
        authorization: PlaybackAuthorization<'_>,
    ) -> anyhow::Result<Option<Duration>> {
        if let Some(audio) = &mut self.audio {
            return audio.pump_until(target, self.stream_origin_ms, authorization);
        }
        Ok(None)
    }

    #[must_use]
    pub fn video_finished(&self) -> bool {
        self.video_decoder_eof
            && self.ready_video_frames.is_empty()
            && self.pending_video_frame.is_none()
    }

    #[must_use]
    pub fn presentation_finished(&self) -> bool {
        self.video_finished() && self.audio.as_ref().is_none_or(AudioPipeline::is_finished)
    }

    /// Decode the first video frame due at `target`, preserving source order.
    ///
    /// Decoder output is always drained before another packet is sent.
    /// Packet EOF is flushed through the decoder so delayed frames remain
    /// visible; temporary `EAGAIN` is a pending observation, not failure.
    pub fn decode_first_frame(
        &mut self,
        authorization: PlaybackAuthorization<'_>,
    ) -> anyhow::Result<DecodeOutcome> {
        self.decode_frame(None, authorization)
    }

    pub fn decode_frame_at(
        &mut self,
        target: Duration,
        authorization: PlaybackAuthorization<'_>,
    ) -> anyhow::Result<DecodeOutcome> {
        self.decode_frame(Some(target), authorization)
    }

    fn decode_frame(
        &mut self,
        target: Option<Duration>,
        authorization: PlaybackAuthorization<'_>,
    ) -> anyhow::Result<DecodeOutcome> {
        let target_ms = target.map(|target| target.as_millis() as u64);
        if let Some(pending) = self.pending_video_frame.take() {
            if target_ms.is_none() {
                return Ok(DecodeOutcome::Frame(pending.frame));
            }
            if target_ms.is_some_and(|target_ms| pending.pts_ms > target_ms) {
                self.pending_video_frame = Some(pending);
                return Ok(self.take_ready_frame(DecodeOutcome::Pending));
            }
            self.ready_video_frames.push_back(pending.frame);
        }

        loop {
            if let Some(resume) = self.video_resume.take() {
                match resume {
                    VideoResume::Scale(timed) => {
                        if let Some(delay) = charge_inner(authorization, PlaybackWork::FrameScale)?
                        {
                            self.video_resume = Some(VideoResume::Scale(timed));
                            return Ok(DecodeOutcome::RetryAfter(delay));
                        }
                        let frame = self.scale_frame(&timed.frame)?;
                        self.video_resume = Some(VideoResume::Copy(TimedFrame {
                            pts_ms: timed.pts_ms,
                            frame,
                        }));
                    }
                    VideoResume::Copy(timed) => {
                        if let Some(delay) = charge_inner(authorization, PlaybackWork::FrameCopy)? {
                            self.video_resume = Some(VideoResume::Copy(timed));
                            return Ok(DecodeOutcome::RetryAfter(delay));
                        }
                        let frame =
                            self.copy_frame(&timed.frame, Duration::from_millis(timed.pts_ms))?;
                        if target_ms.is_none() {
                            return Ok(DecodeOutcome::Frame(frame));
                        }
                        if target_ms.is_some_and(|target_ms| timed.pts_ms > target_ms) {
                            self.pending_video_frame = Some(TimedFrame {
                                pts_ms: timed.pts_ms,
                                frame,
                            });
                            return Ok(self.take_ready_frame(DecodeOutcome::Pending));
                        }
                        self.ready_video_frames.push_back(frame);
                    }
                    VideoResume::ReadPacket => {
                        if self.video_input_eof {
                            return Ok(self.take_ready_frame(DecodeOutcome::Pending));
                        }
                        let mut packet = ffmpeg::Packet::empty();
                        if let Some(delay) = charge_inner(authorization, PlaybackWork::PacketRead)?
                        {
                            self.video_resume = Some(VideoResume::ReadPacket);
                            return Ok(DecodeOutcome::RetryAfter(delay));
                        }
                        match packet.read(&mut self.input) {
                            Ok(()) if packet.stream() != self.video_stream_index => {
                                self.video_resume = Some(VideoResume::ReadPacket);
                            }
                            Ok(()) => {
                                self.video_resume = Some(VideoResume::SendPacket(packet));
                            }
                            Err(ffmpeg::Error::Eof) => {
                                self.video_input_eof = true;
                                self.video_resume = Some(VideoResume::SendEof);
                            }
                            Err(ffmpeg::Error::Other { errno })
                                if errno == ffmpeg::error::EAGAIN =>
                            {
                                self.video_resume = Some(VideoResume::ReadPacket);
                                return Ok(self.take_ready_frame(DecodeOutcome::Pending));
                            }
                            Err(error) => {
                                return Err(anyhow::anyhow!("video packet read error: {error}"));
                            }
                        }
                    }
                    VideoResume::SendPacket(packet) => {
                        if let Some(delay) = charge_inner(authorization, PlaybackWork::PacketSend)?
                        {
                            self.video_resume = Some(VideoResume::SendPacket(packet));
                            return Ok(DecodeOutcome::RetryAfter(delay));
                        }
                        self.decoder
                            .send_packet(&packet)
                            .map_err(|error| anyhow::anyhow!("video send error: {error}"))?;
                    }
                    VideoResume::SendEof => {
                        if let Some(delay) = charge_inner(authorization, PlaybackWork::PacketSend)?
                        {
                            self.video_resume = Some(VideoResume::SendEof);
                            return Ok(DecodeOutcome::RetryAfter(delay));
                        }
                        self.decoder
                            .send_eof()
                            .map_err(|error| anyhow::anyhow!("video EOF flush error: {error}"))?;
                    }
                }
                continue;
            }

            let mut decoded = ffmpeg::util::frame::video::Video::empty();
            if let Some(delay) = charge_inner(authorization, PlaybackWork::FrameReceive)? {
                return Ok(DecodeOutcome::RetryAfter(delay));
            }
            match self.decoder.receive_frame(&mut decoded) {
                Ok(()) => {
                    let pts = decoded.timestamp().or_else(|| decoded.pts()).unwrap_or(0);
                    let source_frame_ms = pts.rescale(self.time_base, (1, 1000));
                    let Some(frame_ms) =
                        normalized_frame_ms(source_frame_ms, self.stream_origin_ms)
                    else {
                        continue;
                    };
                    if frame_ms < self.discard_before_ms {
                        continue;
                    }
                    self.discard_before_ms = 0;
                    self.video_resume = Some(VideoResume::Scale(TimedFrame {
                        pts_ms: frame_ms,
                        frame: decoded,
                    }));
                    continue;
                }
                Err(ffmpeg::Error::Eof) => {
                    self.video_decoder_eof = true;
                    return Ok(self.take_ready_frame(DecodeOutcome::EndOfStream));
                }
                Err(ffmpeg::Error::Other { errno }) if errno == ffmpeg::error::EAGAIN => {
                    self.video_resume = Some(VideoResume::ReadPacket);
                }
                Err(error) => {
                    return Err(anyhow::anyhow!("video receive error: {error}"));
                }
            }
        }
    }

    fn take_ready_frame(&mut self, empty: DecodeOutcome) -> DecodeOutcome {
        match self.ready_video_frames.pop_front() {
            Some(frame) => DecodeOutcome::Frame(frame),
            None => empty,
        }
    }

    fn scale_frame(
        &mut self,
        decoded: &ffmpeg::util::frame::video::Video,
    ) -> anyhow::Result<ffmpeg::util::frame::video::Video> {
        let mut bgra_frame = ffmpeg::util::frame::video::Video::empty();
        self.scaler
            .run(decoded, &mut bgra_frame)
            .map_err(|error| anyhow::anyhow!("scale error: {error}"))?;
        Ok(bgra_frame)
    }

    fn copy_frame(
        &self,
        bgra_frame: &ffmpeg::util::frame::video::Video,
        presentation_time: Duration,
    ) -> anyhow::Result<DecodedFrame> {
        let width = bgra_frame.width();
        let height = bgra_frame.height();
        let frame_bytes = validated_frame_bytes(width, height)?;
        let stride = bgra_frame.stride(0);
        let width_bytes = usize::try_from(width)
            .ok()
            .and_then(|width| width.checked_mul(4))
            .ok_or_else(|| anyhow::anyhow!("video row size overflows: {width}x{height}"))?;
        let mut bgra = Vec::new();
        bgra.try_reserve_exact(frame_bytes).map_err(|error| {
            anyhow::anyhow!("failed to reserve {frame_bytes} video-frame bytes: {error}")
        })?;
        for row in 0..height as usize {
            let start = row
                .checked_mul(stride)
                .ok_or_else(|| anyhow::anyhow!("video row offset overflows"))?;
            let end = start
                .checked_add(width_bytes)
                .ok_or_else(|| anyhow::anyhow!("video row end overflows"))?;
            let source = bgra_frame.data(0).get(start..end).ok_or_else(|| {
                anyhow::anyhow!(
                    "scaled video frame is shorter than its declared geometry: \
                     row={row} stride={stride} width={width} height={height}"
                )
            })?;
            bgra.extend_from_slice(source);
        }
        Ok(DecodedFrame {
            width,
            height,
            bgra,
            presentation_time,
        })
    }
}

impl AudioPipeline {
    /// Open the audio source and set up decode → resample → output.
    /// Errors when the source has no audio stream (the caller decides
    /// whether that is fatal — for the video decoder it is not).
    fn open(
        source: &Path,
        cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> anyhow::Result<(Self, Option<i64>)> {
        let input = open_input(source, cancel)
            .map_err(|error| anyhow::anyhow!("failed to open audio source: {error}"))?;

        let stream = input
            .streams()
            .best(ffmpeg::media::Type::Audio)
            .ok_or_else(|| anyhow::anyhow!("no audio stream found"))?;
        let stream_index = stream.index();
        let time_base = stream.time_base();
        let origin_ms = stream_origin_ms(stream.start_time(), time_base);

        let context = ffmpeg::codec::context::Context::from_parameters(stream.parameters())
            .map_err(|error| anyhow::anyhow!("failed to create audio codec context: {error}"))?;
        let decoder = context
            .decoder()
            .audio()
            .map_err(|error| anyhow::anyhow!("failed to open audio decoder: {error}"))?;

        let resampler = Self::build_resampler(&decoder)
            .map_err(|error| anyhow::anyhow!("failed to create audio resampler: {error}"))?;

        let mut device_sink = rodio::DeviceSinkBuilder::open_default_sink()
            .map_err(|error| anyhow::anyhow!("failed to open audio output stream: {error}"))?;
        device_sink.log_on_drop(false);
        let mixer = device_sink.mixer();
        let player = rodio::Player::connect_new(mixer);
        // Start paused: audio must not sound until the operator presses
        // Play.
        player.pause();

        Ok((
            Self {
                input,
                stream_index,
                time_base,
                decoder,
                resampler,
                _device_sink: device_sink,
                player,
                discard_before_ms: 0,
                pending_samples: Vec::new(),
                input_eof: false,
                decoder_eof: false,
                speed: 1.0,
                pending_speed: None,
                audio_clock: AudioClock::default(),
                media_origin: Duration::ZERO,
                generation: 0,
                #[cfg(test)]
                first_retained_source_ms: None,
                #[cfg(test)]
                first_retained_media_ms: None,
                #[cfg(test)]
                appended_chunks: Vec::new(),
                #[cfg(test)]
                virtual_consumed: None,

                resume: None,
                append_pending: false,
                pump_target: None,
            },
            origin_ms,
        ))
    }

    fn build_resampler(
        decoder: &ffmpeg::decoder::Audio,
    ) -> Result<ffmpeg::software::resampling::Context, ffmpeg::Error> {
        ffmpeg::software::resampling::Context::get(
            decoder.format(),
            ffmpeg::util::channel_layout::ChannelLayout::default(decoder.channels().max(1) as i32),
            decoder.rate(),
            ffmpeg::format::Sample::F32(ffmpeg::format::sample::Type::Packed),
            ffmpeg::util::channel_layout::ChannelLayout::STEREO,
            AUDIO_RATE,
        )
    }

    /// Relative output cursor within the current seek generation.
    fn consumed(&self) -> Option<Duration> {
        #[cfg(test)]
        if let Some(consumed) = self.virtual_consumed {
            return Some(consumed.saturating_sub(self.media_origin));
        }
        self.consumed_from_sources().map(|(consumed, _)| consumed)
    }

    fn consumed_from_sources(&self) -> Option<(Duration, usize)> {
        let (queued_sources, output_position) =
            stable_cursor_sample(|| self.player.len(), || self.player.get_pos())?;
        // get_pos() is wall-equivalent under rodio's Speed wrapper
        // (media / rate): scale back to media time for the shared timeline.
        let position = if queued_sources > 0 {
            media_elapsed(output_position, self.speed)
        } else {
            Duration::ZERO
        };
        Some((
            self.audio_clock.consumed(queued_sources, position),
            queued_sources,
        ))
    }

    fn reading(&self, observed_at: Instant) -> Option<AudioReading> {
        #[cfg(test)]
        if let Some(consumed) = self.virtual_consumed {
            let relative = consumed.saturating_sub(self.media_origin);
            let queued = self.audio_clock.appended_total().saturating_sub(relative);
            return Some(AudioReading {
                consumed: self.media_origin + relative,
                queued,
                queued_sources: usize::from(!queued.is_zero()),
                finished: self.is_finished(),
                generation: self.generation,
                rate: self.speed,
                observed_at,
            });
        }

        let (relative, queued_sources) = self.consumed_from_sources()?;
        let queued = self.audio_clock.appended_total().saturating_sub(relative);
        Some(AudioReading {
            consumed: self.media_origin + relative,
            queued,
            queued_sources,
            finished: self.is_finished(),
            generation: self.generation,
            rate: self.speed,
            observed_at,
        })
    }

    #[cfg(test)]
    fn set_virtual_consumed(&mut self, consumed: Duration) {
        self.virtual_consumed = Some(consumed);
    }

    #[cfg(test)]
    fn set_real_output_position(&self, position: Duration) -> anyhow::Result<()> {
        self.player
            .try_seek(position)
            .map_err(|error| anyhow::anyhow!("rodio cursor seek failed: {error}"))
    }

    /// Set the playback rate on the output player and mirror it for
    /// `consumed()`. Speed survives seeks on the player (`clear()` keeps
    /// its rate); only a fresh open resets it to 1.0.
    fn set_speed(&mut self, rate: f32, permit: &PlaybackPermit) -> anyhow::Result<RateChange> {
        permit.ensure_work(PlaybackWork::Command)?;
        if !rate.is_finite() || rate <= 0.0 {
            return Err(anyhow::anyhow!("playback rate must be finite and positive"));
        }
        if self.speed == rate {
            self.pending_speed = None;
            return Ok(RateChange::Applied);
        }
        #[cfg(test)]
        if self.virtual_consumed.is_some() {
            self.pending_speed = None;
            self.player.set_speed(rate);
            self.speed = rate;
            return Ok(RateChange::Applied);
        }
        if !self.player.is_paused() && self.player.len() > 0 {
            self.pending_speed = Some((rate, *permit));
            return Ok(RateChange::Pending);
        }
        self.pending_speed = None;
        self.apply_speed_now(rate)?;
        Ok(RateChange::Applied)
    }

    fn apply_speed_now(&mut self, rate: f32) -> anyhow::Result<()> {
        let was_paused = self.player.is_paused();
        self.player.pause();
        let result = (|| {
            if self.player.len() == 0 {
                self.player.set_speed(rate);
                self.speed = rate;
                return Ok(());
            }

            let old_position = self.player.get_pos();
            // A paused source cannot change chunks while this barrier and
            // the following rate/cursor rebase are applied.
            self.player.try_seek(old_position).map_err(|error| {
                anyhow::anyhow!("failed to sample audio cursor for rate change: {error}")
            })?;
            if self.player.len() == 0 {
                self.player.set_speed(rate);
                self.speed = rate;
                return Ok(());
            }

            let barrier_position = self.player.get_pos();
            let chunk_media = media_elapsed(barrier_position, self.speed);
            let output_position = chunk_media.div_f32(rate);
            self.player.set_speed(rate);
            // Speed.try_seek multiplies this wall-equivalent position by
            // the new rate, preserving media consumed at the old rate.
            if let Err(error) = self.player.try_seek(output_position) {
                self.player.set_speed(self.speed);
                return match self.player.try_seek(barrier_position) {
                    Ok(()) => Err(anyhow::anyhow!(
                        "failed to rebase audio cursor at new rate: {error}"
                    )),
                    Err(rollback_error) => Err(anyhow::anyhow!(
                        "failed to rebase audio cursor at new rate: {error}; rollback failed: {rollback_error}"
                    )),
                };
            }
            self.speed = rate;
            Ok(())
        })();
        if !was_paused {
            self.player.play();
        }
        result
    }

    pub(super) fn apply_pending_speed_if_drained(&mut self) -> anyhow::Result<()> {
        if self.player.len() > 0 {
            return Ok(());
        }
        let Some((rate, permit)) = self.pending_speed else {
            return Ok(());
        };
        permit.ensure_work(PlaybackWork::Command)?;
        self.pending_speed = None;
        self.player.set_speed(rate);
        self.speed = rate;
        Ok(())
    }

    /// Total appended audio time — every chunk that reached the
    /// output player, consumed or not.
    #[cfg(test)]
    fn appended_total(&self) -> Duration {
        self.audio_clock.appended_total()
    }

    fn reset_after_seek(
        &mut self,
        target: Duration,
        origin_ms: i64,
        permit: &PlaybackPermit,
    ) -> anyhow::Result<()> {
        permit.ensure_admitted()?;
        let timestamp_us = seek_timestamp_us(target, origin_ms);
        if let Err(error) = self.input.seek(timestamp_us, ..) {
            log::warn!("audio seek to {target:?} failed: {error}");
        }
        self.decoder.flush();
        self.player.clear();
        self.discard_before_ms = target.as_millis() as u64;
        self.pending_samples.clear();
        self.input_eof = false;
        self.decoder_eof = false;
        self.audio_clock.clear();
        #[cfg(test)]
        {
            self.first_retained_source_ms = None;
            self.first_retained_media_ms = None;
            self.appended_chunks.clear();
        }

        self.media_origin = target;
        self.generation = self.generation.wrapping_add(1);
        #[cfg(test)]
        if self.virtual_consumed.is_some() {
            self.virtual_consumed = Some(target);
        }
        self.resume = None;
        self.append_pending = false;
        self.pump_target = None;
        // Rebuild the resampler from the decoder's (unchanged)
        // parameters — swr has no reset, and stale buffered samples
        // from before the seek would play as a glitch.
        if let Ok(resampler) = Self::build_resampler(&self.decoder) {
            self.resampler = resampler;
        }
        self.apply_pending_speed_if_drained()?;
        Ok(())
    }

    fn sample_duration(samples: usize) -> Duration {
        Duration::from_secs_f64(samples as f64 / 2.0 / AUDIO_RATE as f64)
    }

    fn buffered_duration(&self) -> Duration {
        self.audio_clock
            .appended_total()
            .saturating_add(Self::sample_duration(self.pending_samples.len()))
    }

    fn covered_until(&self) -> Duration {
        self.media_origin.saturating_add(self.buffered_duration())
    }

    fn covered_until_ms(&self) -> u64 {
        self.covered_until().as_millis() as u64
    }

    /// Required decode high-water mark from one snapshot: the requested
    /// playback target, or actual consumed media position plus the lead
    /// when a fast output device has drained the queue. This remains
    /// independent of the rebased reported position, so a clock rebase
    /// cannot starve audio.
    pub(super) fn pump_target_ms(
        requested: Duration,
        covered_until_ms: u64,
        queued: Duration,
    ) -> u64 {
        let consumed_absolute_ms = covered_until_ms.saturating_sub(queued.as_millis() as u64);
        (requested.as_millis() as u64)
            .max(consumed_absolute_ms.saturating_add(AUDIO_LEAD.as_millis() as u64))
    }

    /// Demux, decode, resample, and queue audio until the queued samples
    /// cover `target` on the playback clock. EOF flushes both the decoder
    /// and the final partial sample chunk.
    fn pump_until(
        &mut self,
        target: Duration,
        origin_ms: i64,
        authorization: PlaybackAuthorization<'_>,
    ) -> anyhow::Result<Option<Duration>> {
        self.apply_pending_speed_if_drained()?;
        if self.pending_speed.is_some() {
            return Ok(None);
        }
        let target_ms = match self.pump_target {
            Some(target_ms) => target_ms,
            None => {
                // Keep one high-water snapshot across retries. Recomputing
                // from a fast-draining sink could otherwise decode to EOF.
                let Some(consumed) = self.consumed() else {
                    return Ok(None);
                };
                let buffered = self.buffered_duration();
                let queued = buffered.saturating_sub(consumed);
                let covered_until_ms =
                    self.media_origin.saturating_add(buffered).as_millis() as u64;
                let target_ms = Self::pump_target_ms(target, covered_until_ms, queued);
                self.pump_target = Some(target_ms);
                target_ms
            }
        };
        match self.pump_until_target(target_ms, origin_ms, authorization) {
            Ok(Some(delay)) => Ok(Some(delay)),
            Ok(None) => {
                self.pump_target = None;
                Ok(None)
            }
            Err(error) => {
                self.pump_target = None;
                Err(error)
            }
        }
    }

    fn pump_until_target(
        &mut self,
        target_ms: u64,
        origin_ms: i64,
        authorization: PlaybackAuthorization<'_>,
    ) -> anyhow::Result<Option<Duration>> {
        loop {
            if self.append_pending {
                if let Some(delay) = charge_inner(authorization, PlaybackWork::AudioAppend)? {
                    return Ok(Some(delay));
                }
                self.flush_pending_samples();
                self.append_pending = false;
            }

            if (self.decoder_eof && self.resume.is_none()) || self.covered_until_ms() >= target_ms {
                return Ok(None);
            }

            if let Some(resume) = self.resume.take() {
                match resume {
                    AudioResume::Frame(frame) => match frame {
                        AudioFrameResume::Resample(output) => {
                            let OutputFrame {
                                frame: decoded,
                                skip_samples,
                            } = output;
                            if let Some(delay) =
                                charge_inner(authorization, PlaybackWork::AudioResample)?
                            {
                                self.resume = Some(AudioResume::Frame(AudioFrameResume::Resample(
                                    OutputFrame {
                                        frame: decoded,
                                        skip_samples,
                                    },
                                )));
                                return Ok(Some(delay));
                            }
                            let mut resampled = ffmpeg::frame::Audio::empty();
                            let delay =
                                self.resampler
                                    .run(&decoded, &mut resampled)
                                    .map_err(|error| {
                                        anyhow::anyhow!("audio resample error: {error}")
                                    })?;
                            self.resume = Some(AudioResume::Frame(AudioFrameResume::Copy {
                                frame: OutputFrame {
                                    frame: resampled,
                                    skip_samples,
                                },
                                delay,
                                guard: 0,
                            }));
                        }
                        AudioFrameResume::Copy {
                            frame:
                                OutputFrame {
                                    frame,
                                    skip_samples,
                                },
                            delay,
                            guard,
                        } => {
                            if frame.samples() > 0
                                && let Some(retry) =
                                    charge_inner(authorization, PlaybackWork::AudioSampleCopy)?
                            {
                                self.resume = Some(AudioResume::Frame(AudioFrameResume::Copy {
                                    frame: OutputFrame {
                                        frame,
                                        skip_samples,
                                    },
                                    delay,
                                    guard,
                                }));
                                return Ok(Some(retry));
                            }
                            let skip_samples = self.buffer_frame(&frame, skip_samples)?;
                            self.resume =
                                Some(AudioResume::Frame(if delay.is_some() && guard < 64 {
                                    AudioFrameResume::Flush {
                                        delay,
                                        guard,
                                        skip_samples,
                                    }
                                } else {
                                    AudioFrameResume::Complete
                                }));
                        }
                        AudioFrameResume::Flush {
                            delay,
                            guard,
                            skip_samples,
                        } => {
                            if let Some(retry) =
                                charge_inner(authorization, PlaybackWork::AudioResample)?
                            {
                                self.resume = Some(AudioResume::Frame(AudioFrameResume::Flush {
                                    delay,
                                    guard,
                                    skip_samples,
                                }));
                                return Ok(Some(retry));
                            }
                            let mut drained = ffmpeg::frame::Audio::empty();
                            let delay = self.resampler.flush(&mut drained).map_err(|error| {
                                anyhow::anyhow!("audio resample flush error: {error}")
                            })?;
                            self.resume = Some(AudioResume::Frame(AudioFrameResume::FlushCopy {
                                frame: OutputFrame {
                                    frame: drained,
                                    skip_samples,
                                },
                                delay,
                                guard,
                            }));
                        }
                        AudioFrameResume::FlushCopy {
                            frame:
                                OutputFrame {
                                    frame,
                                    skip_samples,
                                },
                            delay,
                            guard,
                        } => {
                            if frame.samples() > 0
                                && let Some(retry) =
                                    charge_inner(authorization, PlaybackWork::AudioSampleCopy)?
                            {
                                self.resume =
                                    Some(AudioResume::Frame(AudioFrameResume::FlushCopy {
                                        frame: OutputFrame {
                                            frame,
                                            skip_samples,
                                        },
                                        delay,
                                        guard,
                                    }));
                                return Ok(Some(retry));
                            }
                            let skip_samples = self.buffer_frame(&frame, skip_samples)?;
                            let guard = guard.saturating_add(1);
                            self.resume =
                                Some(AudioResume::Frame(if delay.is_some() && guard < 64 {
                                    AudioFrameResume::Flush {
                                        delay,
                                        guard,
                                        skip_samples,
                                    }
                                } else {
                                    AudioFrameResume::Complete
                                }));
                        }
                        AudioFrameResume::Complete => {
                            self.resume = None;
                        }
                    },
                    AudioResume::StartGap {
                        frame,
                        remaining_ms,
                    } => {
                        let samples_per_ms = 2 * (AUDIO_RATE as usize / 1_000);
                        let max_chunk_ms = (APPEND_CHUNK_SAMPLES / samples_per_ms) as u64;
                        let chunk_ms = remaining_ms.min(max_chunk_ms);
                        if let Some(delay) =
                            charge_inner(authorization, PlaybackWork::AudioSampleCopy)?
                        {
                            self.resume = Some(AudioResume::StartGap {
                                frame,
                                remaining_ms,
                            });
                            return Ok(Some(delay));
                        }
                        let additional = usize::try_from(chunk_ms)
                            .ok()
                            .and_then(|millis| millis.checked_mul(samples_per_ms))
                            .ok_or_else(|| {
                                anyhow::anyhow!("audio start-gap sample count overflows")
                            })?;
                        let new_len = self
                            .pending_samples
                            .len()
                            .checked_add(additional)
                            .ok_or_else(|| {
                                anyhow::anyhow!("audio start-gap buffer length overflows")
                            })?;
                        self.pending_samples
                            .try_reserve_exact(additional)
                            .map_err(|error| {
                                anyhow::anyhow!("failed to buffer audio start gap: {error}")
                            })?;
                        self.pending_samples.resize(new_len, 0.0);
                        self.append_pending = true;
                        self.resume = Some(if remaining_ms == chunk_ms {
                            AudioResume::Frame(AudioFrameResume::Resample(OutputFrame {
                                frame,
                                skip_samples: 0,
                            }))
                        } else {
                            AudioResume::StartGap {
                                frame,
                                remaining_ms: remaining_ms - chunk_ms,
                            }
                        });
                    }
                    AudioResume::ReadPacket => {
                        if self.input_eof {
                            return Ok(None);
                        }
                        let mut packet = ffmpeg::Packet::empty();
                        if let Some(delay) = charge_inner(authorization, PlaybackWork::PacketRead)?
                        {
                            self.resume = Some(AudioResume::ReadPacket);
                            return Ok(Some(delay));
                        }
                        match packet.read(&mut self.input) {
                            Ok(()) if packet.stream() != self.stream_index => {
                                self.resume = Some(AudioResume::ReadPacket);
                            }
                            Ok(()) => {
                                self.resume = Some(AudioResume::SendPacket(packet));
                            }
                            Err(ffmpeg::Error::Eof) => {
                                self.input_eof = true;
                                self.resume = Some(AudioResume::SendEof);
                            }
                            Err(ffmpeg::Error::Other { errno })
                                if errno == ffmpeg::error::EAGAIN =>
                            {
                                self.resume = Some(AudioResume::ReadPacket);
                                return Ok(None);
                            }
                            Err(error) => {
                                return Err(anyhow::anyhow!("audio packet read error: {error}"));
                            }
                        }
                    }
                    AudioResume::SendPacket(packet) => {
                        if let Some(delay) = charge_inner(authorization, PlaybackWork::PacketSend)?
                        {
                            self.resume = Some(AudioResume::SendPacket(packet));
                            return Ok(Some(delay));
                        }
                        self.decoder
                            .send_packet(&packet)
                            .map_err(|error| anyhow::anyhow!("audio send error: {error}"))?;
                    }
                    AudioResume::SendEof => {
                        if let Some(delay) = charge_inner(authorization, PlaybackWork::PacketSend)?
                        {
                            self.resume = Some(AudioResume::SendEof);
                            return Ok(Some(delay));
                        }
                        self.decoder
                            .send_eof()
                            .map_err(|error| anyhow::anyhow!("audio EOF flush error: {error}"))?;
                    }
                }
                continue;
            }

            let mut decoded = ffmpeg::frame::Audio::empty();
            if let Some(delay) = charge_inner(authorization, PlaybackWork::FrameReceive)? {
                return Ok(Some(delay));
            }
            match self.decoder.receive_frame(&mut decoded) {
                Ok(()) => {
                    let pts = decoded.timestamp().or_else(|| decoded.pts()).unwrap_or(0);
                    let source_frame_ms = pts.rescale(self.time_base, (1, 1000));
                    let Some(frame_ms) = normalized_frame_ms(source_frame_ms, origin_ms) else {
                        continue;
                    };
                    if frame_ms < self.discard_before_ms {
                        continue;
                    }
                    self.discard_before_ms = 0;
                    let covered_until_ms = self.covered_until_ms();
                    let start_gap_ms = frame_ms.saturating_sub(covered_until_ms);
                    let overlap_ms = covered_until_ms.saturating_sub(frame_ms);
                    let skip_samples = usize::try_from(overlap_ms)
                        .ok()
                        .and_then(|millis| millis.checked_mul(AUDIO_RATE as usize / 1_000))
                        .ok_or_else(|| anyhow::anyhow!("audio overlap sample count overflows"))?;
                    #[cfg(test)]
                    if self.first_retained_source_ms.is_none() {
                        self.first_retained_source_ms = Some(source_frame_ms);
                        self.first_retained_media_ms = Some(frame_ms);
                    }
                    self.resume = Some(if start_gap_ms > 0 {
                        AudioResume::StartGap {
                            frame: decoded,
                            remaining_ms: start_gap_ms,
                        }
                    } else {
                        AudioResume::Frame(AudioFrameResume::Resample(OutputFrame {
                            frame: decoded,
                            skip_samples,
                        }))
                    });
                }
                Err(ffmpeg::Error::Eof) => {
                    self.decoder_eof = true;
                    self.append_pending = !self.pending_samples.is_empty();
                }
                Err(ffmpeg::Error::Other { errno }) if errno == ffmpeg::error::EAGAIN => {
                    self.resume = Some(AudioResume::ReadPacket);
                }
                Err(error) => {
                    return Err(anyhow::anyhow!("audio receive error: {error}"));
                }
            }
        }
    }

    fn buffer_frame(
        &mut self,
        frame: &ffmpeg::frame::Audio,
        skip_samples: usize,
    ) -> anyhow::Result<usize> {
        let remaining = copy_frame_samples(&mut self.pending_samples, frame, skip_samples)?;
        self.append_pending = !self.pending_samples.is_empty()
            && (self.pending_samples.len() >= APPEND_CHUNK_SAMPLES || self.player.len() == 0);
        Ok(remaining)
    }

    fn flush_pending_samples(&mut self) {
        if self.pending_samples.is_empty() {
            return;
        }
        let samples = std::mem::take(&mut self.pending_samples);
        #[cfg(test)]
        self.appended_chunks.push(samples.clone());
        let duration = Self::sample_duration(samples.len());
        self.audio_clock.push(duration);
        self.player.append(rodio::buffer::SamplesBuffer::new(
            std::num::NonZero::new(2).expect("nonzero channel count"),
            std::num::NonZero::new(AUDIO_RATE).expect("nonzero sample rate"),
            samples,
        ));
    }

    #[cfg(test)]
    fn append_silence_chunk_for_test(&mut self) {
        self.pending_samples = vec![0.0; APPEND_CHUNK_SAMPLES];
        self.flush_pending_samples();
    }

    #[cfg(test)]
    fn drain_output_for_test(&mut self) {
        self.player.clear();
        self.audio_clock.consumed(0, Duration::ZERO);
    }

    fn is_finished(&self) -> bool {
        if self.decoder_eof
            && self.resume.is_none()
            && !self.append_pending
            && self.pending_samples.is_empty()
        {
            #[cfg(test)]
            if let Some(consumed) = self.virtual_consumed {
                return consumed.saturating_sub(self.media_origin)
                    >= self.audio_clock.appended_total();
            }
            return self.player.empty();
        }
        false
    }
}

/// Copy the non-overlapping part of one resampled frame into the persistent
/// append buffer, returning any overlap still to skip. The caller charges
/// this step before entry and charges the append separately.
fn copy_frame_samples(
    pending_samples: &mut Vec<f32>,
    frame: &ffmpeg::frame::Audio,
    skip_samples: usize,
) -> anyhow::Result<usize> {
    if frame.samples() == 0 {
        return Ok(skip_samples);
    }
    let skipped = skip_samples.min(frame.samples());
    if skipped == frame.samples() {
        return Ok(skip_samples - skipped);
    }
    // Packed f32: copy only valid interleaved samples, never plane padding.
    let channels = usize::from(frame.channels());
    let skip_bytes = skipped
        .checked_mul(channels)
        .and_then(|samples| samples.checked_mul(std::mem::size_of::<f32>()))
        .ok_or_else(|| anyhow::anyhow!("audio overlap byte count overflows"))?;
    let valid_bytes = (frame.samples() - skipped)
        .checked_mul(channels)
        .and_then(|samples| samples.checked_mul(std::mem::size_of::<f32>()))
        .ok_or_else(|| anyhow::anyhow!("audio frame sample count overflows"))?;
    let required = skip_bytes
        .checked_add(valid_bytes)
        .ok_or_else(|| anyhow::anyhow!("audio frame byte count overflows"))?;
    let bytes = frame.data(0);
    let valid = bytes.get(skip_bytes..required).ok_or_else(|| {
        anyhow::anyhow!(
            "audio frame plane is shorter than its samples: bytes={} required={required}",
            bytes.len()
        )
    })?;
    for chunk in valid.chunks_exact(4) {
        pending_samples.push(f32::from_ne_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }
    Ok(skip_samples - skipped)
}
