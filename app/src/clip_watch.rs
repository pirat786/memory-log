use crate::{clip_images, log, state::AppState};
use ml_collector::{ClipboardContent, ClipboardWatcher};
use ml_core::{
    privacy::{looks_like_secret, HIDDEN_APP},
    ClipEntry, PrivacyFilter,
};
use std::{
    sync::{atomic::Ordering, mpsc, Arc},
    time::Duration,
};

pub fn spawn(state: Arc<AppState>) {
    let (tx, rx) = mpsc::sync_channel(1);
    let source = state.clone();
    std::thread::spawn(move || {
        let signal = || {
            let _ = tx.try_send(source.clipboard_config_version.load(Ordering::Acquire));
        };
        #[cfg(windows)]
        if listen(signal) {
            return;
        }
        loop {
            std::thread::sleep(Duration::from_secs(3));
            signal();
        }
    });
    std::thread::spawn(move || {
        let mut watcher = ClipboardWatcher::new();
        let mut windows = ml_collector::default_collector();
        let privacy = PrivacyFilter::default();
        for version in rx {
            let settings = state.cached_recording_settings();
            let valid =
                || !state.is_paused() && version == state.clipboard_config_version.load(Ordering::Acquire);
            if !valid() || !settings.clipboard_enabled || !ml_collector::interactive_desktop() {
                watcher.skip();
                continue;
            }
            let Some(sample) = windows.sample_with_url(settings.record_urls) else {
                watcher.skip();
                continue;
            };
            let sample = privacy.apply(sample);
            if sample.app == HIDDEN_APP || settings.excludes(&sample.app) {
                watcher.skip();
                continue;
            }
            let mut capture = None;
            let seq = ml_collector::clipboard_seq();
            for attempt in 0..4 {
                if attempt > 0 {
                    std::thread::sleep(Duration::from_millis(18));
                }
                if !valid() || seq != ml_collector::clipboard_seq() {
                    break;
                }
                capture = watcher.poll(state.clip_ignore.load(Ordering::Acquire));
                if capture.is_some() || !watcher.pending() {
                    break;
                }
            }
            let Some(capture) = capture else { continue };
            if capture.owner_app.is_none() && !settings.excluded_apps.is_empty() {
                continue;
            }
            let ts = sample.ts;
            let app = capture.owner_app.unwrap_or(sample.app);
            let source = privacy.apply(ml_core::Sample {
                ts,
                app,
                title: String::new(),
                idle_secs: 0,
                url: None,
            });
            if source.app == HIDDEN_APP || settings.excludes(&source.app) {
                continue;
            }
            let result = match capture.content {
                ClipboardContent::Text(text) => {
                    if looks_like_secret(&text) {
                        continue;
                    }
                    let Ok(storage) = state.storage.lock() else { break };
                    if !valid() || seq == state.clip_ignore.load(Ordering::Acquire) {
                        continue;
                    }
                    storage.insert_clip(&ClipEntry {
                        ts,
                        app: source.app,
                        text,
                    })
                }
                ClipboardContent::Image(img) => {
                    let Ok(c) = clip_images::compress_rgba(img.width, img.height, img.rgba) else {
                        continue;
                    };
                    let Ok(storage) = state.storage.lock() else { break };
                    if !valid() || seq == state.clip_ignore.load(Ordering::Acquire) {
                        continue;
                    }
                    storage
                        .insert_clip_image(
                            ts,
                            &source.app,
                            c.width,
                            c.height,
                            c.mime,
                            &c.thumb,
                            &c.data,
                            &c.sha256,
                        )
                        .map(|_| ())
                }
            };
            if let Err(e) = result {
                log::info(&format!("Clipboard write failed: {e}"));
            }
        }
    });
}

#[cfg(windows)]
fn listen(signal: impl Fn()) -> bool {
    use windows::core::w;
    use windows::Win32::System::DataExchange::{AddClipboardFormatListener, RemoveClipboardFormatListener};
    use windows::Win32::UI::WindowsAndMessaging::*;
    unsafe {
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            None,
            WS_POPUP,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            None,
            None,
            None,
        ) else {
            return false;
        };
        if AddClipboardFormatListener(hwnd).is_err() {
            let _ = DestroyWindow(hwnd);
            return false;
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message == WM_CLIPBOARDUPDATE {
                signal();
            }
            DispatchMessageW(&msg);
        }
        let _ = RemoveClipboardFormatListener(hwnd);
        let _ = DestroyWindow(hwnd);
    }
    true
}
