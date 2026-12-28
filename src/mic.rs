//! Mono PCM from the Windows default input. No callback or recording outside
//! the lifetime of an explicitly opted-in session. Pause and mute close the device.
use anyhow::{Context, Result, ensure};
use std::{
    io::{Seek, SeekFrom, Write},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, Ordering::SeqCst},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;
pub const RATE: u32 = 48_000;
pub const RUN: u8 = 0;
pub const STOP: u8 = 1;
pub const CANCEL: u8 = 2;
pub const PAUSE: u8 = 3;

#[derive(Default)]
struct Timing {
    running: Option<Instant>,
    accumulated: Duration,
}

#[derive(Default)]
pub struct Controls {
    pub pad: Arc<crate::demo::pad::Pad>,
    pub key_off: AtomicBool,
    pub generation: std::sync::atomic::AtomicU64,
    timing: Mutex<Timing>,
    pub command: AtomicU8,
    pub unmuted: AtomicBool,
    pub disabled: AtomicBool,
    pub message: Mutex<&'static str>,
}
impl Controls {
    pub fn state(&self) -> u8 {
        self.command.load(SeqCst)
    }
    pub fn set(&self, value: u8) {
        let mut clock = self.timing.lock().unwrap();
        if let Some(started) = clock.running.take() {
            clock.accumulated += started.elapsed();
        }
        if value == RUN {
            clock.running = Some(Instant::now());
        }
        self.command.store(value, SeqCst);
        self.generation.fetch_add(1, SeqCst);
        self.pad.clear();
    }
    pub fn start_clock(&self) {
        let mut t = self.timing.lock().unwrap();
        if self.state() == RUN {
            t.running = Some(Instant::now());
        }
    }
    pub fn elapsed(&self) -> Duration {
        let t = self.timing.lock().unwrap();
        t.accumulated + t.running.map(|v| v.elapsed()).unwrap_or_default()
    }
    pub fn active(&self) -> bool {
        self.state() == RUN && self.unmuted.load(SeqCst) && !self.disabled.load(SeqCst)
    }
    pub fn label(&self) -> &'static str {
        *self.message.lock().unwrap()
    }
    fn status(&self, value: &'static str) {
        *self.message.lock().unwrap() = value;
    }
}

#[cfg(not(test))]
mod input {
    use super::*;
    use std::{
        cell::UnsafeCell,
        ptr::{addr_of, null_mut, read_volatile},
    };
    use windows_sys::Win32::Media::Audio::*;
    const CHUNK: usize = 3840; // 40 ms, signed little-endian PCM
    const HEADER: u32 = size_of::<WAVEHDR>() as u32;
    // Fixed addresses are owned by the driver from AddBuffer until WHDR_DONE/reset.
    #[repr(C, align(8))]
    struct Block {
        header: UnsafeCell<WAVEHDR>,
        data: UnsafeCell<[u8; CHUNK]>,
        prepared: bool,
    }
    pub struct Input {
        handle: HWAVEIN,
        buffers: Box<[Block]>,
        next: usize,
    }
    impl Drop for Input {
        fn drop(&mut self) {
            unsafe {
                waveInReset(self.handle);
                let mut released = true;
                for b in &self.buffers {
                    if b.prepared && waveInUnprepareHeader(self.handle, b.header.get(), HEADER) != 0
                    {
                        released = false;
                    }
                }
                if waveInClose(self.handle) != 0 && !released {
                    // Never free memory that a broken driver might still reference.
                    std::mem::forget(std::mem::take(&mut self.buffers));
                }
            }
        }
    }
    impl Input {
        pub fn open() -> Result<Self, &'static str> {
            unsafe {
                if waveInGetNumDevs() == 0 {
                    return Err("未找到麦克风，请连接设备");
                }
                let fmt = WAVEFORMATEX {
                    wFormatTag: WAVE_FORMAT_PCM as u16,
                    nChannels: 1,
                    nSamplesPerSec: RATE,
                    nAvgBytesPerSec: RATE * 2,
                    nBlockAlign: 2,
                    wBitsPerSample: 16,
                    cbSize: 0,
                };
                let mut handle = null_mut();
                let code = waveInOpen(&mut handle, WAVE_MAPPER, &fmt, 0, 0, CALLBACK_NULL);
                if code != 0 {
                    return Err(match code {
                        2 | 6 => "没有可用麦克风",
                        4 => "麦克风被占用，请关闭其他录音程序",
                        32 => "输入设备格式不支持 48 kHz 单声道",
                        _ => "麦克风不可用，请检查系统权限与设备",
                    });
                }
                let mut mic = Self {
                    handle,
                    next: 0,
                    buffers: (0..12)
                        .map(|_| Block {
                            header: UnsafeCell::new(WAVEHDR::default()),
                            data: UnsafeCell::new([0; CHUNK]),
                            prepared: false,
                        })
                        .collect(),
                };
                for b in mic.buffers.iter_mut() {
                    let h = b.header.get();
                    (*h).lpData = b.data.get().cast();
                    (*h).dwBufferLength = CHUNK as u32;
                    if waveInPrepareHeader(handle, h, HEADER) != 0 {
                        return Err("麦克风缓冲区不可用");
                    }
                    b.prepared = true;
                    if waveInAddBuffer(handle, h, HEADER) != 0 {
                        return Err("麦克风初始化失败");
                    }
                }
                if waveInStart(handle) != 0 {
                    return Err("无法录音，请检查麦克风权限");
                }
                Ok(mic)
            }
        }
        pub fn read(&mut self, pcm: &mut Vec<u8>) -> bool {
            for _ in 0..self.buffers.len() {
                let b = &self.buffers[self.next];
                let h = b.header.get();
                unsafe {
                    if read_volatile(addr_of!((*h).dwFlags)) & WHDR_DONE == 0 {
                        break;
                    }
                    let len = (*h).dwBytesRecorded as usize;
                    if len == 0 || len > CHUNK || !len.is_multiple_of(2) {
                        return false;
                    }
                    pcm.extend_from_slice(std::slice::from_raw_parts(b.data.get().cast(), len));
                    (*h).dwBytesRecorded = 0;
                    if waveInAddBuffer(self.handle, h, HEADER) != 0 {
                        return false;
                    }
                }
                self.next = (self.next + 1) % self.buffers.len();
            }
            true
        }
    }
}
// Test binaries never link the input device implementation.
#[cfg(test)]
mod input {
    use super::*;
    pub struct Input(pub Option<Instant>);
    impl Input {
        pub fn open() -> Result<Self, &'static str> {
            Ok(Self(Some(Instant::now())))
        }
        pub fn read(&mut self, pcm: &mut Vec<u8>) -> bool {
            let Some(last) = self.0.as_mut() else {
                return false;
            };
            if last.elapsed() >= Duration::from_millis(40) {
                pcm.resize(3840, 0);
                *last = Instant::now();
            }
            true
        }
    }
}

pub struct Track {
    halt: Arc<AtomicBool>,
    worker: Option<JoinHandle<Result<Option<NamedTempFile>>>>,
}
impl Drop for Track {
    fn drop(&mut self) {
        self.halt.store(true, SeqCst);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}
impl Track {
    pub fn start(control: Arc<Controls>, epoch: Instant) -> Result<Self> {
        let halt = Arc::new(AtomicBool::new(false));
        let stop = halt.clone();
        let worker = thread::Builder::new()
            .name("DeskTwill mic".into())
            .spawn(move || {
                let result = record(&control, epoch, &stop, input::Input::open);
                if result.is_err() {
                    control.status("麦克风写入失败，请检查磁盘");
                    control.disabled.store(true, SeqCst);
                }
                result
            })
            .context("无法启动录音线程")?;
        Ok(Self {
            halt,
            worker: Some(worker),
        })
    }
    pub fn finish(mut self, frames: u32) -> Result<Option<NamedTempFile>> {
        self.halt.store(true, SeqCst);
        let data = self
            .worker
            .take()
            .unwrap()
            .join()
            .map_err(|_| anyhow::anyhow!("麦克风线程异常"))??;
        if let Some(pcm) = &data {
            ensure!(frames > 0, "没有录制画面");
            pcm.as_file()
                .set_len(frames as u64 * RATE as u64 * 2 / crate::video::FPS as u64)?;
        }
        Ok(data)
    }
}
fn record(
    c: &Controls,
    epoch: Instant,
    stop: &AtomicBool,
    open: impl Fn() -> Result<input::Input, &'static str>,
) -> Result<Option<NamedTempFile>> {
    let mut pcm = NamedTempFile::new()?;
    let mut device = None;
    let mut bytes = Vec::new();

    let mut stalled = epoch;

    let mut wrote = false;
    let mut head = 0u64;
    while !stop.load(SeqCst) && matches!(c.state(), RUN | PAUSE) && !c.disabled.load(SeqCst) {
        let now = Instant::now();
        let target = (c.elapsed().as_secs_f64() * RATE as f64) as u64 * 2;
        if !c.active() {
            device = None;
            head = target;
        } else {
            if device.is_none() {
                match open() {
                    Ok(d) => {
                        device = Some(d);
                        stalled = now;
                        head = target;
                        c.status("正在录音");
                    }
                    Err(reason) => {
                        c.unmuted.store(false, SeqCst);
                        c.status(reason);
                    }
                }
            }
            if let Some(d) = device.as_mut() {
                bytes.clear();
                if !d.read(&mut bytes) || now - stalled > Duration::from_millis(1100) {
                    c.unmuted.store(false, SeqCst);
                    c.status("麦克风已断开或无响应");
                    device = None;
                } else if !bytes.is_empty() && c.active() {
                    stalled = now;
                    // Preserve silent gaps for mute/driver stalls, bound clock drift.
                    let expected = target.saturating_sub(bytes.len() as u64);
                    if head.abs_diff(expected) > RATE as u64 / 5 {
                        head = expected;
                    }
                    pcm.seek(SeekFrom::Start(head))?;
                    pcm.write_all(&bytes)?;
                    head += bytes.len() as u64;
                    wrote = true;
                }
            }
        }
        thread::sleep(Duration::from_millis(8));
    }
    Ok(wrote.then_some(pcm))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_device_denied_or_disconnected() {
        for failure in [
            "未找到麦克风，请连接设备",
            "麦克风不可用，请检查系统权限与设备",
            "麦克风已断开或无响应",
        ] {
            let controls = Controls::default();
            controls.unmuted.store(true, SeqCst);
            let file = record(&controls, Instant::now(), &AtomicBool::new(false), || {
                controls.set(STOP);
                if failure.contains("断开") {
                    Ok(input::Input(None))
                } else {
                    Err(failure)
                }
            })
            .unwrap();
            assert!(file.is_none());
            assert!(!controls.unmuted.load(SeqCst));
            assert_eq!(controls.label(), failure);
        }
    }
    #[test]
    fn consent_pause_and_disable() {
        let c = Arc::new(Controls::default());
        assert!(!c.active());
        c.unmuted.store(true, SeqCst);
        c.start_clock();
        let t = Track::start(c.clone(), Instant::now()).unwrap();
        thread::sleep(Duration::from_millis(155));
        assert_eq!(c.label(), "正在录音");
        c.set(PAUSE);
        let before = c.elapsed();
        thread::sleep(Duration::from_millis(35));
        assert_eq!(c.elapsed(), before);
        assert!(!c.active());
        c.set(RUN);
        c.unmuted.store(false, SeqCst);
        assert!(!c.active());
        c.disabled.store(true, SeqCst);
        c.unmuted.store(true, SeqCst);
        assert!(!c.active());
        let pcm = t.finish(6).unwrap().unwrap();
        let data = std::fs::read(pcm.path()).unwrap();
        assert_eq!(
            data.len(),
            6 * RATE as usize * 2 / crate::video::FPS as usize
        );
        assert!(data.iter().all(|&b| b == 0));
    }
}
