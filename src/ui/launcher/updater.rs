use super::*;
use updates::State;

impl Launcher {
    pub(super) fn track_version(&mut self, cx: &mut Context<Self>) {
        // A silent tray startup must not intercept the first capture hotkey
        // with a modal, or expire a footer notification before it is visible.
        if !std::mem::take(&mut self.version_pending) || desktop::isolated() {
            return;
        }
        let upgraded = self.checks.upgraded();
        self.checks.save(self.library.database().ok());
        if !upgraded {
            return;
        }
        cx.notify();
        if self.prefs.show_changes && self.prompt.is_none() {
            self.prompt = Some(Prompt::Changes);
        } else {
            self.just_updated = true;
            cx.spawn(async move |view, cx| {
                cx.background_executor()
                    .timer(Duration::from_secs(12))
                    .await;
                let _ = view.update(cx, |this, cx| {
                    this.just_updated = false;
                    cx.notify();
                });
            })
            .detach();
        }
    }

    pub(super) fn check_update(&mut self, manual: bool, cx: &mut Context<Self>) {
        if self.update.busy() || matches!(self.update, State::Staged(..)) {
            return;
        }
        if desktop::isolated() {
            self.update = State::Error("测试环境已禁用联网".into());
            cx.notify();
            return;
        }
        let net = self.prefs.network.clone();
        let channel = self.prefs.channel;
        self.update = State::Checking;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { updates::check(&net, channel) })
                .await;
            let _ = view.update(cx, |this, cx| {
                this.checks.app.record(res.is_ok());
                if let Ok(release) = &res {
                    this.checks.available = release.as_ref().map(|r| r.version.clone());
                }
                this.update = match res {
                    Ok(Some(r)) => {
                        if this.prefs.notify_update
                            && this.checks.notified.as_ref() != Some(&r.version)
                            && this.tray.announce(&r.version)
                        {
                            this.checks.notified = Some(r.version.clone());
                        }
                        State::Found(r)
                    }
                    Ok(None) => State::Current,
                    Err(e) => State::Error(
                        e.downcast_ref::<&'static str>()
                            .copied()
                            .unwrap_or("检查失败，请检查网络或发布包")
                            .into(),
                    ),
                };
                this.checks.save(this.library.database().ok());
                if !this.prefs.manual_only && (manual || this.prefs.auto_check) {
                    this.download_update(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn download_update(&mut self, cx: &mut Context<Self>) {
        let State::Found(release) = &self.update else {
            return;
        };
        let release = release.clone();
        let (net, config) = (self.prefs.network.clone(), self.prefs.download.clone());
        self.update = State::Downloading(release.clone());
        cx.notify();
        cx.spawn(async move |view, cx| {
            let (release, res) = cx
                .background_executor()
                .spawn(async move {
                    let res = updates::download(&net, &config, &release);
                    (release, res)
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                this.update = match res {
                    Ok(package) => State::Staged(release, package),
                    Err(e) => {
                        this.checks.app.record(false);
                        this.checks.save(this.library.database().ok());
                        State::DownloadFailed(release, format!("下载未完成 · {e}"))
                    }
                };
                cx.notify();
            });
        })
        .detach();
    }

    // Only the affirmative branch of the shared confirmation dialog calls this.
    pub(super) fn install_update(&mut self, cx: &mut Context<Self>) {
        if self.busy || !matches!(self.update, State::Staged(..)) {
            return;
        }
        let State::Staged(release, package) =
            std::mem::replace(&mut self.update, State::Installing)
        else {
            unreachable!()
        };
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { updates::install(package, &release) })
                .await;
            let _ = view.update(cx, |this, cx| {
                this.update = if result.is_ok() {
                    this.checks.available = None;
                    this.checks.save(this.library.database().ok());
                    State::Ready
                } else {
                    State::Error("安装失败，请检查目录权限并重新检查更新".into())
                };
                cx.notify();
            });
        })
        .detach();
    }
}
