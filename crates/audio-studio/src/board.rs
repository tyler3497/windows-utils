//! Soundboard pages, buttons, settings, and playback control.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use audio_engine::{
    list_devices, CaptureDevice, DeviceFlow, OverlapMode, PlayVoiceRequest,
    SoundboardPlaybackSnapshot,
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::engine::{AudioStudioController, StudioError, StudioResult};
use crate::library::new_clip_id;

const DEFAULT_BUTTON_COLOR: &str = "#0078d4";

/// Persisted soundboard page / category.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundboardPage {
    pub id: String,
    pub name: String,
    pub sort_order: i32,
}

/// Persisted soundboard button plus computed clip status.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundboardButton {
    pub id: String,
    pub page_id: String,
    pub name: String,
    pub color: String,
    pub icon: Option<String>,
    pub clip_id: String,
    pub hotkey: Option<String>,
    pub volume: f32,
    pub loop_enabled: bool,
    pub overlap_mode: Option<String>,
    pub sort_order: i32,
    pub clip_name: Option<String>,
    pub missing: bool,
    pub hotkey_error: Option<String>,
}

/// Global soundboard settings stored in `audio-library.db`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundboardSettings {
    pub master_volume: f32,
    pub overlap_mode: String,
    pub output_device_id: Option<String>,
    pub stop_all_hotkey: Option<String>,
    pub monitor_enabled: bool,
    pub monitor_device_id: Option<String>,
    pub monitor_volume: f32,
    pub monitor_hotkey: Option<String>,
}

impl Default for SoundboardSettings {
    fn default() -> Self {
        Self {
            master_volume: 1.0,
            overlap_mode: OverlapMode::AllowOverlap.as_str().into(),
            output_device_id: None,
            stop_all_hotkey: None,
            monitor_enabled: false,
            monitor_device_id: None,
            monitor_volume: 1.0,
            monitor_hotkey: None,
        }
    }
}

/// Full soundboard snapshot returned to the UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundboardState {
    pub pages: Vec<SoundboardPage>,
    pub buttons: Vec<SoundboardButton>,
    pub settings: SoundboardSettings,
    pub playback: SoundboardPlaybackSnapshot,
    pub clips: Vec<crate::library::ClipRecord>,
    pub render_devices: Vec<CaptureDevice>,
    pub last_error: Option<String>,
    pub last_notice: Option<String>,
    pub stop_all_hotkey_error: Option<String>,
    pub monitor_hotkey_error: Option<String>,
    pub monitor_status: String,
    pub monitor_status_message: Option<String>,
}

/// Fields accepted when creating or editing a button.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundboardButtonDraft {
    pub page_id: Option<String>,
    pub name: Option<String>,
    pub color: Option<String>,
    pub icon: Option<String>,
    pub clip_id: Option<String>,
    pub hotkey: Option<String>,
    pub volume: Option<f32>,
    pub loop_enabled: Option<bool>,
    pub overlap_mode: Option<String>,
    pub sort_order: Option<i32>,
}

const PCM_CACHE_MAX_ENTRIES: usize = 24;
const PCM_CACHE_MAX_SAMPLES: usize = 48_000 * 2 * 60 * 8; // ~8 minutes of stereo 48 kHz

#[derive(Default)]
pub(crate) struct PcmCache {
    entries: HashMap<String, CachedPcm>,
    order: VecDeque<String>,
    sample_count: usize,
}

struct CachedPcm {
    stamp: String,
    samples: Arc<Vec<f32>>,
}

impl PcmCache {
    fn get(&mut self, clip_id: &str, stamp: &str) -> Option<Arc<Vec<f32>>> {
        let hit = self
            .entries
            .get(clip_id)
            .filter(|cached| cached.stamp == stamp)
            .map(|cached| cached.samples.clone());
        if hit.is_some() {
            self.touch(clip_id);
        }
        hit
    }

    fn insert(&mut self, clip_id: String, stamp: String, samples: Arc<Vec<f32>>) {
        if let Some(previous) = self.entries.remove(&clip_id) {
            self.sample_count = self.sample_count.saturating_sub(previous.samples.len());
            self.order.retain(|id| id != &clip_id);
        }
        self.sample_count = self.sample_count.saturating_add(samples.len());
        self.entries
            .insert(clip_id.clone(), CachedPcm { stamp, samples });
        self.order.push_back(clip_id);
        self.evict();
    }

    fn remove(&mut self, clip_id: &str) {
        if let Some(previous) = self.entries.remove(clip_id) {
            self.sample_count = self.sample_count.saturating_sub(previous.samples.len());
        }
        self.order.retain(|id| id != clip_id);
    }

    fn touch(&mut self, clip_id: &str) {
        self.order.retain(|id| id != clip_id);
        self.order.push_back(clip_id.to_string());
    }

    fn evict(&mut self) {
        while (self.entries.len() > PCM_CACHE_MAX_ENTRIES
            || self.sample_count > PCM_CACHE_MAX_SAMPLES)
            && self.order.len() > 1
        {
            if let Some(oldest) = self.order.pop_front() {
                if let Some(previous) = self.entries.remove(&oldest) {
                    self.sample_count = self.sample_count.saturating_sub(previous.samples.len());
                }
            } else {
                break;
            }
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

impl AudioStudioController {
    pub fn set_soundboard_callback(
        &self,
        callback: impl Fn(SoundboardPlaybackSnapshot) + Send + Sync + 'static,
    ) {
        self.soundboard.set_callback(callback);
    }

    pub fn soundboard_state(&self, query: Option<&str>) -> StudioResult<SoundboardState> {
        self.apply_persisted_soundboard_settings()?;
        let pages = self.library.list_soundboard_pages()?;
        let mut buttons = self.library.list_soundboard_buttons(None)?;
        let clips = self.library.list(None, None)?;
        let hotkey_errors = self.button_hotkey_errors.lock().clone();
        for button in &mut buttons {
            match clips.iter().find(|clip| clip.id == button.clip_id) {
                Some(clip) => {
                    button.clip_name = Some(clip.name.clone());
                    button.missing = clip.missing;
                }
                None => {
                    button.clip_name = None;
                    button.missing = true;
                }
            }
            button.hotkey_error = hotkey_errors.get(&button.id).cloned();
        }
        let needle = query.map(str::trim).filter(|value| !value.is_empty());
        if let Some(needle) = needle {
            let needle = needle.to_ascii_lowercase();
            buttons.retain(|button| {
                button.name.to_ascii_lowercase().contains(&needle)
                    || button
                        .clip_name
                        .as_deref()
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .contains(&needle)
                    || button
                        .hotkey
                        .as_deref()
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .contains(&needle)
            });
        }
        let render_devices = if self.use_mock {
            audio_engine::MockAudioEngine::new().list_devices(DeviceFlow::Render)
        } else {
            list_devices(DeviceFlow::Render).unwrap_or_default()
        };
        Ok(SoundboardState {
            pages,
            buttons,
            settings: self.library.soundboard_settings()?,
            playback: self.soundboard.snapshot(),
            clips,
            render_devices,
            last_error: self
                .last_error
                .lock()
                .clone()
                .or_else(|| self.soundboard.last_error()),
            last_notice: self.last_notice.lock().clone(),
            stop_all_hotkey_error: self.stop_all_hotkey_error.lock().clone(),
            monitor_hotkey_error: self.monitor_hotkey_error.lock().clone(),
            monitor_status: self.soundboard.monitor_status().as_str().into(),
            monitor_status_message: self.soundboard.monitor_status_message(),
        })
    }

    pub fn create_soundboard_page(&self, name: &str) -> StudioResult<SoundboardState> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(StudioError::Message("Page name cannot be empty.".into()));
        }
        let page = SoundboardPage {
            id: new_clip_id(),
            name: trimmed.to_string(),
            sort_order: self.library.next_page_sort_order()?,
        };
        self.library.insert_soundboard_page(&page)?;
        *self.last_notice.lock() = Some(format!("Created page {}.", page.name));
        self.soundboard_state(None)
    }

    pub fn rename_soundboard_page(&self, id: &str, name: &str) -> StudioResult<SoundboardState> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(StudioError::Message("Page name cannot be empty.".into()));
        }
        let mut pages = self.library.list_soundboard_pages()?;
        let page = pages
            .iter_mut()
            .find(|page| page.id == id)
            .ok_or_else(|| StudioError::Message(format!("soundboard page {id} was not found")))?;
        page.name = trimmed.to_string();
        self.library.update_soundboard_page(page)?;
        *self.last_notice.lock() = Some(format!("Renamed page to {}.", trimmed));
        self.soundboard_state(None)
    }

    pub fn delete_soundboard_page(&self, id: &str) -> StudioResult<SoundboardState> {
        let buttons = self.library.list_soundboard_buttons(Some(id))?;
        for button in buttons {
            let _ = self.soundboard.stop_button(&button.id);
        }
        self.library.delete_soundboard_page(id)?;
        *self.last_notice.lock() = Some("Deleted soundboard page.".into());
        self.soundboard_state(None)
    }

    pub fn reorder_soundboard_pages(&self, ids: &[String]) -> StudioResult<SoundboardState> {
        let mut pages = self.library.list_soundboard_pages()?;
        for (index, id) in ids.iter().enumerate() {
            if let Some(page) = pages.iter_mut().find(|page| page.id == *id) {
                page.sort_order = index as i32;
                self.library.update_soundboard_page(page)?;
            }
        }
        self.soundboard_state(None)
    }

    pub fn create_soundboard_button(
        &self,
        draft: SoundboardButtonDraft,
    ) -> StudioResult<SoundboardState> {
        let page_id = draft
            .page_id
            .clone()
            .or_else(|| {
                self.library
                    .list_soundboard_pages()
                    .ok()
                    .and_then(|pages| pages.first().map(|page| page.id.clone()))
            })
            .ok_or_else(|| StudioError::Message("Create a soundboard page first.".into()))?;
        let clip_id = draft
            .clip_id
            .clone()
            .ok_or_else(|| StudioError::Message("Choose a clip for this button.".into()))?;
        let clip = self.library.get(&clip_id).ok();
        let name = draft
            .name
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| clip.as_ref().map(|clip| clip.name.clone()))
            .unwrap_or_else(|| "Sound".into());
        let button = SoundboardButton {
            id: new_clip_id(),
            page_id: page_id.clone(),
            name,
            color: draft
                .color
                .unwrap_or_else(|| DEFAULT_BUTTON_COLOR.to_string()),
            icon: empty_to_none(draft.icon),
            clip_id,
            hotkey: empty_to_none(draft.hotkey),
            volume: audio_engine::clamp_soundboard_volume(draft.volume.unwrap_or(1.0)),
            loop_enabled: draft.loop_enabled.unwrap_or(false),
            overlap_mode: empty_to_none(draft.overlap_mode),
            sort_order: draft
                .sort_order
                .unwrap_or(self.library.next_button_sort_order(&page_id)?),
            clip_name: None,
            missing: clip.as_ref().map(|clip| clip.missing).unwrap_or(true),
            hotkey_error: None,
        };
        self.library.insert_soundboard_button(&button)?;
        *self.last_notice.lock() = Some(format!("Added {} to the soundboard.", button.name));
        self.soundboard_state(None)
    }

    pub fn update_soundboard_button(
        &self,
        id: &str,
        draft: SoundboardButtonDraft,
    ) -> StudioResult<SoundboardState> {
        let mut button = self.library.get_soundboard_button(id)?;
        if let Some(page_id) = draft.page_id {
            button.page_id = page_id;
        }
        if let Some(name) = draft.name {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                return Err(StudioError::Message("Button name cannot be empty.".into()));
            }
            button.name = trimmed.to_string();
        }
        if let Some(color) = draft.color {
            button.color = color;
        }
        if draft.icon.is_some() {
            button.icon = empty_to_none(draft.icon);
        }
        if let Some(clip_id) = draft.clip_id {
            button.clip_id = clip_id;
            self.pcm_cache.lock().remove(&button.clip_id);
        }
        if draft.hotkey.is_some() {
            button.hotkey = empty_to_none(draft.hotkey);
        }
        if let Some(volume) = draft.volume {
            button.volume = audio_engine::clamp_soundboard_volume(volume);
            let _ = self.soundboard.set_button_volume(id, button.volume);
        }
        if let Some(loop_enabled) = draft.loop_enabled {
            button.loop_enabled = loop_enabled;
            let _ = self.soundboard.set_loop(id, loop_enabled);
        }
        if draft.overlap_mode.is_some() {
            button.overlap_mode = empty_to_none(draft.overlap_mode);
        }
        if let Some(sort_order) = draft.sort_order {
            button.sort_order = sort_order;
        }
        self.library.update_soundboard_button(&button)?;
        *self.last_notice.lock() = Some(format!("Updated {}.", button.name));
        self.soundboard_state(None)
    }

    pub fn delete_soundboard_button(&self, id: &str) -> StudioResult<SoundboardState> {
        let _ = self.soundboard.stop_button(id);
        self.library.delete_soundboard_button(id)?;
        *self.last_notice.lock() = Some("Deleted soundboard button.".into());
        self.soundboard_state(None)
    }

    pub fn reorder_soundboard_buttons(
        &self,
        page_id: &str,
        ids: &[String],
    ) -> StudioResult<SoundboardState> {
        for (index, id) in ids.iter().enumerate() {
            let mut button = self.library.get_soundboard_button(id)?;
            button.page_id = page_id.to_string();
            button.sort_order = index as i32;
            self.library.update_soundboard_button(&button)?;
        }
        self.soundboard_state(None)
    }

    pub fn add_clip_to_soundboard(
        &self,
        clip_id: &str,
        page_id: Option<&str>,
    ) -> StudioResult<SoundboardState> {
        let clip = self.library.get(clip_id)?;
        self.create_soundboard_button(SoundboardButtonDraft {
            page_id: page_id.map(ToOwned::to_owned),
            name: Some(clip.name),
            clip_id: Some(clip.id),
            ..SoundboardButtonDraft::default()
        })
    }

    pub fn update_soundboard_settings(
        &self,
        settings: SoundboardSettings,
    ) -> StudioResult<SoundboardState> {
        let mut settings = settings;
        settings.master_volume = audio_engine::clamp_soundboard_volume(settings.master_volume);
        settings.monitor_volume = audio_engine::clamp_soundboard_volume(settings.monitor_volume);
        settings.overlap_mode = OverlapMode::parse(&settings.overlap_mode).as_str().into();
        settings.stop_all_hotkey = empty_to_none(settings.stop_all_hotkey);
        settings.monitor_hotkey = empty_to_none(settings.monitor_hotkey);
        settings.output_device_id = empty_to_none(settings.output_device_id);
        settings.monitor_device_id = empty_to_none(settings.monitor_device_id);
        self.library.save_soundboard_settings(&settings)?;
        self.apply_persisted_soundboard_settings()?;
        *self.last_notice.lock() = Some("Soundboard settings saved.".into());
        self.soundboard_state(None)
    }

    pub fn play_soundboard_button(&self, id: &str) -> StudioResult<SoundboardState> {
        let button = self.library.get_soundboard_button(id)?;
        let clip = match self.library.get(&button.clip_id) {
            Ok(clip) => clip,
            Err(_) => {
                return Err(StudioError::Message(
                    "This button's clip is missing from the library.".into(),
                ));
            }
        };
        if clip.missing {
            return Err(StudioError::Message(
                "This button's audio file is missing.".into(),
            ));
        }
        let samples = self.cached_clip_pcm(&clip)?;
        let settings = self.library.soundboard_settings()?;
        let overlap = button
            .overlap_mode
            .as_deref()
            .map(OverlapMode::parse)
            .unwrap_or_else(|| OverlapMode::parse(&settings.overlap_mode));
        self.apply_persisted_soundboard_settings()?;
        self.soundboard.play(PlayVoiceRequest {
            button_id: Arc::from(button.id.as_str()),
            clip_id: Arc::from(clip.id.as_str()),
            samples,
            volume: button.volume,
            looping: button.loop_enabled,
            overlap,
        })?;
        self.soundboard_state(None)
    }

    pub fn stop_soundboard_button(&self, id: &str) -> StudioResult<SoundboardState> {
        self.soundboard.stop_button(id)?;
        self.soundboard_state(None)
    }

    pub fn pause_soundboard_button(&self, id: &str) -> StudioResult<SoundboardState> {
        self.soundboard.pause_button(id)?;
        self.soundboard_state(None)
    }

    pub fn resume_soundboard_button(&self, id: &str) -> StudioResult<SoundboardState> {
        self.soundboard.resume_button(id)?;
        self.soundboard_state(None)
    }

    pub fn restart_soundboard_button(&self, id: &str) -> StudioResult<SoundboardState> {
        self.soundboard.restart_button(id)?;
        self.soundboard_state(None)
    }

    pub fn set_soundboard_button_loop(
        &self,
        id: &str,
        looping: bool,
    ) -> StudioResult<SoundboardState> {
        let mut button = self.library.get_soundboard_button(id)?;
        button.loop_enabled = looping;
        self.library.update_soundboard_button(&button)?;
        self.soundboard.set_loop(id, looping)?;
        self.soundboard_state(None)
    }

    pub fn stop_all_soundboard(&self) -> StudioResult<SoundboardState> {
        self.soundboard.stop_all()?;
        self.soundboard_state(None)
    }

    pub fn soundboard_playback(&self) -> SoundboardPlaybackSnapshot {
        self.soundboard.snapshot()
    }

    pub fn soundboard_hotkeys(&self) -> StudioResult<Vec<(String, String)>> {
        let buttons = self.library.list_soundboard_buttons(None)?;
        Ok(buttons
            .into_iter()
            .filter_map(|button| button.hotkey.map(|hotkey| (button.id, hotkey)))
            .collect())
    }

    pub fn set_stop_all_hotkey_error(&self, error: Option<String>) {
        *self.stop_all_hotkey_error.lock() = error;
    }

    pub fn set_monitor_hotkey_error(&self, error: Option<String>) {
        *self.monitor_hotkey_error.lock() = error;
    }

    pub fn toggle_soundboard_monitor(&self) -> StudioResult<SoundboardState> {
        let mut settings = self.library.soundboard_settings()?;
        settings.monitor_enabled = !settings.monitor_enabled;
        self.update_soundboard_settings(settings)
    }

    pub fn set_button_hotkey_error(&self, button_id: &str, error: Option<String>) {
        let mut errors = self.button_hotkey_errors.lock();
        match error {
            Some(message) => {
                errors.insert(button_id.to_string(), message);
            }
            None => {
                errors.remove(button_id);
            }
        }
    }

    pub fn invalidate_clip_pcm(&self, clip_id: &str) {
        self.pcm_cache.lock().remove(clip_id);
    }

    pub fn pcm_cache_len(&self) -> usize {
        self.pcm_cache.lock().len()
    }

    pub(crate) fn apply_persisted_soundboard_settings(&self) -> StudioResult<()> {
        let settings = self.library.soundboard_settings()?;
        self.soundboard.set_master_volume(settings.master_volume)?;
        self.soundboard
            .set_overlap_mode(OverlapMode::parse(&settings.overlap_mode))?;
        if let Err(err) = self
            .soundboard
            .set_output_device(settings.output_device_id.clone())
        {
            *self.last_error.lock() = Some(err.to_string());
        }
        if let Err(err) = self.soundboard.set_monitor(
            settings.monitor_enabled,
            settings.monitor_device_id.clone(),
            settings.monitor_volume,
        ) {
            *self.last_error.lock() = Some(err.to_string());
        }
        Ok(())
    }

    fn cached_clip_pcm(&self, clip: &crate::library::ClipRecord) -> StudioResult<Arc<Vec<f32>>> {
        if let Some(cached) = self.pcm_cache.lock().get(&clip.id, &clip.updated_at) {
            return Ok(cached);
        }
        let rendered = self.render_clip(clip)?;
        let samples = Arc::new(rendered);
        self.pcm_cache
            .lock()
            .insert(clip.id.clone(), clip.updated_at.clone(), samples.clone());
        Ok(samples)
    }
}

fn empty_to_none(value: Option<String>) -> Option<String> {
    value.and_then(|text| {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    })
}

/// Shared PCM cache type stored on the studio controller.
pub(crate) type SharedPcmCache = Mutex<PcmCache>;
