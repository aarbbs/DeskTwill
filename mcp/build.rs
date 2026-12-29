#[path = "../scripts/ffmpeg.rs"]
mod ffmpeg;

fn main() {
    ffmpeg::bundle("..");
}
