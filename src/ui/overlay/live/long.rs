//! Capture intermediate wheel animation frames in both modes. Only advance
//! automatically after a verified join and a short rest.
use super::*;
use std::sync::atomic::AtomicBool;

const PERIOD: Duration = Duration::from_millis(42);
const REST: Duration = Duration::from_millis(140);
const RESPONSE: Duration = Duration::from_millis(480);
const LOST: &str = "未匹配，请向上回滚少许";
const BACK: &str = "已回滚，向下可继续拼接";
const END: &str = "已到底或页面未响应";
const UNAVAILABLE: &str = "无法自动滚动，请手动滚动";

pub(super) struct Scroll {
    automatic: AtomicBool,
    #[cfg(not(test))]
    target: Option<native::ScrollTarget>,
}

#[derive(Default)]
struct Pace {
    next: Duration,
    attempts: u8,
    lost: Option<Duration>,
}

#[derive(Debug, PartialEq)]
enum Action {
    Wait,
    Advance,
    Stop(&'static str),
}

impl Pace {
    fn observe(&mut self, now: Duration, step: Step) -> Action {
        if step == Step::Mismatch {
            let since = *self.lost.get_or_insert(now);
            return if now - since < RESPONSE {
                Action::Wait
            } else {
                Action::Stop(LOST)
            };
        }
        self.lost = None;
        match step {
            Step::Appended(_) => {
                self.attempts = 0;
                self.next = now + REST;
                Action::Wait
            }
            Step::Still if now >= self.next => {
                if self.attempts == 3 {
                    return Action::Stop(END);
                }
                self.attempts += 1;
                self.next = now + RESPONSE;
                Action::Advance
            }
            Step::Backtracked => Action::Stop(BACK),
            _ => Action::Wait,
        }
    }
}

impl Scroll {
    pub(super) fn new(_area: Rect, automatic: bool) -> Self {
        Self {
            automatic: AtomicBool::new(automatic),
            #[cfg(not(test))]
            target: native::ScrollTarget::at(_area),
        }
    }

    pub(super) fn automatic(&self) -> bool {
        self.automatic.load(Ordering::SeqCst)
    }

    pub(super) fn toggle(&self) {
        self.automatic.fetch_xor(true, Ordering::SeqCst);
        #[cfg(test)]
        crate::ui::smoke::observed(if self.automatic() { 64 } else { 128 });
    }

    pub(super) fn collect(
        &self,
        area: Rect,
        signal: Arc<Controls>,
        events: async_channel::Sender<Progress>,
        known: Vec<usize>,
    ) -> Result<Option<Captured>> {
        let mut guard = capture::Guard::with_known(known);
        let mut stitch: Option<Stitch> = None;
        let mut pace = Pace::default();
        let mut previous = None;
        let mut guide = "";
        let mut limit = false;
        let start = Instant::now();
        #[cfg(test)]
        let manual_fixture = !self.automatic();
        #[cfg(test)]
        let mut n = 0;
        #[cfg(not(test))]
        let n = 0;
        while signal.state() == RUN && !events.is_closed() {
            let tick = Instant::now();
            let frame = capture_frame(&mut guard, area, false, n);
            let now = start.elapsed();
            if signal.state() != RUN || events.is_closed() {
                break;
            }
            if now.as_secs() >= 1800 {
                limit = true;
                break;
            }
            if frame.status != capture::Status::Clear {
                self.automatic.store(false, Ordering::SeqCst);
                pace = Pace::default();
                previous = None;
                guide = "恢复后可继续手动滚动";
                let _ = events.force_send(Progress {
                    status: frame.status.label().to_string(),
                    health: frame.status,
                    guide,
                    ..Default::default()
                });
                std::thread::sleep(Duration::from_millis(150));
                continue;
            }
            let step = if let Some(s) = &mut stitch {
                s.push(&frame.image)
            } else {
                stitch = Some(Stitch::new(frame.image)?);
                Step::Appended(0)
            };
            if step == Step::Limit {
                limit = true;
                break;
            }
            #[cfg(test)]
            if manual_fixture {
                n += 1;
            }
            if self.automatic() {
                guide = "";
                let action = pace.observe(now, step);
                let stopped = match action {
                    Action::Stop(reason) => Some(reason),
                    Action::Advance
                        if signal.state() == RUN && self.automatic() && !events.is_closed() =>
                    {
                        #[cfg(not(test))]
                        let sent = self.target.is_some_and(|target| target.advance(area));
                        // In the UI smoke test a wheel step moves the synthetic
                        // viewport, never a real window on any desktop.
                        #[cfg(test)]
                        let sent = {
                            n += 1;
                            true
                        };
                        (!sent).then_some(UNAVAILABLE)
                    }
                    _ => None,
                };
                if let Some(reason) = stopped {
                    self.automatic.store(false, Ordering::SeqCst);
                    #[cfg(test)]
                    if reason == END {
                        assert!(
                            stitch.as_ref().unwrap().image.bytes
                                == crate::ui::sample::itinerary()?.bytes
                        );
                        crate::ui::smoke::observed(256);
                    }
                    pace = Pace::default();
                    guide = reason;
                }
            } else {
                pace = Pace::default();
                guide = match step {
                    Step::Backtracked => BACK,
                    Step::Mismatch => LOST,
                    Step::Still if !matches!(guide, LOST | BACK) => guide,
                    _ => "",
                };
            }
            let s = stitch.as_ref().unwrap();
            let height = s.image.height;
            let state = (height, self.automatic(), guide);
            if previous != Some(state) {
                let changed = previous.is_none_or(|p| p.0 != height);
                let progress = Progress {
                    status: format!("{} · {height} px", if state.1 { "自动" } else { "手动" }),
                    growth: height - area.height() as u32,
                    thumbnail: changed.then(|| s.thumbnail(216, 224)),
                    guide,
                    ..Default::default()
                };
                if events.try_send(progress).is_ok() {
                    previous = Some(state);
                }
            }
            std::thread::sleep(PERIOD.saturating_sub(tick.elapsed()));
        }
        if signal.state() == CANCEL || events.is_closed() {
            return Ok(None);
        }
        let Some(stitch) = stitch else {
            anyhow::bail!("未采集到可用画面，请重新开始滚动截图");
        };
        Ok(Some(Captured::Long(stitch.image, limit)))
    }
}

pub(super) enum Notice {
    Limit,
    Cancelled,
    Failed(super::Action, String),
}

impl Notice {
    pub(super) fn text(&self) -> &str {
        match self {
            Self::Limit => "已达上限，可复制或保存",
            Self::Cancelled => "已取消保存，可重新选择",
            Self::Failed(_, message) => message,
        }
    }
}

/// Keep the stitched pixels in the control panel until an explicit copy or save
/// succeeds. A size limit alone must never overwrite the clipboard.
pub(super) async fn publish(
    panel: gpui::WindowHandle<Panel>,
    requests: async_channel::Receiver<super::Action>,
    services: Services,
    image: Bitmap,
    limit: bool,
    cx: &mut gpui::AsyncWindowContext,
) -> Option<&'static str> {
    let mut notice = limit.then_some(Notice::Limit);
    loop {
        if let Some(message) = notice.take() {
            panel
                .update(cx, |p, _, cx| {
                    p.signal.set(STOP);
                    p.progress = format!("{} px", image.height);
                    p.retry = Some(message);
                    cx.notify();
                })
                .ok()?;
        }
        let action = requests.recv().await.ok()?;
        if action == super::Action::Cancel {
            return None;
        }
        let owner = panel.update(cx, |_, w, _| native::hwnd(w)).ok()?;
        notice = Some(
            match (services.publish)(owner, action, std::borrow::Cow::Borrowed(&image)) {
                Ok(Some(status)) => return Some(status),
                Ok(None) => Notice::Cancelled,
                Err(e) => Notice::Failed(action, e.to_string()),
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn waits_for_settle_then_stops_at_bottom() {
        let mut p = Pace::default();
        let mut tick = |ms, step| p.observe(Duration::from_millis(ms), step);
        assert_eq!(tick(0, Step::Appended(0)), Action::Wait);
        assert_eq!(tick(100, Step::Still), Action::Wait);
        assert_eq!(tick(150, Step::Still), Action::Advance);
        assert_eq!(tick(190, Step::Still), Action::Wait);
        assert_eq!(tick(220, Step::Appended(80)), Action::Wait);
        assert_eq!(tick(310, Step::Appended(20)), Action::Wait);
        assert_eq!(tick(380, Step::Still), Action::Wait);
        for ms in [500, 1000, 1500] {
            assert_eq!(tick(ms, Step::Still), Action::Advance);
        }
        assert_eq!(tick(2000, Step::Still), Action::Stop(END));
    }

    #[test]
    fn never_advance_through_a_mismatch_or_reversal() {
        let mut p = Pace::default();
        assert_eq!(p.observe(REST, Step::Mismatch), Action::Wait);
        assert_eq!(p.observe(RESPONSE, Step::Appended(50)), Action::Wait);
        assert_eq!(p.observe(RESPONSE + REST, Step::Mismatch), Action::Wait);
        assert_eq!(
            p.observe(RESPONSE * 2 + REST, Step::Mismatch),
            Action::Stop(LOST)
        );
        assert_eq!(
            p.observe(RESPONSE * 3, Step::Backtracked),
            Action::Stop(BACK)
        );
    }
}
