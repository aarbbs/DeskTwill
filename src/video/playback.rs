//! Bounded preview of a local recording. The decoder never sees a device.
use super::*;
use std::{
    io::Read,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub struct Playback {
    child: Child,
    worker: Option<JoinHandle<()>>,
    pub frames: async_channel::Receiver<(u32, Bitmap)>,
    pub playing: bool,
    pub sound_failed: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.frames.close();
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Recording {
    pub fn decode(&self, start: u32, play: bool, sound: bool) -> Result<Playback> {
        let start = start.min(self.frames - 1);
        let fps = f64::from(self.rate.fps());
        let audio_start = self.rate.audio_offset(start);
        let (w, h) = self.size;
        let scale = (1440. / w as f32).min(900. / h as f32).min(1.);
        let (width, height) = (
            (w as f32 * scale).round().max(1.) as u32,
            (h as f32 * scale).round().max(1.) as u32,
        );
        let count = if play { self.frames - start } else { 1 };
        let mut child = Command::new(self.ffmpeg())
            .args([
                "-nostdin",
                "-v",
                "error",
                "-ss",
                &format!("{:.6}", start as f64 / fps),
                "-i",
            ])
            .arg(&self.path)
            .args([
                "-an",
                "-frames:v",
                &count.to_string(),
                "-vf",
                &format!("scale={width}:{height}"),
                "-pix_fmt",
                "bgra",
                "-f",
                "rawvideo",
                "pipe:1",
            ])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .creation_flags(0x08000000)
            .spawn()
            .context("无法启动预览解码器")?;
        let mut stdout = child.stdout.take().unwrap();
        let (tx, frames) = async_channel::bounded(1);
        let mut playback = Playback {
            child,
            frames,
            worker: None,
            playing: play,
            sound_failed: Default::default(),
        };
        let audio = play && sound && self.audio;
        let pcm = self
            .pcm
            .as_ref()
            .filter(|_| audio)
            .and_then(|p| p.reopen().ok());
        let failed = playback.sound_failed.clone();
        playback.worker = Some(
            thread::Builder::new()
                .name("DeskTwill preview".into())
                .spawn(move || {
                    let mut clock = None;
                    let mut speaker = pcm.and_then(|f| sound_out::Speaker::open(f, audio_start));
                    for i in 0..count {
                        let mut bytes = vec![0; width as usize * height as usize * 4];
                        if stdout.read_exact(&mut bytes).is_err() || tx.is_closed() {
                            break;
                        }
                        let epoch = *clock.get_or_insert_with(Instant::now);
                        let due = Duration::from_secs_f64(i as f64 / fps);
                        thread::sleep(due.saturating_sub(epoch.elapsed()));
                        if tx.is_closed() {
                            break;
                        }
                        if let Some(s) = &mut speaker
                            && !s.pump()
                        {
                            speaker = None;
                        }
                        if audio && speaker.is_none() {
                            failed.store(true, std::sync::atomic::Ordering::Relaxed);
                        }
                        let b = Bitmap {
                            width,
                            height,
                            bytes,
                        };
                        if tx.force_send((start + i, b)).is_err() {
                            break;
                        }
                    }
                    if play {
                        thread::sleep(Duration::from_secs_f64(1. / fps));
                    }
                })?,
        );
        Ok(playback)
    }
}

// The isolated suite never opens a playback device.
#[cfg(test)]
mod sound_out {
    pub struct Speaker;
    impl Speaker {
        pub fn open(_: std::fs::File, _: u64) -> Option<Self> {
            None
        }
        pub fn pump(&mut self) -> bool {
            false
        }
    }
}

#[cfg(not(test))]
mod sound_out {
    use crate::mic::RATE;
    use std::{
        cell::UnsafeCell,
        fs::File,
        io::{Read, Seek, SeekFrom},
        ptr::{addr_of, null_mut, read_volatile},
    };
    use windows_sys::Win32::Media::Audio::*;

    const LEN: usize = RATE as usize / 10 * 2;
    const HEADER: u32 = size_of::<WAVEHDR>() as u32;
    struct Block {
        header: UnsafeCell<WAVEHDR>,
        data: UnsafeCell<[u8; LEN]>,
        prepared: bool,
    }
    pub struct Speaker {
        file: File,
        handle: HWAVEOUT,
        blocks: Vec<Block>,
        next: usize,
        end: bool,
    }
    impl Speaker {
        pub fn open(mut file: File, audio_start: u64) -> Option<Self> {
            file.seek(SeekFrom::Start(audio_start)).ok()?;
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
            if unsafe { waveOutOpen(&mut handle, WAVE_MAPPER, &fmt, 0, 0, CALLBACK_NULL) } != 0 {
                return None;
            }
            Some(Self {
                file,
                handle,
                blocks: (0..3)
                    .map(|_| Block {
                        header: UnsafeCell::new(WAVEHDR::default()),
                        data: UnsafeCell::new([0; LEN]),
                        prepared: false,
                    })
                    .collect(),
                next: 0,
                end: false,
            })
        }
        // The vector never grows. A block belongs to the device until DONE.
        pub fn pump(&mut self) -> bool {
            for _ in 0..self.blocks.len() {
                if self.end {
                    break;
                }
                let block = &mut self.blocks[self.next];
                let h = block.header.get();
                unsafe {
                    if block.prepared {
                        if read_volatile(addr_of!((*h).dwFlags)) & WHDR_DONE == 0 {
                            break;
                        }
                        if waveOutUnprepareHeader(self.handle, h, HEADER) != 0 {
                            return false;
                        }
                        block.prepared = false;
                    }
                    let Ok(len) = self.file.read(&mut *block.data.get()) else {
                        return false;
                    };
                    if len == 0 {
                        self.end = true;
                        break;
                    }
                    *h = WAVEHDR::default();
                    (*h).lpData = block.data.get().cast();
                    (*h).dwBufferLength = len as u32;
                    if waveOutPrepareHeader(self.handle, h, HEADER) != 0 {
                        return false;
                    }
                    block.prepared = true;
                    if waveOutWrite(self.handle, h, HEADER) != 0 {
                        return false;
                    }
                }
                self.next = (self.next + 1) % self.blocks.len();
            }
            true
        }
    }
    impl Drop for Speaker {
        fn drop(&mut self) {
            unsafe {
                waveOutReset(self.handle);
                let mut released = true;
                for block in &self.blocks {
                    if block.prepared
                        && waveOutUnprepareHeader(self.handle, block.header.get(), HEADER) != 0
                    {
                        released = false;
                    }
                }
                if waveOutClose(self.handle) != 0 && !released {
                    std::mem::forget(std::mem::take(&mut self.blocks));
                }
            }
        }
    }
}
