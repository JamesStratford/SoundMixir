//! Embeds the SoundMixir icon in soundmixir-mic-setup.exe, the program the
//! administrator prompt shows when the mic mixer is installed.

const ICON: &str = "../../assets/brand/soundmixir.ico";

fn main() {
    println!("cargo:rerun-if-changed={ICON}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_icon(ICON)
        .set("ProductName", "SoundMixir")
        .set("FileDescription", "SoundMixir microphone setup");
    resource
        .compile()
        .expect("embedding the icon needs the Windows SDK resource compiler (rc.exe)");
}
