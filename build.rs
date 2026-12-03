//! Embeds the SoundMixir icon and version details in SoundMixir.exe, so Explorer,
//! the taskbar and shortcuts show the brand instead of a blank program icon.

const ICON: &str = "assets/brand/soundmixir.ico";

fn main() {
    println!("cargo:rerun-if-changed={ICON}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_icon(ICON)
        .set("ProductName", "SoundMixir")
        .set("FileDescription", "SoundMixir");
    resource
        .compile()
        .expect("embedding the icon needs the Windows SDK resource compiler (rc.exe)");
}
