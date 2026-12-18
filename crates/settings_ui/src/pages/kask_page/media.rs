//! Media sub-page — research transcription and visual analysis models.
//!
//! Reads from `kask_bridge::KaskMediaSettings` (the `"kask.media"` section
//! in settings.json) and writes via `kask_string_input` — the same pattern
//! as every other kask settings sub-page. The media MCP server reads these
//! as env vars (`HKASK_MEDIA_STT_MODEL`, `HKASK_MEDIA_VISION_MODEL`,
//! `HKASK_MEDIA_SOUND_ANNOTATION_MODEL`) emitted by
//! `mcp_env::emit_media_env` at server launch. The sound-annotation role
//! model renders on the Models sub-page per the operator's settings > kask
//! > models ruling.

use super::*;

pub(crate) fn render_media_page(
    _settings_window: &SettingsWindow,
    scroll_handle: &ScrollHandle,
    _window: &mut Window,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let raw = raw_kask_settings(cx);
    let media: kask_bridge::KaskMediaSettings = raw
        .and_then(|c| c.media)
        .map(Into::into)
        .unwrap_or_default();

    let stt_input = kask_string_input(
        "kask-media-stt",
        "STT Model",
        "Provider/model-id (clear to disable transcription)",
        media.stt_model,
        "media",
        "stt_model",
    );
    let vision_input = kask_string_input(
        "kask-media-vision",
        "Vision Model",
        "Provider/model-id (clear to disable visual analysis)",
        media.vision_model,
        "media",
        "vision_model",
    );
    let stream_height_input = kask_input_field(
        "kask-media-stream-height",
        0,
        media.stream_max_height.to_string(),
        "720",
        "Maximum stream height",
        |text| text.trim().parse::<u32>().ok().filter(|height| *height > 0),
        |height, settings| {
            settings
                .kask
                .get_or_insert_default()
                .media
                .get_or_insert_default()
                .stream_max_height = Some(height);
        },
    );
    let cache_days_input = kask_input_field(
        "kask-media-cache-days",
        1,
        media.cache_days.to_string(),
        "30",
        "Reading-image cache retention (days)",
        |text| text.trim().parse::<u32>().ok(),
        |days, settings| {
            settings
                .kask
                .get_or_insert_default()
                .media
                .get_or_insert_default()
                .cache_days = Some(days);
        },
    );

    v_flex()
        .id("kask-media-page")
        .size_full()
        .pt_2p5()
        .px_8()
        .overflow_y_scroll()
        .track_scroll(scroll_handle)
        .child(Headline::new("Media Curation").size(HeadlineSize::XLarge))
        .child(
            Label::new(
                "Curate existing research evidence: ingest recordings and images, \
                 organize assets, annotate observations, and extract source-linked excerpts. \
                 Configure speech-to-text and vision models below. Settings provide defaults; \
                 explicitly clearing a model disables that pipeline with a visible error. \
                 Open the Media Curation panel from View > Media Curation or the status bar button.",
            )
            .color(Color::Muted)
            .size(LabelSize::Small),
        )
        .child(div().mt_4())
        .child(v_flex().gap_3().child(stt_input).child(vision_input))
        .child(div().mt_4())
        .child(
            v_flex()
                .gap_1()
                .child(Label::new("Maximum Stream Height"))
                .child(
                    Label::new(
                        "Height cap for platform video playback (yt-dlp format \
                         selector). 720 by default; direct media files are unaffected.",
                    )
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                )
                .child(stream_height_input),
        )
        .child(div().mt_4())
        .child(
            v_flex()
                .gap_1()
                .child(Label::new("Reading-Image Cache Retention"))
                .child(
                    Label::new(
                        "Days to keep images fetched while reading Nostr posts. \
                         30 by default. Set 0 to keep them until cleared. Gallery \
                         assets, transcripts, and annotations are never pruned.",
                    )
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                )
                .child(cache_days_input),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fs::Fs;

    /// expect: [P7] Only research model controls have a media save path.
    #[test]
    fn media_controls_match_research_save_paths() {
        let page = include_str!("media.rs")
            .split("#[cfg(test)]")
            .next()
            .expect("production media page");
        let dispatcher = include_str!("../kask_page.rs");
        for field in ["stt_model", "vision_model"] {
            assert!(page.contains(&format!("\"{field}\"")));
            assert!(dispatcher.contains(&format!("(\"media\", \"{field}\") => {{")));
        }
        // The numeric stream-height control writes its field directly (no
        // string-input dispatcher arm); pin that it is present.
        assert!(page.contains("stream_max_height"));
        assert!(page.contains("cache_days"));
        for field in ["tts_model", "image_gen_model", "video_model"] {
            assert!(!page.contains(field));
            assert!(!dispatcher.contains(&format!("(\"media\", \"{field}\") => {{")));
        }
    }

    /// expect: [P7] Saving/reloading either research model preserves its value;
    /// an explicit clear stays empty and suppresses its child env injection.
    /// Exercises the real file writer/reload, not rendered input interaction.
    #[gpui::test]
    async fn media_models_persist_reload_and_clear(cx: &mut gpui::TestAppContext) {
        let fs = fs::FakeFs::new(cx.executor());
        fs.create_dir(paths::settings_file().parent().expect("settings directory"))
            .await
            .expect("create fake settings directory");
        fs.insert_file(paths::settings_file(), b"{}".to_vec()).await;
        cx.update(settings::init);
        for value in ["OpenRouter/research-model", ""] {
            let completion = cx.update(|cx| {
                SettingsStore::global(cx).update_settings_file_with_completion(
                    fs.clone(),
                    move |settings, _| {
                        let media = settings
                            .kask
                            .get_or_insert_default()
                            .media
                            .get_or_insert_default();
                        media.stt_model = Some(value.into());
                        media.vision_model = Some(value.into());
                        media.sound_annotation_model = Some(value.into());
                        media.stream_max_height = Some(1080);
                        media.cache_days = Some(14);
                    },
                )
            });
            completion
                .await
                .expect("writer finished")
                .expect("settings saved");
            let saved = fs
                .load(paths::settings_file())
                .await
                .expect("read saved settings");
            cx.update(|cx| {
                let mut reloaded = SettingsStore::new(cx, &settings::default_settings());
                reloaded
                    .set_user_settings(&saved, cx)
                    .expect("reload media settings");
                cx.set_global(reloaded);
                let content = raw_kask_settings(cx).expect("persisted media settings");
                let resolved: kask_bridge::KaskSettings = content.into();
                assert_eq!(resolved.media.stt_model, value);
                assert_eq!(resolved.media.vision_model, value);
                assert_eq!(resolved.media.sound_annotation_model, value);
                assert_eq!(resolved.media.stream_max_height, 1080);
                assert_eq!(resolved.media.cache_days, 14);
                let env = resolved.mcp_env();
                assert_eq!(
                    env.get("HKASK_MEDIA_CACHE_DAYS").map(String::as_str),
                    Some("14")
                );
                for key in [
                    "HKASK_MEDIA_STT_MODEL",
                    "HKASK_MEDIA_VISION_MODEL",
                    "HKASK_MEDIA_SOUND_ANNOTATION_MODEL",
                ] {
                    assert_eq!(
                        env.get(key).map(String::as_str),
                        (!value.is_empty()).then_some(value)
                    );
                }
                for key in [
                    "HKASK_MEDIA_TTS_MODEL",
                    "HKASK_MEDIA_IMAGE_GEN_MODEL",
                    "HKASK_MEDIA_VIDEO_MODEL",
                ] {
                    assert!(!env.contains_key(key));
                }
            });
        }
    }
}
