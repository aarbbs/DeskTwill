#[path = "scripts/ffmpeg.rs"]
mod ffmpeg;

fn main() {
    ffmpeg::bundle(".");
    println!("cargo:rerun-if-changed=assets/desktwill.rc");
    println!("cargo:rerun-if-changed=assets/desktwill.ico");
    embed_resource::compile(
        "assets/desktwill.rc",
        embed_resource::ParamsIncludeDirs(["assets"]),
    )
    .manifest_required()
    .unwrap();
}
