//! Newer versions of Corvi: looked for on GitHub (`nsh.json` `"updater"`),
//! shown as the button in the sidebar's footer, downloaded when it is
//! pressed. The engine checks the download and replaces the app; only the
//! packaged app finds any (`nsh run` and tests have no source).

use std::time::Duration;

use nsh_core::{
    prelude::*,
    runtime::{UpdatePrompt, UpdatePromptOptions, prompt_for_update, set_update_presenter},
    time::unix_ms,
};

use crate::{commands, lang::tr, store::Store};

/// Where one gets it by hand: for a copy that cannot replace itself (the
/// `.deb`, which the system owns).
const RELEASES: &str = "https://github.com/MrGru/corvi/releases/latest";
/// Between two looks for a newer version while the app stays open. A timer
/// stands still while the computer sleeps; coming back to the app looks too.
const EVERY: Duration = Duration::from_secs(60 * 60);
/// Coming back to the app looks again when the last look is this old.
const STALE_MS: f64 = 10.0 * 60.0 * 1000.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Stage {
    Available,
    /// Percent received.
    Downloading(u64),
    /// In place once the app quits or restarts.
    Ready,
}

/// The newer version there is, one for the whole app.
#[derive(Clone, Copy)]
pub struct Updates {
    found: Signal<Option<(SharedString, Stage)>>,
    /// The engine's side of `found`: downloads and installs it.
    prompt: Stored<Option<UpdatePrompt>>,
    /// When the last look began, in wall time (it counts sleep).
    looked: Stored<f64>,
}

impl Updates {
    pub fn new() -> Self {
        Self {
            found: signal(None),
            prompt: stored(None),
            looked: stored(0.0),
        }
    }

    pub fn stage(&self) -> Option<Stage> {
        self.found.with(|f| f.as_ref().map(|(_, s)| *s))
    }

    /// What the button does now, in words.
    pub fn label(&self) -> String {
        match self.found.get() {
            Some((v, Stage::Available)) => tf!("Cập nhật lên Corvi {v}", v = v),
            Some((v, Stage::Downloading(p))) => {
                tf!("Đang tải Corvi {v}: {p}%", v = v, p = p)
            }
            Some((v, Stage::Ready)) => tf!("Khởi động lại để dùng Corvi {v}", v = v),
            None => String::new(),
        }
    }

    fn set_stage(&self, stage: Stage) {
        self.found.update(|f| {
            if let Some((_, s)) = f {
                *s = stage;
            }
        });
    }

    /// Looks for a newer version now and then, quietly: offline is not news.
    pub fn watch(self, store: Store) {
        // In place of the engine's own window, in English: the button.
        set_update_presenter(move |p: &UpdatePrompt| {
            self.prompt.replace(Some(p.clone()));
            self.found
                .set(Some((p.version.clone().into(), Stage::Available)));
            true
        });
        store.spawn(async move {
            loop {
                // A check would replace the one being downloaded.
                if matches!(untracked(|| self.stage()), None | Some(Stage::Available)) {
                    self.look().await;
                }
                timer(EVERY).await;
            }
        });
    }

    async fn look(self) {
        self.looked.replace(unix_ms());
        prompt_for_update(UpdatePromptOptions::default().quiet(true)).await;
    }

    /// Looks again as the user comes back to one of the app's windows. Not
    /// with a version found: its button may be pressed during the look.
    pub fn on_focus(self, store: Store) {
        let stale = (unix_ms() - self.looked.get()).abs() >= STALE_MS;
        if stale && untracked(|| self.stage()).is_none() {
            store.spawn(self.look());
        }
    }

    /// The button: downloads the new version, then restarts into it. Left
    /// alone after the download, it installs when the app quits.
    pub fn press(self, store: Store) {
        let Some(prompt) = self.prompt.get() else {
            return;
        };
        match untracked(|| self.stage()) {
            Some(Stage::Available) if prompt.can_install => {
                self.set_stage(Stage::Downloading(0));
                store.spawn(async move {
                    let done = async {
                        prompt
                            .download(move |got, total| {
                                let percent = got * 100 / total.unwrap_or(u64::MAX).max(1);
                                let stage = Stage::Downloading(percent);
                                if untracked(|| self.stage()) != Some(stage) {
                                    self.set_stage(stage);
                                }
                            })
                            .await?;
                        prompt.install_on_quit().await
                    };
                    match done.await {
                        Ok(()) => self.set_stage(Stage::Ready),
                        Err(e) => {
                            self.set_stage(Stage::Available);
                            store.say(tf!("Không cập nhật được: {e}", e = e), true);
                        }
                    }
                });
            }
            Some(Stage::Available) => {
                store.spawn(async move {
                    if !open_url(RELEASES.to_owned()).await {
                        store.say(tr("Không mở được trang tải về."), true);
                    }
                });
            }
            Some(Stage::Ready) => {
                store.spawn(async move {
                    commands::leave_all(store).await;
                    nsh_core::element::desktop::restart();
                });
            }
            Some(Stage::Downloading(_)) | None => {}
        }
    }
}
